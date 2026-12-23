//! 555 timers and 556 dual timers of the multi-pin family (`bspice models equiv --family multi`): the vendor
//! subcircuit is wired as an astable (RA, RB, C) and the engine's `timer555` units are fitted to the measured
//! frequency and duty (`devices/ics.rs`; a 556 is two `timer555` units in a `multi` record, sharing VCC and GND).
//!
//! The astable is measured twice, with a 52 % and with a 76 % duty, and the fit matches both: the charge and
//! discharge times give the threshold fractions `kthr` / `ktrig` and the discharge resistance `rdis`. The divider
//! resistance `rdiv`, the output levels `voh_drop` / `vol` and the supply current `iq` are measured in operating
//! points and passed as they are; `family` (bipolar / CMOS defaults) follows from the measured output high level
//! and supply current. A fit is kept only when the live block is within 5 % of the vendor model's frequency and
//! duty in both benches; the record carries the measured values and the errors.
//!
//! Pin roles come from the pin names (TRIG, THRES, DISCHARGE, ...) or, for plain pin numbers, from the standard
//! DIP-8 555 and DIP-14 556 pinouts (and the 8 standard pins of the 10-pin STMicro packages). A subcircuit with
//! another pin order (no names, no standard numbering) is not this family's part and falls through.

use crate::fit_error::FitError;
use super::family::Family;
use super::*;
use bs_engine::analysis;
use serde_json::Value;

/// Bench: 555 astable, VCC = 5 V. Combo 1 is the datasheet-style 52 % duty; combo 2 a 76 % duty.
const VCC: f64 = 5.0;
const RA1: f64 = 1e3;
const RB1: f64 = 10e3;
const CT1: f64 = 10e-9;
const RA2: f64 = 10e3;
const RB2: f64 = 4.7e3;
const CT2: f64 = 10e-9;
/// Control-voltage decoupling: small, so the divider settles long before the measured window.
const CCV: f64 = 100e-12;
const RLOAD: f64 = 10e3;
/// Start of the measured window and end of the run.
const TWIN: f64 = 1.4e-3;
const TSTOP: f64 = 2.8e-3;
const TSTEP: f64 = 2e-7;
/// Limit of the frequency error (relative) and of the duty error (relative and absolute): 5 %.
const D_LIMIT: f64 = 0.05;
/// Above this supply current (A) and output drop (V) the part is bipolar, else CMOS: the engine's `family` defaults.
const IQ_BIPOLAR: f64 = 1.5e-3;
const VOH_DROP_BIPOLAR: f64 = 0.8;

// ------------------------------------------------------------------------------------------------------ pin roles

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum R {
    Gnd = 0,
    Vcc,
    Trig,
    Out,
    Reset,
    Ctrl,
    Thr,
    Dis,
}

const ROLE_WORDS: &[(&[&str], R)] = &[
    (&["GND", "VSS", "GROUND", "VEE", "DGND", "AGND", "VGND", "VN", "VSSA", "VSSD", "RTN", "COM", "V-"], R::Gnd),
    (&["VCC", "VDD", "V+", "VP", "VPLUS", "VS", "VSUP", "VBAT", "VDDIO", "VCCIO", "VPOS"], R::Vcc),
    (&["TRIG", "TRIGGER", "TRG", "TR", "TRIGB", "TRIGN", "TRIGGERB"], R::Trig),
    (&["OUT", "OUTPUT", "Q", "O", "OUTB", "OUTN"], R::Out),
    (&["RESET", "RES", "RST", "R", "RSTB", "RESETB", "RESETN", "RSTN", "MR", "CLR"], R::Reset),
    (&["CTRL", "CONTROL", "CONT", "CV", "CON", "CTL", "VC", "VOLT", "CTRLB"], R::Ctrl),
    (&["THR", "THRES", "THRESH", "THRESHOLD", "TH", "THRE", "THRESB", "THRESHOLDB"], R::Thr),
    (&["DIS", "DISCH", "DISCHARGE", "DSCH", "DISC", "DISB"], R::Dis),
];

/// A pin name as a timer role, with the optional unit number of a dual timer (`OUT1`, `THR2`).
fn role_word(name: &str) -> Option<(R, Option<u8>)> {
    let mut s: String = name.trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '-').collect();
    if s.is_empty() || s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(t) = s.strip_suffix("BAR") {
        s = t.to_string();
    }
    let known = |w: &str| ROLE_WORDS.iter().any(|(words, _)| words.contains(&w));
    // a trailing unit digit (1 or 2) names a half of a 556
    let mut unit = None;
    if s.len() > 1 && (s.ends_with('1') || s.ends_with('2')) {
        unit = s.pop().and_then(|c| c.to_digit(10)).map(|d| d as u8);
    }
    let mut base = s;
    if !known(&base) {
        if let Some(r) = base.strip_prefix('N').filter(|r| known(r)) {
            base = r.to_string();
        } else if let Some(r) = base.strip_suffix('N').or_else(|| base.strip_suffix('B')).filter(|r| known(r)) {
            base = r.to_string();
        }
    }
    let r = ROLE_WORDS.iter().find(|(words, _)| words.contains(&base.as_str())).map(|(_, r)| *r)?;
    Some((r, unit))
}

/// A layout: the subckt pin index of each `timer555` pin of one or two halves.
#[derive(Clone, Debug, PartialEq)]
enum Layout {
    Single { map: [usize; 8] },
    Dual { a: [usize; 8], b: [usize; 8] },
}

impl Layout {
    /// The halves as (engine pin -> subckt pin) maps.
    fn halves(&self) -> Vec<[usize; 8]> {
        match self {
            Layout::Single { map } => vec![*map],
            Layout::Dual { a, b } => vec![*a, *b],
        }
    }
    /// Every subckt pin the layout uses.
    fn used(&self) -> Vec<usize> {
        let mut u: Vec<usize> = self.halves().iter().flat_map(|m| m.iter().copied()).collect();
        u.sort_unstable();
        u.dedup();
        u
    }
}

/// The standard DIP-8 555 pinout by pin number: 1 GND, 2 TRIG, 3 OUT, 4 RESET, 5 CTRL, 6 THR, 7 DIS, 8 VCC.
fn std555_of(number: u8) -> Option<R> {
    Some(match number {
        1 => R::Gnd,
        2 => R::Trig,
        3 => R::Out,
        4 => R::Reset,
        5 => R::Ctrl,
        6 => R::Thr,
        7 => R::Dis,
        8 => R::Vcc,
        _ => return None,
    })
}

/// A numeric pin name (`3`, `3.0`? no: plain digits).
fn pin_number(name: &str) -> Option<u8> {
    let t = name.trim();
    t.parse::<u8>().ok()
}

/// Single 555 layout: by role names, or by the standard 8-pin numbering. Pins beyond the 8 standard ones (a
/// 10-pin or 9-pin package) are left open.
fn single_layout(names: &[String]) -> Option<Layout> {
    let mut by = [usize::MAX; 8];
    let mut named = 0;
    for (k, n) in names.iter().enumerate() {
        if let Some((r, _)) = role_word(n) {
            let i = r as usize;
            if by[i] == usize::MAX {
                by[i] = k;
                named += 1;
            }
        }
    }
    if named == 8 && by.iter().all(|&x| x != usize::MAX) {
        return Some(Layout::Single { map: engine_order(by) });
    }
    // numeric pin numbers: the standard DIP-8 555 pinout
    let mut by = [usize::MAX; 8];
    for (k, n) in names.iter().enumerate() {
        if let Some(d) = pin_number(n) {
            if let Some(r) = std555_of(d) {
                if by[r as usize] == usize::MAX {
                    by[r as usize] = k;
                }
            }
        }
    }
    if by.iter().all(|&x| x != usize::MAX) {
        return Some(Layout::Single { map: engine_order(by) });
    }
    None
}

/// `by` indexed by the role enum (Gnd, Vcc, Trig, Out, Reset, Ctrl, Thr, Dis) -> the engine's `timer555` pin
/// order (gnd, trig, out, reset, ctrl, thr, dis, vcc).
fn engine_order(by: [usize; 8]) -> [usize; 8] {
    [by[R::Gnd as usize], by[R::Trig as usize], by[R::Out as usize], by[R::Reset as usize], by[R::Ctrl as usize], by[R::Thr as usize], by[R::Dis as usize], by[R::Vcc as usize]]
}

/// Dual 556 layout: by role names with a unit number (`THR1` / `THR2`), else the standard DIP-14 556 pinout
/// (1 DIS1, 2 THR1, 3 CTRL1, 4 RST1, 5 OUT1, 6 TRIG1, 7 GND, 8 TRIG2, 9 OUT2, 10 RST2, 11 CTRL2, 12 THR2,
/// 13 DIS2, 14 VCC), numeric or with uninformative names in header order (`net-_u1-pad3_`).
fn dual_layout(names: &[String]) -> Option<Layout> {
    if names.len() != 14 {
        return None;
    }
    // by name, with unit numbers
    let mut a = [usize::MAX; 8];
    let mut b = [usize::MAX; 8];
    let mut common: [usize; 2] = [usize::MAX; 2];
    for (k, n) in names.iter().enumerate() {
        if let Some((r, unit)) = role_word(n) {
            let i = r as usize;
            match unit {
                Some(1) => a[i] = k,
                Some(2) => b[i] = k,
                None if matches!(r, R::Gnd | R::Vcc) => common[i % 2] = k,
                _ => {}
            }
        }
    }
    for i in 0..2 {
        if common[i] != usize::MAX {
            if a[i] == usize::MAX {
                a[i] = common[i];
            }
            if b[i] == usize::MAX {
                b[i] = common[i];
            }
        }
    }
    if a.iter().all(|&x| x != usize::MAX) && b.iter().all(|&x| x != usize::MAX) {
        return Some(Layout::Dual { a: engine_order(a), b: engine_order(b) });
    }
    // standard DIP-14 pinout: pin numbers, or uninformative names in header order
    let numeric: Vec<Option<u8>> = names.iter().map(|n| pin_number(n)).collect();
    let by_number = numeric.iter().all(|n| n.is_some_and(|d| (1..=14).contains(&d)));
    let by_position = names.iter().all(|n| {
        let u = n.trim().to_ascii_lowercase();
        u.starts_with("net-") || u.contains("pad") || u == "?" || u.starts_with("unconnected") || u.starts_with("nc")
    });
    let mut m = [0usize; 14];
    if by_number {
        for (k, n) in numeric.iter().enumerate() {
            if let Some(n) = n {
                m[(n - 1) as usize] = k;
            }
        }
    } else if by_position {
        for (k, x) in m.iter_mut().enumerate() {
            *x = k;
        }
    } else {
        return None;
    }
    // subckt pin index for standard 556 pins 1..14
    let at = |pin: usize| m[pin - 1];
    let a = [at(7), at(6), at(5), at(4), at(3), at(2), at(1), at(14)];
    let b = [at(7), at(8), at(9), at(10), at(11), at(12), at(13), at(14)];
    Some(Layout::Dual { a, b })
}

fn layout_of(names: &[String]) -> Option<Layout> {
    let signals = names.iter().filter(|n| !matches!(role(n), Role::Supply | Role::Ground) && !is_nc_name(n)).count();
    if names.len() == 14 && signals >= 12 {
        if let Some(l) = dual_layout(names) {
            return Some(l);
        }
    }
    single_layout(names)
}

// ------------------------------------------------------------------------------------------------------ bench

/// One astable measurement: frequency, duty, high and low times, and the output's high and low levels under the
/// 10 kOhm load (the output high is VCC less the output stage drop; the low is the saturation level).
#[derive(Clone, Copy, Debug)]
struct Meas {
    f: f64,
    duty: f64,
    th: f64,
    tl: f64,
    voh: f64,
    vol: f64,
}

/// Rising and falling 50 % crossings after `t0`.
fn edges(x: &[f64], y: &[f64], vth: f64, t0: f64) -> (Vec<f64>, Vec<f64>) {
    let (mut r, mut f) = (vec![], vec![]);
    for k in 1..x.len().min(y.len()) {
        if x[k] <= t0 {
            continue;
        }
        let (a, b) = (y[k - 1] - vth, y[k] - vth);
        if (a < 0.0 && b >= 0.0) || (a >= 0.0 && b < 0.0) {
            if b == a {
                continue;
            }
            let t = x[k - 1] + (x[k] - x[k - 1]) * (-a) / (b - a);
            if b > a {
                r.push(t);
            } else {
                f.push(t);
            }
        }
    }
    (r, f)
}

/// Frequency, duty and the high / low times from the crossings (the last five periods); the output levels are the
/// highest and lowest voltage after the measured window (the load is 10 kOhm).
fn from_edges(x: &[f64], y: &[f64], r: &[f64], f: &[f64], t0: f64) -> Option<Meas> {
    if r.len() < 4 || f.len() < 4 {
        return None;
    }
    let m = r.len().min(5);
    let (mut highs, mut pers) = (vec![], vec![]);
    for i in (r.len() - m)..r.len() {
        let Some(j) = f.iter().position(|&t| t > r[i]) else { continue };
        let Some(n) = r.iter().position(|&t| t > f[j]) else { continue };
        highs.push(f[j] - r[i]);
        pers.push(r[n] - r[i]);
    }
    if highs.len() < 2 {
        return None;
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (th, per) = (mean(&highs), mean(&pers));
    if !(per > 0.0) || !(th > 0.0) || th >= per {
        return None;
    }
    let tail = x.iter().position(|&t| t >= t0).unwrap_or(0);
    let (mut voh, mut vol) = (f64::NEG_INFINITY, f64::INFINITY);
    for &v in &y[tail.min(y.len())..] {
        voh = voh.max(v);
        vol = vol.min(v);
    }
    if !voh.is_finite() || !vol.is_finite() {
        return None;
    }
    Some(Meas { f: 1.0 / per, duty: th / per, th, tl: per - th, voh, vol })
}

/// Node names of the astable for one half (engine pin order gnd, trig, out, reset, ctrl, thr, dis, vcc).
fn set_half_nodes(rig: &mut PinRig, n: usize, map: &[usize; 8]) {
    rig.nodes = (0..n).map(|k| format!("nc{k}")).collect();
    let nodes = ["0", "thr", "out", "vs", "cv", "thr", "dis", "vs"];
    for (e, &pin) in map.iter().enumerate() {
        rig.nodes[pin] = nodes[e].to_string();
    }
}

/// Extra pins of the layout: open (1 GOhm to ground), so that an exposed internal node does not float.
fn open_pins(names_len: usize, used: &[usize], src: &mut Vec<String>) {
    for k in 0..names_len {
        if !used.contains(&k) {
            src.push(format!("RNC{k} nc{k} 0 1e9"));
        }
    }
}

fn run_reason(title: &str, f: &NgFail) -> String {
    format!("{title}: {}", f.message.chars().take(160).collect::<String>())
}

/// The vendor model's astable: the half on `map` runs RA / RB / C at VCC; every other pin is open.
fn vendor_astable(rig: &mut PinRig, n: usize, map: &[usize; 8], used: &[usize], ra: f64, rb: f64, ct: f64, title: &str) -> Result<Result<Meas, FitError>, NgFail> {
    set_half_nodes(rig, n, map);
    let mut src = vec![
        format!("VS vs 0 DC {VCC}"),
        format!("RA vs dis {ra:e}"),
        format!("RB dis thr {rb:e}"),
        format!("C1 thr 0 {ct:e}"),
        // a DC path for the timing node at the operating point (the capacitor is open there): 1 GOhm changes
        // nothing in the transient (against 11 kOhm) and lets models whose THR pin is otherwise floating converge
        format!("RTH thr 0 1e9"),
        format!("CCV cv 0 {CCV:e}"),
        format!("RO out 0 {RLOAD:e}"),
    ];
    open_pins(n, used, &mut src);
    let p = match rig.run(title, &src, &format!(".tran {TSTEP:e} {TSTOP:e} 0 {TSTEP:e}")) {
        Ok(p) => p,
        Err(f) => {
            if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                eprintln!("timer bench {title}: nodes [{}] model {}\nDECK:\n{}\nBENCH:\n{}", rig.nodes.join(" "), rig.model, rig.deck.lines.join("\n"), src.join("\n"));
            }
            if f.fatal || rig.dead {
                return Err(f);
            }
            return Ok(Err(run_reason(title, &f).into()));
        }
    };
    let Some(y) = p.get("v(out)") else { return Ok(Err(format!("{title}: the output pin does not move").into())) };
    let (r, f) = edges(&p.x, y, 0.5 * VCC, TWIN);
    if r.len() < 4 {
        return Ok(Err(format!("{title}: OUT does not oscillate ({} rising edges after {:.1} ms)", r.len(), TWIN * 1e3).into()));
    }
    match from_edges(&p.x, y, &r, &f, TWIN) {
        Some(m) => Ok(Ok(m)),
        None => Ok(Err(format!("{title}: OUT has no complete period ({} rises, {} falls)", r.len(), f.len()).into())),
    }
}

/// One operating point of a half: the divider resistance `rdiv` and the quiescent supply current `iq`. CTRL goes
/// through a resistor to ground; TRIG is high (no trigger), THR low (no threshold), RESET high, OUT and DIS open.
/// `V = Vth Rload / (Rload + Rth)` with `Rth = (2/3) rdiv`, and the supply current is `iq` plus the current the
/// divider itself draws from VCC: `rdiv` and `iq` follow.
fn vendor_ops(rig: &mut PinRig, n: usize, map: &[usize; 8], used: &[usize], title: &str) -> Result<Result<(f64, f64), FitError>, NgFail> {
    let run_op = |rig: &mut PinRig, map: &[usize; 8], nodes: [&str; 8], rload: f64| -> Result<Result<Plot, FitError>, NgFail> {
        rig.nodes = (0..n).map(|k| format!("nc{k}")).collect();
        for (e, &pin) in map.iter().enumerate() {
            rig.nodes[pin] = nodes[e].to_string();
        }
        let mut src = vec![
            format!("VS vs 0 DC {VCC}"),
            format!("RL0 cv 0 {rload:e}"),
            "RL1 out 0 1e9".to_string(),
            "RL2 nc_dis 0 1e9".to_string(),
        ];
        open_pins(n, used, &mut src);
        match rig.run(title, &src, ".op") {
            Ok(p) => Ok(Ok(p)),
            Err(f) => {
                if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                    eprintln!("timer op {title}: nodes [{}] model {}\nDECK:\n{}\nBENCH:\n{}\nERR: {}", rig.nodes.join(" "), rig.model, rig.deck.lines.join("\n"), src.join("\n"), f.message.chars().take(400).collect::<String>());
                }
                if f.fatal || rig.dead {
                    return Err(f);
                }
                Ok(Err(run_reason(title, &f).into()))
            }
        }
    };
    let cv = |p: &Plot| p.get("v(cv)").and_then(|v| v.first().copied());
    let isup = |p: &Plot| p.get("i(vs)").and_then(|v| v.first().copied()).map(|x| x.abs());
    let vth = 2.0 / 3.0 * VCC;
    // TRIG high, THR low, RESET high, CTRL loaded: the divider's Thevenin resistance is measured through 10 kOhm
    // (1 kOhm when the pin is high impedance; a pin that still reads Vth has the 2/3 level as a reference, no divider)
    let nodes = ["0", "vs", "out", "vs", "cv", "0", "nc_dis", "vs"];
    let mut p = match run_op(rig, map, nodes, 10e3)? {
        Ok(p) => p,
        Err(m) => return Ok(Err(m)),
    };
    let Some(vctl) = cv(&p) else { return Ok(Err(format!("{title}: no CTRL in the divider operating point").into())) };
    let (rdiv, _) = if (0.02..vth * 0.995).contains(&vctl) {
        ((1.5 * 10e3 * (vth - vctl) / vctl).clamp(100.0, 3e6), 10e3)
    } else if vctl < 0.02 {
        (3e6, 10e3)
    } else {
        p = match run_op(rig, map, nodes, 1e3)? {
            Ok(p) => p,
            Err(m) => return Ok(Err(m)),
        };
        match cv(&p) {
            Some(v) if v < 0.02 => (3e6, 1e3),
            Some(v) if v < vth * 0.995 => ((1.5 * 1e3 * (vth - v) / v).clamp(100.0, 3e6), 1e3),
            _ => (1e6, 1e3),
        }
    };
    let Some(isup) = isup(&p) else { return Ok(Err(format!("{title}: no supply current in the divider operating point").into())) };
    // the current the divider draws from VCC through its first resistor (VCC - VCTRL) / rdiv
    let vctl = cv(&p).unwrap_or(vth);
    let iq = (isup - (VCC - vctl) / rdiv).max(0.0);
    Ok(Ok((rdiv, iq)))
}

// ------------------------------------------------------------------------------------------------------ engine

/// The fitted `timer555` parameters.
#[derive(Clone, Copy, Debug)]
struct Params {
    rdiv: f64,
    kthr: f64,
    ktrig: f64,
    rdis: f64,
    voh_drop: f64,
    vol: f64,
    iq: f64,
    bipolar: bool,
}

fn place(parts: &mut Vec<Value>, labels: &mut Vec<Value>, x: &mut i32, id: &str, ty: &str, nets: &[&str], p: Value) {
    let mut pts = Vec::with_capacity(nets.len());
    for n in nets {
        *x += 2;
        let pt = json!([*x, 0]);
        if *n == "0" {
            parts.push(json!({"id": format!("G{x}"), "type": "gnd", "pins": [pt.clone()]}));
        } else {
            labels.push(json!({"name": n, "at": pt.clone()}));
        }
        pts.push(pt);
    }
    parts.push(json!({"id": id, "type": ty, "pins": pts, "p": p}));
}

/// The engine's own astable (a `timer555` in the same circuit); `None` when the engine refuses it or it does not
/// oscillate.
fn engine_astable(p: &Params, ra: f64, rb: f64, ct: f64) -> Option<Meas> {
    let (mut parts, mut labels, mut x) = (vec![], vec![], 0);
    place(&mut parts, &mut labels, &mut x, "V1", "vdc", &["vcc", "0"], json!({"v": VCC}));
    place(&mut parts, &mut labels, &mut x, "R1", "res", &["vcc", "dis"], json!({"r": ra}));
    place(&mut parts, &mut labels, &mut x, "R2", "res", &["dis", "thr"], json!({"r": rb}));
    place(&mut parts, &mut labels, &mut x, "C1", "cap", &["thr", "0"], json!({"c": ct}));
    place(&mut parts, &mut labels, &mut x, "C2", "cap", &["ctrl", "0"], json!({"c": CCV}));
    place(&mut parts, &mut labels, &mut x, "R3", "res", &["out", "0"], json!({"r": RLOAD}));
    let mut prm = Map::new();
    prm.insert("rdiv".into(), json!(p.rdiv));
    prm.insert("kthr".into(), json!(p.kthr));
    prm.insert("ktrig".into(), json!(p.ktrig));
    prm.insert("rdis".into(), json!(p.rdis));
    prm.insert("voh_drop".into(), json!(p.voh_drop));
    prm.insert("vol".into(), json!(p.vol));
    prm.insert("iq".into(), json!(p.iq));
    prm.insert("family".into(), json!(if p.bipolar { "bipolar" } else { "cmos" }));
    place(&mut parts, &mut labels, &mut x, "U1", "timer555", &["0", "thr", "out", "vcc", "ctrl", "thr", "dis", "vcc"], Value::Object(prm));
    let doc = json!({"bsc": 1, "name": "555 astable", "parts": parts, "wires": [], "labels": labels});
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    let c = match bs_engine::load(&doc.to_string()) {
        Ok(c) => c,
        Err(d) => {
            if dbg {
                eprintln!("engine astable: load refused: {:?}", d.first().map(|d| d.message.clone()));
            }
            return None;
        }
    };
    let w = match analysis::tran(&c, TSTOP, 1e-6) {
        Ok(w) => w,
        Err(d) => {
            if dbg {
                eprintln!("engine astable: tran failed: {:?}", d.first().map(|d| d.message.clone()));
            }
            return None;
        }
    };
    let Some(y) = w.get("V(out)") else {
        if dbg {
            eprintln!("engine astable: no V(out) among {:?}", w.series.iter().map(|s| s.name.clone()).collect::<Vec<_>>());
        }
        return None;
    };
    let (r, f) = edges(&w.t, &y.values, 0.5 * VCC, TWIN);
    let m = from_edges(&w.t, &y.values, &r, &f, TWIN);
    if m.is_none() && dbg {
        eprintln!("engine astable: {} rises, {} falls; out first {:.2} last {:.2}", r.len(), f.len(), y.values.first().copied().unwrap_or(0.0), y.values.last().copied().unwrap_or(0.0));
    }
    m
}

/// Analytic thresholds from the measured high and low times: with thresholds x = (2/3) ktrig and y = (2/3) kthr
/// of VCC, t_high = (RA + RB) C ln((1 - x) / (1 - y)) and t_low = (RB + rdis) C ln(y / x).
fn thresholds_of(th: f64, tl: f64, ra: f64, rb: f64, ct: f64, rdis: f64) -> Option<(f64, f64)> {
    let a = th / ((ra + rb) * ct);
    let b = tl / ((rb + rdis) * ct);
    if !(0.05..=3.0).contains(&a) || !(0.05..=3.0).contains(&b) {
        return None;
    }
    let den = (a + b).exp() - 1.0;
    if den <= 1e-6 {
        return None;
    }
    let x = (a.exp() - 1.0) / den;
    let y = x * b.exp();
    let (ktrig, kthr) = (1.5 * x, 1.5 * y);
    if (0.12..=0.95).contains(&ktrig) && (0.38..=1.5).contains(&kthr) {
        Some((ktrig, kthr))
    } else {
        None
    }
}

/// Solve the 3x3 system `j dx = -r` by Gaussian elimination (None when singular).
fn solve3(mut a: [[f64; 3]; 3], mut b: [f64; 3]) -> Option<[f64; 3]> {
    for i in 0..3 {
        let mut p = i;
        for k in (i + 1)..3 {
            if a[k][i].abs() > a[p][i].abs() {
                p = k;
            }
        }
        if a[p][i].abs() < 1e-12 {
            return None;
        }
        a.swap(i, p);
        b.swap(i, p);
        for k in (i + 1)..3 {
            let f = a[k][i] / a[i][i];
            for j in i..3 {
                a[k][j] -= f * a[i][j];
            }
            b[k] -= f * b[i];
        }
    }
    let mut x = [0.0; 3];
    for i in (0..3).rev() {
        let mut s = b[i];
        for j in (i + 1)..3 {
            s -= a[i][j] * x[j];
        }
        x[i] = s / a[i][i];
    }
    (x.iter().all(|v| v.is_finite())).then_some(x)
}

/// Gauss-Newton fit of `ktrig`, `kthr` and `rdis` to the high and low times of the astables. `two` includes the
/// second duty bench in the target (the two have different RB, so `rdis` is determined too); without it only the
/// first (52 % duty) bench is fitted, for a model whose timing is not a clean 555 at both duties. The best state
/// seen is kept when a step does not improve.
fn fit_engine(v1: &Meas, v2: &Meas, rdiv: f64, bipolar: bool, rdis0: f64, ktrig0: f64, kthr0: f64, voh_drop: f64, vol: f64, iq: f64, two: bool) -> Option<(Params, Meas, Meas)> {
    let mut p = Params { rdiv, kthr: kthr0, ktrig: ktrig0, rdis: rdis0, voh_drop, vol, iq, bipolar };
    let eval = |p: &Params| -> Option<(Meas, Meas)> { Some((engine_astable(p, RA1, RB1, CT1)?, engine_astable(p, RA2, RB2, CT2)?)) };
    let target = |m1: &Meas, m2: &Meas| -> [f64; 4] {
        let t = [(m1.th / v1.th).ln(), (m1.tl / v1.tl).ln(), (m2.th / v2.th).ln(), (m2.tl / v2.tl).ln()];
        if two {
            t
        } else {
            [t[0], t[1], 0.0, 0.0]
        }
    };
    let norm = |r: &[f64; 4]| -> f64 { r.iter().map(|x| x.abs()).fold(0.0f64, f64::max) };
    let mut cur = eval(&p)?;
    let mut best = (p, cur.0, cur.1, norm(&target(&cur.0, &cur.1)));
    for _ in 0..8 {
        let r = target(&cur.0, &cur.1);
        if norm(&r) < 0.003 {
            break;
        }
        // finite-difference Jacobian: log ktrig, log kthr, rdis
        let (du, dv, dw): (f64, f64, f64) = (0.05, 0.05, 0.02 * p.rdis.max(1.0));
        let mut cols = [[0.0; 4]; 3];
        for c in 0..3 {
            let mut q = p;
            let step: f64 = match c {
                0 => {
                    q.ktrig = p.ktrig * du.exp();
                    du
                }
                1 => {
                    q.kthr = p.kthr * dv.exp();
                    dv
                }
                _ => {
                    q.rdis = (p.rdis + dw).clamp(0.01, 500.0);
                    q.rdis - p.rdis
                }
            };
            if step.abs() < 1e-9 {
                continue;
            }
            let m = eval(&q)?;
            let rr = target(&m.0, &m.1);
            for i in 0..4 {
                cols[c][i] = (rr[i] - r[i]) / step;
            }
        }
        // normal equations J^T J dx = -J^T r
        let mut a = [[0.0; 3]; 3];
        let mut b = [0.0; 3];
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] = (0..4).map(|k| cols[i][k] * cols[j][k]).sum();
            }
            b[i] = -(0..4).map(|k| cols[i][k] * r[k]).sum::<f64>();
        }
        if !two {
            // only two unknowns: keep `rdis` at its default (the 2-parameter fit has no third row)
            a[2] = [0.0, 0.0, 1.0];
            b[2] = 0.0;
        }
        let Some(dx) = solve3(a, b) else { break };
        // try the Newton step, then half of it, then a quarter: keep the first that improves the best state
        let mut accepted = false;
        for scale in [1.0, 0.5, 0.25] {
            let mut np = p;
            let (d0, d1) = (dx[0] * scale, dx[1] * scale);
            let dr = dx[2] * scale;
            let (d0, d1) = (d0.clamp(-0.3, 0.3), d1.clamp(-0.3, 0.3));
            let dr = dr.clamp(-0.5 * p.rdis, 300.0);
            np.ktrig = (p.ktrig * d0.exp()).clamp(0.12, 0.95);
            np.kthr = (p.kthr * d1.exp()).clamp(0.38, 1.5);
            np.rdis = (p.rdis + dr).clamp(0.01, 500.0);
            let Some(m) = eval(&np) else { continue };
            let n = norm(&target(&m.0, &m.1));
            if n < best.3 {
                best = (np, m.0, m.1, n);
                p = np;
                cur = m;
                accepted = true;
                break;
            }
        }
        if !accepted {
            break;
        }
    }
    Some((best.0, best.1, best.2))
}

// ------------------------------------------------------------------------------------------------------ record

fn errors(m_e: &Meas, m_v: &Meas) -> (f64, f64, f64) {
    let ef = (m_e.f / m_v.f - 1.0).abs();
    let dd = (m_e.duty - m_v.duty).abs();
    let dr = if m_v.duty > 0.0 { dd / m_v.duty } else { f64::INFINITY };
    (ef, dd, dr)
}

struct HalfFit {
    map: [usize; 8],
    p: Params,
    v: [Meas; 2],
    e: [Meas; 2],
    /// worst frequency / duty errors over the benches the fit is kept within (both, or the 52 % one)
    ef: f64,
    dd: f64,
    dr: f64,
    /// both duty benches are in the fit
    two: bool,
    /// the second duty bench ran in ngspice
    has2: bool,
}

impl HalfFit {
    fn ratio(&self) -> f64 {
        self.ef.max(self.dd).max(self.dr) / D_LIMIT
    }
    fn pct(&self, x: f64) -> String {
        format!("{:+.2} %", 100.0 * x)
    }
    fn sentence(&self, name: &str) -> String {
        let p = &self.p;
        let bench = |k: usize| {
            format!(
                "vendor {:.3} kHz, {:.1} % duty, live block {:.3} kHz, {:.1} % duty (frequency {}, duty {})",
                self.v[k].f / 1e3,
                self.v[k].duty * 100.0,
                self.e[k].f / 1e3,
                self.e[k].duty * 100.0,
                self.pct(self.e[k].f / self.v[k].f - 1.0),
                self.pct(self.e[k].duty - self.v[k].duty),
            )
        };
        let second = if !self.has2 {
            "; the second duty bench (RA 10 kOhm / RB 4.7 kOhm) did not start in ngspice (the fit keeps the 52 % bench only)".to_string()
        } else if self.two {
            format!("; at RA 10 kOhm / RB 4.7 kOhm: {}", bench(1))
        } else {
            format!("; at RA 10 kOhm / RB 4.7 kOhm: {} (the model is not a clean 555 at both duties: the fit keeps the 52 % bench only)", bench(1))
        };
        format!(
            "{name}: astable RA 1 kOhm / RB 10 kOhm / 10 nF: {}{second}; timer555 rdiv {}Ohm, kthr {:.3}, ktrig {:.3}, rdis {}Ohm, {}",
            bench(0),
            eng(p.rdiv).trim(),
            p.kthr,
            p.ktrig,
            eng(p.rdis).trim(),
            if p.bipolar { "bipolar defaults" } else { "CMOS defaults" },
        )
    }
}

fn params_json(p: &Params) -> Value {
    let mut m = Map::new();
    m.insert("rdiv".into(), json!(sig(p.rdiv)));
    m.insert("kthr".into(), json!(sig(p.kthr)));
    m.insert("ktrig".into(), json!(sig(p.ktrig)));
    m.insert("rdis".into(), json!(sig(p.rdis)));
    m.insert("voh_drop".into(), json!(sig(p.voh_drop)));
    m.insert("vol".into(), json!(sig(p.vol)));
    m.insert("iq".into(), json!(sig(p.iq)));
    m.insert("family".into(), json!(if p.bipolar { "bipolar" } else { "cmos" }));
    Value::Object(m)
}

/// Fit one half: measure both astables and the operating point, then fit the engine's `timer555`. Both duty benches
/// are fitted when the model is a clean 555 at both; otherwise (e.g. a model whose timing changes with the duty) the
/// 52 % bench is fitted alone and the second bench is reported next to it.
fn fit_half(rig: &mut PinRig, n: usize, map: &[usize; 8], used: &[usize]) -> Result<Result<HalfFit, FitError>, NgFail> {
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    let m1 = match vendor_astable(rig, n, map, used, RA1, RB1, CT1, "timer astable")? {
        Ok(m) => m,
        Err(s) => return Ok(Err(s)),
    };
    // the second duty bench is a check, not a requirement to start: a model that will not converge there is fitted
    // at the 52 % bench alone (and the record says so)
    let (m2, has2) = match vendor_astable(rig, n, map, used, RA2, RB2, CT2, "timer astable (second duty)")? {
        Ok(m) => (m, true),
        Err(s) => {
            if dbg {
                eprintln!("timer half: second duty bench did not run: {}", s.chars().take(160).collect::<String>());
            }
            (m1, false)
        }
    };
    let (rdiv, iq) = match vendor_ops(rig, n, map, used, "timer operating point")? {
        Ok(x) => x,
        Err(s) => return Ok(Err(s)),
    };
    let (voh, vol) = (m1.voh, m1.vol);
    // a CMOS part has the 100 kOhm-style divider and a rail-to-rail output; a bipolar one the 5 kOhm divider with
    // the Darlington drop or the mA supply current. The 5 kOhm divider with a rail-to-rail output and a low supply
    // current is a behavioural model: the CMOS defaults fit it best.
    let bipolar = rdiv < 20e3 && (iq > IQ_BIPOLAR || VCC - voh > VOH_DROP_BIPOLAR);
    let rdis0 = if bipolar { 10.0 } else { 200.0 };
    if dbg {
        eprintln!(
            "timer half: vendor astable {:.1} Hz / {:.1} % and {:.1} Hz / {:.1} %; rdiv {:.0} iq {:.2} mA voh {:.2} vol {:.2} -> {}",
            m1.f,
            m1.duty * 100.0,
            m2.f,
            m2.duty * 100.0,
            rdiv,
            iq * 1e3,
            voh,
            vol,
            if bipolar { "bipolar" } else { "cmos" }
        );
    }
    let Some((ktrig0, kthr0)) = thresholds_of(m1.th, m1.tl, RA1, RB1, CT1, rdis0) else {
        return Ok(Err("timer-thresholds: the high and low times do not give 555 thresholds (the output does not follow the RC node)".into()));
    };
    let voh_drop = (VCC - voh).max(0.0);
    let vol = vol.max(0.0);
    let mut best: Option<(HalfFit, f64)> = None;
    let benches: &[bool] = if has2 { &[true, false] } else { &[false] };
    for &two in benches {
        let Some((p, e1, e2)) = fit_engine(&m1, &m2, rdiv, bipolar, rdis0, ktrig0, kthr0, voh_drop, vol, iq, two) else { continue };
        if dbg {
            eprintln!(
                "timer half ({} benches): start ktrig {:.3} kthr {:.3}; fitted ktrig {:.3} kthr {:.3} rdis {:.1}; engine {:.1} Hz / {:.1} % and {:.1} Hz / {:.1} %",
                if two { "both" } else { "52 %" },
                ktrig0,
                kthr0,
                p.ktrig,
                p.kthr,
                p.rdis,
                e1.f,
                e1.duty * 100.0,
                e2.f,
                e2.duty * 100.0
            );
        }
        let (ef1, dd1, dr1) = errors(&e1, &m1);
        let (ef2, dd2, dr2) = if has2 { errors(&e2, &m2) } else { (0.0, 0.0, 0.0) };
        let (ef, dd, dr) = if two { (ef1.max(ef2), dd1.max(dd2), dr1.max(dr2)) } else { (ef1, dd1, dr1) };
        let err = ef.max(dd).max(dr);
        let hf = HalfFit { map: *map, p, v: [m1, m2], e: [e1, e2], ef, dd, dr, two, has2 };
        if best.as_ref().is_none_or(|(_, e)| err < *e) {
            best = Some((hf, err));
        }
        if err <= D_LIMIT {
            break;
        }
    }
    match best {
        Some((hf, _)) => Ok(Ok(hf)),
        None => Ok(Err("timer-fit: the live timer555 does not oscillate in the astable bench".into())),
    }
}

/// 555 timers (`timer555`) and 556 dual timers (two `timer555` units in a `multi` record).
pub struct TimerFamily;

impl Family for TimerFamily {
    fn name(&self) -> &'static str {
        "timer"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        job.kind == "timer" || (matches!(job.mpn.to_ascii_uppercase().as_str(), m if m.contains("555") || m.contains("556")) && layout_of(pins).is_some())
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some(layout) = layout_of(pins) else {
            *why = Some("timer-pins: the pins are not a 555 (8 standard pins or named) or a 556 (14 standard pins or named)".into());
            return Ok(None);
        };
        let used = layout.used();
        let mut fits = vec![];
        let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
        if dbg {
            eprintln!("timer fit {}: pins {:?} layout {:?}", job.mpn, pins, layout);
        }
        for (h, map) in layout.halves().iter().enumerate() {
            let r = match fit_half(rig, pins.len(), map, &used) {
                Ok(r) => r,
                Err(f) => {
                    if dbg {
                        eprintln!("timer fit {}: half {} fatal: {}", job.mpn, h + 1, f.message.chars().take(300).collect::<String>());
                    }
                    return Err(f);
                }
            };
            match r {
                Ok(f) => fits.push(f),
                Err(m) => {
                    if dbg {
                        eprintln!("timer fit {}: half {}: {m}", job.mpn, h + 1);
                    }
                    *why = Some(format!("{}{m}", if h == 0 { "" } else { "half 2: " }));
                    return Ok(None);
                }
            }
        }
        let ratio = fits.iter().map(|f| f.ratio()).fold(0.0f64, f64::max);
        let over_limit = ratio > 1.0 + 1e-9;
        let (equiv, subject) = match fits.as_slice() {
            [f] => (json!({"type": "timer555", "p": params_json(&f.p), "pins": f.map}), String::new()),
            [_, _] => {
                let units: Vec<Value> = fits.iter().map(|f| json!({"type": "timer555", "p": params_json(&f.p), "pins": f.map})).collect();
                (json!({"type": "multi", "units": units}), " (two timer555 units, shared supply)".to_string())
            }
            _ => unreachable!(),
        };
        let mut detail = String::from("555 astable measured in ngspice at 5 V; ");
        for (k, f) in fits.iter().enumerate() {
            if k > 0 {
                detail.push_str("; ");
            }
            detail.push_str(&f.sentence(&format!("half {}", k + 1)));
        }
        detail.push_str(&format!(". Live block `{}`{}", if fits.len() == 1 { "timer555" } else { "multi" }, subject));
        if over_limit {
            detail.push_str(&format!("; OVER THE LIMIT: worst frequency / duty error {:.1} % (limit {:.0} %)", ratio * D_LIMIT * 100.0, D_LIMIT * 100.0));
        }
        // the user text names the frequency and the duty at the 52 % bench for each 555, and the worst error against the limit
        let err_pct = ratio * D_LIMIT * 100.0;
        let lim = format!("{:.0} %", D_LIMIT * 100.0);
        let mut ht = HowText::new("Measured on the vendor model at 5 V");
        ht.figure(if fits.len() == 1 { "555 astable".to_string() } else { "two 555 astables on one package".to_string() });
        for (k, f) in fits.iter().enumerate() {
            let which = if fits.len() == 1 { String::new() } else { format!("half {}: ", k + 1) };
            ht.figure(format!("{which}frequency {:.3} kHz at {:.1} % duty", f.v[0].f / 1e3, f.v[0].duty * 100.0));
        }
        if over_limit {
            ht.figure(format!("error {err_pct:.1} % over the {lim} limit"));
            ht.not_modelled(format!("a match within the {lim} limit"));
        } else {
            ht.figure(format!("error {err_pct:.1} % within the {lim} limit"));
        }
        if fits.iter().any(|f| !f.two) {
            ht.not_modelled("the second duty bench");
        }
        Ok(Some(EquivOut {
            id: job.id.clone(),
            mpn: job.mpn.clone(),
            kind: job.kind.clone(),
            status: "fit".into(),
            family: "timer".into(),
            equiv: Some(equiv),
            err: sig(ratio * D_LIMIT),
            max: sig(ratio * D_LIMIT),
            band: (0.0, 0.0),
            limit: D_LIMIT,
            over_limit,
            how: ht.how(),
            detail,
            ..Default::default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn timer_roles_and_pinouts() {
        // named pins, reversed order, active-low suffixes
        let n = names("GND TRIGGERbar OUTPUT RESETbar CONTROL THRESHOLD DISCHARGE VCC");
        assert_eq!(single_layout(&n), Some(Layout::Single { map: [0, 1, 2, 3, 4, 5, 6, 7] }));
        let n = names("VCC OUT DIS THR CTRL RESET TRIG GND");
        assert_eq!(single_layout(&n), Some(Layout::Single { map: [7, 6, 1, 5, 4, 3, 2, 0] }));
        // numbers: the standard DIP-8 pinout, in any header order
        let n = names("8 7 6 5 4 3 2 1");
        assert_eq!(single_layout(&n), Some(Layout::Single { map: [7, 6, 5, 4, 3, 2, 1, 0] }));
        // a 10-pin package: the 8 standard pins, two open
        let n = names("1 2 3 4 5 6 7 8 9 10");
        assert_eq!(single_layout(&n), Some(Layout::Single { map: [0, 1, 2, 3, 4, 5, 6, 7] }));
        // 14-pin 556 numbers: two halves, shared GND (7) and VCC (14)
        let n: Vec<String> = (1..=14).map(|k| k.to_string()).collect();
        assert_eq!(dual_layout(&n), Some(Layout::Dual { a: [6, 5, 4, 3, 2, 1, 0, 13], b: [6, 7, 8, 9, 10, 11, 12, 13] }));
        // net-named 14-pin 556 in package order
        let n: Vec<String> = (1..=14).map(|k| format!("net-_u1-pad{k}_")).collect();
        assert_eq!(dual_layout(&n), Some(Layout::Dual { a: [6, 5, 4, 3, 2, 1, 0, 13], b: [6, 7, 8, 9, 10, 11, 12, 13] }));
        // named 556 pins
        let n = names("DIS1 THR1 CTRL1 RST1 OUT1 TRIG1 GND TRIG2 OUT2 RST2 CTRL2 THR2 DIS2 VCC");
        assert_eq!(dual_layout(&n), Some(Layout::Dual { a: [6, 5, 4, 3, 2, 1, 0, 13], b: [6, 7, 8, 9, 10, 11, 12, 13] }));
        // a non-standard 8-pin numbering is not a 555 layout
        let n = names("22 14 7 6 15 16 3 13");
        assert_eq!(single_layout(&n), None);
        // ... unless the names say what the pins do
        let n = names("VN TRIGGERbar OUTPUT RESETbar CONTROL THRESHOLD DISCHARGE VP");
        assert!(single_layout(&n).is_some());
    }

    #[test]
    fn analytic_thresholds_are_the_555_ones() {
        // RA 1k, RB 10k, C 10n, rdis 10: t_high = ln2 * 11k * 10n, t_low = ln2 * 10.01k * 10n
        let (th, tl) = (std::f64::consts::LN_2 * 11e3 * 10e-9, std::f64::consts::LN_2 * 10.01e3 * 10e-9);
        let (kt, kh) = thresholds_of(th, tl, 1e3, 10e3, 10e-9, 10.0).unwrap();
        assert!((kt - 0.5).abs() < 1e-6, "{kt}");
        assert!((kh - 1.0).abs() < 1e-6, "{kh}");
        // a 20 % longer low time with the same high time: both levels move down, and the thresholds reproduce
        // the measured times again (x = (2/3) ktrig, y = (2/3) kthr; t_high = (RA+RB) C ln((1-x)/(1-y)),
        // t_low = (RB+rdis) C ln(y/x))
        let (kt, kh) = thresholds_of(th, tl * 1.2, 1e3, 10e3, 10e-9, 10.0).unwrap();
        assert!(kt < 0.5 && kh < 1.0, "{kt} {kh}");
        let (x, y) = (kt / 1.5, kh / 1.5);
        let th2 = (1e3 + 10e3) * 10e-9 * ((1.0 - x) / (1.0 - y)).ln();
        let tl2 = (10e3 + 10.0) * 10e-9 * (y / x).ln();
        assert!((th2 / th - 1.0).abs() < 1e-9 && (tl2 / (tl * 1.2) - 1.0).abs() < 1e-9, "{th2} {tl2}");
    }

    #[test]
    fn the_engine_astable_runs_at_the_555_rate() {
        // the bipolar defaults of the engine: 1.44 / ((RA + 2 RB) C) with rdis 10 Ohm
        let p = Params { rdiv: 5000.0, kthr: 1.0, ktrig: 0.5, rdis: 10.0, voh_drop: 1.7, vol: 0.1, iq: 3e-3, bipolar: true };
        let m = engine_astable(&p, RA1, RB1, CT1).expect("the engine's timer555 oscillates");
        let f_exp = 1.44 / ((RA1 + 2.0 * RB1) * CT1);
        assert!((m.f / f_exp - 1.0).abs() < 0.02, "{} Hz vs {}", m.f, f_exp);
        assert!((m.duty - 0.524).abs() < 0.02, "duty {}", m.duty);
        // the second bench: 76 % duty
        let m = engine_astable(&p, RA2, RB2, CT2).unwrap();
        assert!((m.duty - (RA2 + RB2) / (RA2 + 2.0 * RB2)).abs() < 0.02, "duty {}", m.duty);
    }

    /// A behavioural 555 and a 556 in a temporary library: the family measures them in ngspice, fits the engine's
    /// timer555, and the fitted record's parameters are the ones the model was built with.
    const T555_LIB: &str = "
.SUBCKT T555 GND TRIG OUT RESET CTRL THR DIS VCC
R1 VCC CTRL 5k
R2 CTRL MID 5k
R3 MID GND 5k
BQ SETC 0 V = (V(TRIG,GND) < 0.5*V(CTRL,GND) && V(RESET,GND) > 0.7) ? 5 : 0
BR RSTC 0 V = (V(THR,GND) > V(CTRL,GND) || V(RESET,GND) < 0.7) ? 5 : 0
S1 VCC S SETC 0 SW
S2 S 0 RSTC 0 SW
CS S 0 10p
BOUT OUT GND V = V(S,GND) > 2.5 ? 3.3 : 0.1
BDIS DISC 0 V = V(S,GND) > 2.5 ? 0 : 5
S3 DIS GND DISC 0 SW
IQ VCC GND 3m
.MODEL SW SW(VT=2.5 VH=0.2 RON=100 ROFF=1e12)
.ENDS T555
.SUBCKT T556 1 2 3 4 5 6 7 8 9 10 11 12 13 14
X1 7 6 5 4 3 2 1 14 T555
X2 7 8 9 10 11 12 13 14 T555
.ENDS T556
";

    #[test]
    fn worker_fits_a_555_and_a_556_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-timer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.lib");
        std::fs::write(&file, T555_LIB).unwrap();
        let line_of = |name: &str| T555_LIB.lines().position(|l| l.to_ascii_uppercase().starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str| EquivJob { id: name.into(), mpn: name.into(), kind: "timer".into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() };
        let o = w.run(&job("T555"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "timer"), "{} {}", o.reason, o.how);
        assert!(!o.over_limit, "{}", o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["type"].as_str(), &e["pins"]), (Some("timer555"), &json!([0, 1, 2, 3, 4, 5, 6, 7])), "{e}");
        let p = &e["p"];
        assert!((p["rdiv"].as_f64().unwrap() / 5000.0 - 1.0).abs() < 0.1, "{p}");
        assert!((p["kthr"].as_f64().unwrap() - 1.0).abs() < 0.06, "{p}");
        assert!((p["ktrig"].as_f64().unwrap() - 0.5).abs() < 0.04, "{p}");
        assert!((p["voh_drop"].as_f64().unwrap() - 1.7).abs() < 0.05, "{p}");
        assert!((p["vol"].as_f64().unwrap() - 0.1).abs() < 0.05, "{p}");
        assert_eq!(p["family"].as_str(), Some("bipolar"), "{p}");
        assert!((p["iq"].as_f64().unwrap() / 3e-3 - 1.0).abs() < 0.15, "{p}");
        assert!(o.err < 0.05, "err {} how {}", o.err, o.how);
        assert!(o.how.contains("astable"), "{}", o.how);
        // the 556: two timer555 units on the package pins, shared supply
        let o = w.run(&job("T556"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "timer"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["type"].as_str(), Some("multi"), "{e}");
        let us = e["units"].as_array().unwrap();
        assert_eq!(us.len(), 2);
        assert_eq!(us[0]["pins"], json!([6, 5, 4, 3, 2, 1, 0, 13]));
        assert_eq!(us[1]["pins"], json!([6, 7, 8, 9, 10, 11, 12, 13]));
        assert_eq!(us[0]["p"]["family"].as_str(), Some("bipolar"));
        assert!(us[1]["p"]["kthr"].as_f64().unwrap() > 0.9, "{e}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
