//! Flip-flops, latches and registers of the multi-pin family (`bspice models equiv --family multi`): JK flip-flops, D latches,
//! multi-unit D / JK / latch packages (174, 175, 273, 377, 75, 78 ...). They map onto the engine's sequential `gate` units
//! (`ff_d`, `ff_jk`, `latch_d` with `_s _r _oe _nq _p`, see `devices/ext/digital.rs`); a package of several units is a `multi`
//! record (`{type: "multi", units: [{type: "gate", variant, p, pins}, ...]}`, `devices/subckt.rs`).
//!
//! Every mapping is measured in ngspice. One transient drives all units with pseudo-random data and checks, for each
//! hypothesis (rising or falling clock edge, latch open while the enable is high or low), what every output does after every
//! clock edge; then each set / reset pin is asserted by itself with the clock idle and must force the output.

use crate::fit_error::FitError;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeqKind {
    Jk,
    D,
    Latch,
}

/// What a control pin does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtlKind {
    /// asynchronous set (preset)
    Set,
    /// asynchronous reset (clear)
    Rst,
    /// output enable
    Oe,
    /// clock / count enable and the like: held at the enabling level, does nothing in the live block
    Hold,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeqCtl {
    pub pin: usize,
    pub kind: CtlKind,
    /// the level that leaves the pin out of the way (the guess from its name)
    pub idle: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeqUnit {
    /// D, or J and K
    pub data: Vec<usize>,
    pub q: usize,
    pub qn: Option<usize>,
    /// indexes into `SeqPins::ctl`
    pub set: Option<usize>,
    pub rst: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeqPins {
    pub kind: SeqKind,
    pub clk: usize,
    pub units: Vec<SeqUnit>,
    pub ctl: Vec<SeqCtl>,
    pub jinv: bool,
    pub kinv: bool,
    /// J (and K) inputs per unit, ANDed (a single unit with J1 J2 J3 / K1 K2 K3); the unit's `data` then lists the J pins, then the K pins
    pub nj: usize,
    /// bit i = input i of J / K is inverted (JBAR, KBAR) when `nj` > 1
    pub jmask: u32,
    pub kmask: u32,
}

/// A parsed pin name: unit number (prefix or suffix digits), base word, and whether the name marks it inverted / active low.
#[derive(Clone, Debug, PartialEq)]
struct Tok {
    idx: Option<usize>,
    base: String,
    low: bool,
}

fn tok(name: &str) -> Tok {
    let raw = name.trim();
    // an active-low pin is marked by a leading `~`, `/`, `!` or `_` (FOSSEE `_CLR`, `_Q1`) or a trailing `BAR`
    let mut low = raw.starts_with(['~', '/', '!', '_']);
    let mut s = raw.to_ascii_uppercase().replace(['_', ' ', '~', '-', '/', '!'], "");
    if let Some(t) = s.strip_suffix("BAR") {
        s = t.to_string();
        low = true;
    }
    // the unit number is the digit run anywhere in the name: 1CLK, D0, Q1B (Q1 bar), CLK2
    let (mut idx, mut base, mut digits) = (None, String::new(), String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                if idx.is_none() {
                    idx = digits.parse().ok();
                }
                digits.clear();
            }
            base.push(c);
        }
    }
    if !digits.is_empty() && idx.is_none() {
        idx = digits.parse().ok();
    }
    Tok { idx, base, low }
}

/// Control word of a pin name: kind and whether it is active low (names such as `CLRBAR`, `PRE_N`, `nCLR`, `OCBAR`).
fn ctl_of(name: &str) -> Option<(CtlKind, bool, Option<usize>)> {
    let t = tok(name);
    let mut w = t.base.clone();
    let mut low = t.low;
    const SET: &[&str] = &["PRE", "PR", "PRESET", "S", "SET", "SD", "SETB"];
    const RST: &[&str] = &["CLR", "CLEAR", "R", "RESET", "RD", "CD", "MR", "RST", "CL", "RS"];
    const OE: &[&str] = &["OE", "OC", "OUTEN", "OUTENAB", "OUTENABLE", "OUTBAR", "OUT", "OENAB"];
    const HOLD: &[&str] = &["CE", "EN", "E", "CLKEN", "G", "CKE", "ENAB", "ENABG", "ENABLE", "CEN", "CLKENB", "OENB"];
    let known = |w: &str| SET.contains(&w) || RST.contains(&w) || OE.contains(&w) || HOLD.contains(&w);
    if !known(&w) {
        if let Some(r) = w.strip_prefix('N').filter(|r| known(r)) {
            w = r.to_string();
            low = true;
        } else if let Some(r) = w.strip_suffix('N').or_else(|| w.strip_suffix('B')).filter(|r| known(r)) {
            w = r.to_string();
            low = true;
        }
    }
    let k = if SET.contains(&w.as_str()) {
        CtlKind::Set
    } else if RST.contains(&w.as_str()) {
        CtlKind::Rst
    } else if OE.contains(&w.as_str()) {
        CtlKind::Oe
    } else if HOLD.contains(&w.as_str()) {
        CtlKind::Hold
    } else {
        return None;
    };
    Some((k, low, t.idx))
}

fn is_clock_word(b: &str) -> bool {
    matches!(b, "CLK" | "CP" | "CK" | "CLOCK" | "CLKI" | "CKI" | "C" | "CLKIN")
}

/// The pins of a flip-flop / latch package. The hypotheses (`SeqKind`) tried for the same names are returned in order:
/// JK, else D flip-flop and latch when only a `C` pin could be either.
pub fn seq_pins(names: &[String]) -> Vec<SeqPins> {
    let toks: Vec<Tok> = names.iter().map(|n| tok(n)).collect();
    let skip = |k: usize| matches!(role(&names[k]), Role::Supply | Role::Ground) || is_nc_name(&names[k]);
    // data, outputs by unit index
    let mut d: Vec<(Option<usize>, usize)> = vec![];
    let (mut j, mut kk, mut qs, mut qns) = (vec![], vec![], vec![], vec![]);
    let (mut jinv, mut kinv) = (false, false);
    let mut clocks: Vec<usize> = vec![];
    // pins named like a latch enable (LE, LAT, GATE ...); G / E / EN are controls (held enabled on a flip-flop)
    let mut enables: Vec<usize> = vec![];
    let mut ctls: Vec<(usize, CtlKind, bool, Option<usize>)> = vec![];
    for (k, t) in toks.iter().enumerate() {
        if skip(k) {
            continue;
        }
        let b = t.base.as_str();
        match b {
            "D" | "DATA" | "DIN" if !t.low => d.push((t.idx, k)),
            "J" => {
                j.push((t.idx, k));
                jinv |= t.low;
            }
            "K" => {
                kk.push((t.idx, k));
                kinv |= t.low;
            }
            "Q" if !t.low => qs.push((t.idx, k)),
            "Q" | "QN" | "QB" | "NQ" | "QNOT" | "QZ" => qns.push((t.idx, k)),
            _ => {
                if is_clock_word(b) {
                    clocks.push(k);
                } else if matches!(b, "LE" | "LAT" | "LATCH" | "GATE" | "LATCHEN" | "LEN") && !t.low {
                    enables.push(k);
                } else if let Some((ck, low, idx)) = ctl_of(&names[k]) {
                    ctls.push((k, ck, low, idx));
                } else {
                    return vec![];
                }
            }
        }
    }
    // "J1 J2 J3 / K1 K2 K3" on a single unit (one Q) are AND inputs: the unit's first J and K stand for them in the loop below and
    // the lists are put back in the unit afterwards
    let mut jk_multi: Option<(Vec<usize>, Vec<usize>, u32, u32)> = None;
    if qs.len() == 1 && qns.len() <= 1 && d.is_empty() && (j.len() >= 2 || kk.len() >= 2) && j.len() == kk.len() && j.len() <= 3 {
        let order = |v: &Vec<(Option<usize>, usize)>| -> (Vec<usize>, u32) {
            let mut o: Vec<(usize, usize, bool)> = v.iter().map(|&(i, p)| (i.unwrap_or(99), p, tok(&names[p]).low)).collect();
            o.sort();
            let mask = o.iter().enumerate().map(|(t, x)| (x.2 as u32) << t).sum();
            (o.iter().map(|x| x.1).collect(), mask)
        };
        let ((jp, jm), (kp, km)) = (order(&j), order(&kk));
        j = vec![(None, jp[0])];
        kk = vec![(None, kp[0])];
        jk_multi = Some((jp, kp, jm, km));
    }
    // "J1 J2 J3" (several J inputs per unit of a package) are not AND inputs and the unit block does not have them
    let multi_in = |v: &Vec<(Option<usize>, usize)>| {
        let mut u: Vec<Option<usize>> = v.iter().map(|x| x.0).collect();
        u.sort();
        u.dedup();
        u.len() != v.len()
    };
    if multi_in(&j) || multi_in(&kk) || multi_in(&d) || multi_in(&qs) || multi_in(&qns) {
        return vec![];
    }
    let hold: Vec<usize> = ctls.iter().filter(|c| c.1 == CtlKind::Hold).map(|c| c.0).collect();
    let c_only = clocks.len() == 1 && tok(&names[clocks[0]]).base == "C";
    let kind_set: Vec<SeqKind> = if !j.is_empty() || !kk.is_empty() {
        vec![SeqKind::Jk]
    } else if !d.is_empty() {
        let mut v = vec![];
        if clocks.len() == 1 && enables.is_empty() {
            v.push(SeqKind::D);
        }
        if (enables.len() == 1 && clocks.is_empty()) || (c_only && enables.is_empty()) || (clocks.is_empty() && enables.is_empty() && hold.len() == 1) {
            v.push(SeqKind::Latch);
        }
        v
    } else {
        return vec![];
    };
    let mut out = vec![];
    for kind in kind_set {
        // the clock (D, JK) or enable (latch) pin: exactly one
        let clk = match kind {
            SeqKind::Latch => enables.first().copied().or_else(|| if c_only { Some(clocks[0]) } else { None }).or_else(|| if clocks.is_empty() && hold.len() == 1 { Some(hold[0]) } else { None }),
            _ => (clocks.len() == 1).then(|| clocks[0]),
        };
        let Some(clk) = clk else { continue };
        // units by index
        let mut idxs: Vec<Option<usize>> = match kind {
            SeqKind::Jk => j.iter().map(|x| x.0).collect(),
            _ => d.iter().map(|x| x.0).collect(),
        };
        idxs.sort();
        idxs.dedup();
        if idxs.is_empty() || idxs.len() > 16 {
            continue;
        }
        // all indexed or a single unit without index
        if idxs.len() > 1 && idxs.iter().any(|i| i.is_none()) {
            continue;
        }
        let find = |v: &Vec<(Option<usize>, usize)>, i: Option<usize>| v.iter().find(|x| x.0 == i).map(|x| x.1);
        let mut units = vec![];
        let mut ok = true;
        let mut pin_ctl: Vec<SeqCtl> = vec![];
        let has_qn = qns.len() == idxs.len() && idxs.iter().all(|&i| find(&qns, i).is_some());
        for &i in &idxs {
            let data: Vec<usize> = match kind {
                SeqKind::Jk => match (find(&j, i), find(&kk, i)) {
                    (Some(a), Some(b)) => vec![a, b],
                    _ => {
                        ok = false;
                        break;
                    }
                },
                _ => match find(&d, i) {
                    Some(a) => vec![a],
                    None => {
                        ok = false;
                        break;
                    }
                },
            };
            let Some(q) = find(&qs, i) else {
                ok = false;
                break;
            };
            let data = match (&jk_multi, kind) {
                (Some((jp, kp, _, _)), SeqKind::Jk) => jp.iter().chain(kp.iter()).copied().collect(),
                _ => data,
            };
            units.push(SeqUnit { data, q, qn: if has_qn { find(&qns, i) } else { None }, set: None, rst: None });
        }
        if !ok || units.is_empty() || (!has_qn && !qns.is_empty()) || qs.len() != units.len() {
            continue;
        }
        // controls: a shared pin (no unit number) serves every unit, a numbered one its unit
        let mut seen_pins: Vec<usize> = vec![];
        for &(pin, ck, low, idx) in &ctls {
            if pin == clk {
                continue;
            }
            // the idle level: an active-low reset / set idles high; an enable (output, clock) idles at its enabling level
            let idle = if matches!(ck, CtlKind::Set | CtlKind::Rst) { low } else { !low };
            if !seen_pins.contains(&pin) {
                seen_pins.push(pin);
                pin_ctl.push(SeqCtl { pin, kind: ck, idle });
            }
            let ci = pin_ctl.iter().position(|c| c.pin == pin).unwrap();
            let targets: Vec<usize> = match idx {
                Some(i) if units.len() > 1 || idxs[0] == Some(i) => idxs.iter().position(|&x| x == Some(i)).into_iter().collect(),
                _ => (0..units.len()).collect(),
            };
            for u in targets {
                let slot = match ck {
                    CtlKind::Set => &mut units[u].set,
                    CtlKind::Rst => &mut units[u].rst,
                    _ => continue,
                };
                if slot.is_some_and(|s| s != ci) {
                    ok = false;
                }
                *slot = Some(ci);
            }
        }
        if !ok {
            continue;
        }
        // set / reset on all units or none; at most one output-enable pin; a handful of controls
        let all_set = units.iter().all(|u| u.set.is_some());
        let all_rst = units.iter().all(|u| u.rst.is_some());
        if (!all_set && units.iter().any(|u| u.set.is_some())) || (!all_rst && units.iter().any(|u| u.rst.is_some())) {
            continue;
        }
        if pin_ctl.iter().filter(|c| c.kind == CtlKind::Oe).count() > 1 || pin_ctl.len() > 6 {
            continue;
        }
        // every signal pin is the clock, a unit's data / output or a control
        let mapped = |k: usize| k == clk || pin_ctl.iter().any(|c| c.pin == k) || units.iter().any(|u| u.data.contains(&k) || u.q == k || u.qn == Some(k));
        if (0..names.len()).any(|k| !skip(k) && !mapped(k)) {
            continue;
        }
        let (nj, jmask, kmask) = match (&jk_multi, kind) {
            (Some((jp, _, jm, km)), SeqKind::Jk) => (jp.len(), *jm, *km),
            _ => (1, 0, 0),
        };
        let base = SeqPins { kind, clk, units, ctl: pin_ctl, jinv: if nj > 1 { jmask & 1 == 1 } else { jinv }, kinv: if nj > 1 { kmask & 1 == 1 } else { kinv }, nj, jmask, kmask };
        // a model whose J or K input acts inverted without its pin name saying so (74HCT109's K): the bench tries
        // the other polarities after the plain reading, and the record then sets `jinv` / `kinv`
        let try_inv = base.kind == SeqKind::Jk && base.nj == 1 && !base.jinv && !base.kinv;
        out.push(base.clone());
        if try_inv {
            for (ji, ki) in [(false, true), (true, false), (true, true)] {
                let mut alt = base.clone();
                alt.jinv = ji;
                alt.kinv = ki;
                out.push(alt);
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------------ bench

/// Result of the sequential bench.
#[derive(Clone, Debug)]
pub struct SeqCheck {
    /// falling clock edge / latch open while the enable is low
    pub neg: bool,
    pub tpd: Option<f64>,
    /// idle level of each control of `SeqPins::ctl`
    pub held: Vec<bool>,
    /// the set and reset pins force the outputs (verified); false = they were left out of the record
    pub async_ok: bool,
}

const PER: f64 = 1e-6;
const T0: f64 = 0.3e-6;
const TR: f64 = 1e-9;
const NPER: usize = 16;
/// J, K per clock period (the first two set the state; every combination occurs with the output low and high).
const JK_PAT: [(bool, bool); 16] = [
    (false, true),
    (true, false),
    (false, false),
    (true, true),
    (true, true),
    (false, true),
    (true, true),
    (true, false),
    (false, false),
    (true, true),
    (false, true),
    (false, false),
    (true, false),
    (true, true),
    (false, false),
    (true, false),
];

/// Pseudo-random bit `k` of unit `u`.
fn bit(u: usize, k: usize, salt: u32) -> bool {
    const A: u32 = 0b1011_0010_1101_0110_0110_1001_1100_0101;
    (A.rotate_left((3 * u as u32 + 5 * salt) % 32) >> ((k * 7 + u * 3 + salt as usize) % 32)) & 1 == 1
}

fn jk_bits(u: usize, k: usize) -> (bool, bool) {
    if u % 2 == 0 {
        JK_PAT[k % 16]
    } else {
        JK_PAT[15 - k % 16]
    }
}

/// Append a step to `v` at time `t` (a ramp of TR).
fn step(v: &mut Vec<(f64, f64)>, t: f64, x: f64) {
    let last = v.last().copied().unwrap_or((0.0, x));
    if (last.1 - x).abs() < 1e-12 {
        return;
    }
    let t = t.max(last.0 + 2.0 * TR);
    v.push((t, last.1));
    v.push((t + TR, x));
}

fn run_once(rig: &mut PinRig, names: &[String], sp: &SeqPins, vdd: f64, held: &[bool]) -> Result<Plot, NgFail> {
    let pin_node = |k: usize| -> Option<String> {
        if k == sp.clk {
            return Some("clk".into());
        }
        for (u, un) in sp.units.iter().enumerate() {
            if un.data.contains(&k) {
                return Some(format!("in{k}"));
            }
            if un.q == k {
                return Some(format!("q{u}"));
            }
            if un.qn == Some(k) {
                return Some(format!("qn{u}"));
            }
        }
        sp.ctl.iter().position(|c| c.pin == k).map(|i| format!("c{i}"))
    };
    set_nodes(rig, names, &pin_node);
    let v = |b: bool| if b { vdd } else { 0.0 };
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    // clock: high for the first half of each period starting at T0 + k PER
    let mut ck = vec![(0.0, 0.0)];
    for k in 0..=NPER {
        let t = T0 + PER * k as f64;
        ck.extend([(t, 0.0), (t + TR, vdd), (t + 0.5 * PER, vdd), (t + 0.5 * PER + TR, 0.0)]);
    }
    src.push(format!("VK clk 0 {}", pwl(&ck)));
    // after the clocking: one more period with data that puts the output where the reset (or the set) is not needed to
    // put it, then a reset pulse, then a set pulse with the data the other way (the data are changed 0.25 PER before a clock edge)
    let t_m = T0 + PER * NPER as f64;
    let has_rst = sp.units.iter().any(|u| u.rst.is_some());
    let dv1 = has_rst;
    let (t_r, t_s) = (t_m + 1.2 * PER, t_m + 2.2 * PER);
    // data
    for (u, un) in sp.units.iter().enumerate() {
        match sp.kind {
            SeqKind::D => {
                // the data of edge k appears 0.75 PER after edge k - 1
                let mut w = vec![(0.0, v(bit(u, 0, 0)))];
                // a glitch against the data inside the high phase (0.1 to 0.4 PER): a latch that is open then follows it
                for k in 0..NPER {
                    if k > 0 {
                        step(&mut w, T0 + PER * (k as f64 - 0.25), v(bit(u, k, 0)));
                    }
                    step(&mut w, T0 + PER * (k as f64 + 0.1), v(!bit(u, k, 0)));
                    step(&mut w, T0 + PER * (k as f64 + 0.4), v(bit(u, k, 0)));
                }
                step(&mut w, t_m - 0.25 * PER, v(dv1));
                step(&mut w, t_m + 1.9 * PER, v(false));
                src.push(format!("VD{u} in{} 0 {}", un.data[0], pwl(&w)));
            }
            SeqKind::Jk => {
                let mut wj = vec![(0.0, v(jk_bits(u, 0).0 != sp.jinv))];
                let mut wk = vec![(0.0, v(jk_bits(u, 0).1 != sp.kinv))];
                for k in 1..NPER {
                    step(&mut wj, T0 + PER * (k as f64 - 0.25), v(jk_bits(u, k).0 != sp.jinv));
                    step(&mut wk, T0 + PER * (k as f64 - 0.25), v(jk_bits(u, k).1 != sp.kinv));
                }
                step(&mut wj, t_m - 0.25 * PER, v(dv1 != sp.jinv));
                step(&mut wk, t_m - 0.25 * PER, v(!dv1 != sp.kinv));
                step(&mut wj, t_m + 1.9 * PER, v(sp.jinv));
                step(&mut wk, t_m + 1.9 * PER, v(!sp.kinv));
                src.push(format!("VJ{u} in{} 0 {}", un.data[0], pwl(&wj)));
                src.push(format!("VKK{u} in{} 0 {}", un.data[sp.nj], pwl(&wk)));
                // the other J / K inputs are held asserted (their AND is then the pattern on the first ones)
                for t in 1..sp.nj {
                    src.push(format!("VJX{u}_{t} in{} 0 DC {}", un.data[t], v(sp.jmask >> t & 1 == 0)));
                    src.push(format!("VKX{u}_{t} in{} 0 DC {}", un.data[sp.nj + t], v(sp.kmask >> t & 1 == 0)));
                }
            }
            SeqKind::Latch => {
                // a_k at 0.1 PER into the high phase, c_k at 0.6 PER (the low phase)
                let mut w = vec![(0.0, v(!bit(u, 0, 1)))];
                for k in 0..NPER {
                    step(&mut w, T0 + PER * (k as f64 + 0.1), v(bit(u, k, 0)));
                    step(&mut w, T0 + PER * (k as f64 + 0.6), v(!bit(u, k, 0) != (k % 3 == 0)));
                }
                step(&mut w, t_m + 0.1 * PER, v(dv1));
                step(&mut w, t_m + 1.9 * PER, v(false));
                src.push(format!("VD{u} in{} 0 {}", un.data[0], pwl(&w)));
            }
        }
        src.push(format!("RQ{u} q{u} 0 1Meg"));
        src.push(format!("CQ{u} q{u} 0 1p"));
        if un.qn.is_some() {
            src.push(format!("RN{u} qn{u} 0 1Meg"));
            src.push(format!("CN{u} qn{u} 0 1p"));
        }
    }
    // controls: idle, except for the asynchronous test after the clocking
    for (i, c) in sp.ctl.iter().enumerate() {
        let (idle, act) = (v(held[i]), v(!held[i]));
        let mut w = vec![(0.0, idle)];
        match c.kind {
            CtlKind::Rst => {
                step(&mut w, t_r, act);
                step(&mut w, t_r + 0.4 * PER, idle);
            }
            CtlKind::Set => {
                step(&mut w, t_s, act);
                step(&mut w, t_s + 0.4 * PER, idle);
            }
            _ => {}
        }
        src.push(format!("VC{i} c{i} 0 {}", pwl(&w)));
    }
    let stop = t_s + 1.0 * PER;
    rig.run("sequential bench", &src, &format!(".tran 1n {stop:e}"))
}

/// Evaluate the clocked bench for the edge `neg` and the asynchronous test; Some(tpd) when the behaviour matches.
fn judge(p: &Plot, sp: &SeqPins, vdd: f64, neg: bool, held: &[bool], want_async: bool) -> Option<(Option<f64>, bool)> {
    let mut delays = vec![];
    for (u, un) in sp.units.iter().enumerate() {
        let q = p.get(&format!("v(q{u})"))?;
        let qn = un.qn.and_then(|_| p.get(&format!("v(qn{u})")));
        if un.qn.is_some() && qn.is_none() {
            return None;
        }
        let rd = |t: f64| -> Option<(bool, Option<bool>)> {
            let a = level(at(&p.x, q, t)?, vdd)?;
            let b = match qn {
                Some(w) => Some(level(at(&p.x, w, t)?, vdd)?),
                None => None,
            };
            if b == Some(a) {
                return None;
            }
            Some((a, b))
        };
        match sp.kind {
            SeqKind::Latch => {
                for k in 0..NPER {
                    let t = T0 + PER * k as f64;
                    let a = bit(u, k, 0);
                    let c = !bit(u, k, 0) != (k % 3 == 0);
                    // sample inside the high phase (0.4) and at the end of the low phase (0.95)
                    let (hi_q, _) = rd(t + 0.4 * PER)?;
                    let (lo_q, _) = rd(t + 0.95 * PER)?;
                    if !neg {
                        // open while high: follows a_k at 0.4, holds a_k at 0.95
                        if hi_q != a || lo_q != a {
                            return None;
                        }
                    } else {
                        // open while low: holds the previous c at 0.4, follows c_k at 0.95
                        if lo_q != c {
                            return None;
                        }
                        if k > 0 {
                            let pc = !bit(u, k - 1, 0) != ((k - 1) % 3 == 0);
                            if hi_q != pc {
                                return None;
                            }
                        }
                    }
                }
            }
            _ => {
                let mut state: Option<bool> = None;
                for k in 0..NPER {
                    let t = T0 + PER * k as f64;
                    let next = match sp.kind {
                        SeqKind::D => Some(bit(u, k, 0)),
                        _ => {
                            let (j, kq) = jk_bits(u, k);
                            match (j, kq) {
                                (false, false) => state,
                                (true, false) => Some(true),
                                (false, true) => Some(false),
                                (true, true) => state.map(|s| !s),
                            }
                        }
                    };
                    let (a0, _) = rd(t + 0.25 * PER)?;
                    let (a1, _) = rd(t + 0.45 * PER)?;
                    let (a2, _) = rd(t + 0.95 * PER)?;
                    if let Some(n) = next {
                        if !neg && (a0 != n || a1 != n || a2 != n) {
                            return None;
                        }
                        if neg && a2 != n {
                            return None;
                        }
                    } else if a1 != a2 && !neg {
                        return None;
                    }
                    if neg {
                        if let Some(s) = state {
                            if a1 != s || a0 != s {
                                return None;
                            }
                        }
                    }
                    if let Some(n) = next {
                        if state.is_some_and(|s| s != n) {
                            let t_edge = t + if neg { 0.5 * PER } else { 0.0 };
                            if let Some(tc) = cross_after(&p.x, q, t_edge, vdd) {
                                delays.push(tc - (t_edge + 0.5 * TR));
                            }
                        }
                    }
                    state = next.or(Some(a2));
                }
            }
        }
    }
    let tpd = median(&mut delays).filter(|&d| d > 0.0 && d <= 400e-9);
    // asynchronous pins: the reset pulse forces every Q low, the set pulse high; a flip-flop keeps the level after the release
    let t_m = T0 + PER * NPER as f64;
    let (t_r, t_s) = (t_m + 1.2 * PER, t_m + 2.2 * PER);
    let mut aok = true;
    if want_async {
        for (u, un) in sp.units.iter().enumerate() {
            let q = p.get(&format!("v(q{u})"))?;
            let qn = un.qn.and_then(|_| p.get(&format!("v(qn{u})")));
            let chk = |t: f64, want: bool| -> bool {
                let Some(a) = at(&p.x, q, t).and_then(|v| level(v, vdd)) else { return false };
                let b = qn.and_then(|w| at(&p.x, w, t)).and_then(|v| level(v, vdd));
                a == want && qn.is_none_or(|_| b == Some(!want))
            };
            let keep = sp.kind != SeqKind::Latch;
            if un.rst.is_some() {
                aok &= chk(t_r - 0.1 * PER, true) && chk(t_r + 0.3 * PER, false) && (!keep || chk(t_r + 0.9 * PER, false));
            }
            if un.set.is_some() {
                aok &= chk(t_s + 0.3 * PER, true) && (!keep || chk(t_s + 0.9 * PER, true));
            }
        }
    }
    let _ = held;
    Some((tpd, aok))
}

/// Measure a flip-flop / latch package; the controls are tried at their guessed idle levels first, then at the other
/// combinations. Ok(Err(why)) when no setting gives the behaviour.
pub fn measure_seq(rig: &mut PinRig, names: &[String], sp: &SeqPins, vdd: f64) -> Result<Result<SeqCheck, FitError>, NgFail> {
    let guess: Vec<bool> = sp.ctl.iter().map(|c| c.idle).collect();
    let want_async = sp.units.iter().any(|u| u.set.is_some() || u.rst.is_some());
    let mut main_only: Option<SeqCheck> = None;
    for held in level_combos(&guess, 12) {
        let p = run_once(rig, names, sp, vdd, &held)?;
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
            // Q of unit 0 at 0.25 / 0.45 / 0.95 PER of the first periods, and the data of the unit
            for k in 0..6 {
                let t = T0 + PER * k as f64;
                let q = |dt: f64| p.get("v(q0)").and_then(|w| at(&p.x, w, t + dt * PER)).map_or("-".to_string(), |v| format!("{v:.1}"));
                eprintln!("seq bench controls {held:?}: period {k}: Q {} {} {}  (D bit {}, JK {:?})", q(0.25), q(0.45), q(0.95), bit(0, k, 0) as u8, jk_bits(0, k));
            }
        }
        for neg in [false, true] {
            if let Some((tpd, aok)) = judge(&p, sp, vdd, neg, &held, want_async) {
                let c = SeqCheck { neg, tpd, held: held.clone(), async_ok: aok };
                if aok {
                    return Ok(Ok(c));
                }
                if main_only.is_none() {
                    main_only = Some(c);
                }
                break;
            }
        }
    }
    if let Some(c) = main_only {
        return Ok(Ok(c));
    }
    let what = match sp.kind {
        SeqKind::Jk => "a JK flip-flop that toggles, sets, resets and holds on one clock edge",
        SeqKind::D => "a D flip-flop that captures D on one clock edge and holds it",
        SeqKind::Latch => "a D latch that follows D while the enable is open and holds it while closed",
    };
    Ok(Err(format!("no setting of its control pins makes it {what} (16 clocks, pseudo-random data)").into()))
}

// ------------------------------------------------------------------------------------------------------ record

/// The engine variant name of a package's unit.
fn variant_of(sp: &SeqPins, c: &SeqCheck, powered: bool, oe_pin: bool) -> String {
    let base = match sp.kind {
        SeqKind::Jk => match sp.nj {
            1 => "ff_jk",
            2 => "ff_jk2",
            _ => "ff_jk3",
        },
        SeqKind::D => "ff_d",
        SeqKind::Latch => "latch_d",
    };
    let use_async = c.async_ok;
    let mut s = base.to_string();
    if use_async && sp.units.iter().all(|u| u.set.is_some()) {
        s.push_str("_s");
    }
    if use_async && sp.units.iter().all(|u| u.rst.is_some()) {
        s.push_str("_r");
    }
    if oe_pin {
        s.push_str("_oe");
    }
    if sp.units.iter().any(|u| u.qn.is_none()) {
        s.push_str("_nq");
    }
    if powered {
        s.push_str("_p");
    }
    s
}

pub fn seq_record(job: &EquivJob, sp: &SeqPins, c: &SeqCheck, names: &[String], vdd: f64, family: &str, vcc: Option<usize>, gnd: Option<usize>) -> EquivOut {
    let powered = vcc.is_some() && gnd.is_some();
    // the output-enable pin only when it enables when low (the engine's `oe` is active low)
    let oe_ctl: Option<(usize, bool)> = sp.ctl.iter().enumerate().find(|(_, x)| x.kind == CtlKind::Oe).map(|(i, x)| (x.pin, c.held[i]));
    let oe_pin = oe_ctl.and_then(|(p, enabled_high)| (!enabled_high).then_some(p));
    let variant = variant_of(sp, c, powered, oe_pin.is_some());
    let use_set = c.async_ok && sp.units.iter().all(|u| u.set.is_some());
    let use_rst = c.async_ok && sp.units.iter().all(|u| u.rst.is_some());
    // set / reset polarity from the levels that made the bench work
    let low_of = |ci: Option<usize>| ci.map(|i| c.held[i]);
    let slow = sp.units.iter().filter_map(|u| u.set).chain(sp.units.iter().filter_map(|u| u.rst)).filter_map(|i| low_of(Some(i))).next().unwrap_or(false);
    let mixed = {
        let lv: Vec<bool> = sp.units.iter().flat_map(|u| [u.set, u.rst]).flatten().map(|i| c.held[i]).collect();
        lv.iter().any(|&x| x != lv[0])
    };
    let mut p = Map::new();
    p.insert("family".into(), json!(family));
    if !powered {
        p.insert("vcc".into(), json!(vdd));
    }
    if let Some(d) = c.tpd {
        p.insert("tpd".into(), json!(sig(d)));
    }
    if c.neg {
        p.insert("neg".into(), json!(1));
    }
    if slow && (use_set || use_rst) {
        p.insert("slow".into(), json!(1));
    }
    if sp.nj > 1 {
        if sp.jmask != 0 {
            p.insert("jmask".into(), json!(sp.jmask));
        }
        if sp.kmask != 0 {
            p.insert("kmask".into(), json!(sp.kmask));
        }
    } else {
        if sp.jinv {
            p.insert("jinv".into(), json!(1));
        }
        if sp.kinv {
            p.insert("kinv".into(), json!(1));
        }
    }
    let mut units = vec![];
    for un in &sp.units {
        let mut pins: Vec<usize> = un.data.clone();
        pins.push(sp.clk);
        if use_set {
            pins.extend(un.set.map(|k| sp.ctl[k].pin));
        }
        if use_rst {
            pins.extend(un.rst.map(|k| sp.ctl[k].pin));
        }
        if let Some(o) = oe_pin {
            pins.push(o);
        }
        pins.push(un.q);
        if sp.units.iter().all(|u| u.qn.is_some()) {
            pins.extend(un.qn);
        }
        if powered {
            pins.extend([vcc, gnd].into_iter().flatten());
        }
        units.push(json!({ "type": "gate", "variant": variant, "p": p.clone(), "pins": pins }));
    }
    let nu = units.len();
    let equiv = if nu == 1 {
        units.remove(0)
    } else {
        json!({ "type": "multi", "p": {}, "units": units })
    };
    let kind_txt = match sp.kind {
        SeqKind::Jk if sp.nj > 1 => format!("JK flip-flop with {} ANDed J and K inputs{}", sp.nj, if sp.jmask != 0 || sp.kmask != 0 { " (some of them inverted)" } else { "" }),
        SeqKind::Jk => format!("JK flip-flop{}", if sp.jinv || sp.kinv { " (inverted J / K inputs)" } else { "" }),
        SeqKind::D => "D flip-flop".to_string(),
        SeqKind::Latch => "D latch".to_string(),
    };
    // the same without the brackets: the user text (`how`) carries the kind and the edge only; the detail keeps the rest
    let kind_plain = match sp.kind {
        SeqKind::Jk if sp.nj > 1 => format!("JK flip-flop with {} ANDed J and K inputs{}", sp.nj, if sp.jmask != 0 || sp.kmask != 0 { " with some inputs inverted" } else { "" }),
        SeqKind::Jk => format!("JK flip-flop{}", if sp.jinv || sp.kinv { " with inverted J / K inputs" } else { "" }),
        SeqKind::D => "D flip-flop".to_string(),
        SeqKind::Latch => "D latch".to_string(),
    };
    let edge = match (sp.kind, c.neg) {
        (SeqKind::Latch, false) => "transparent while the enable is high".to_string(),
        (SeqKind::Latch, true) => "transparent while the enable is low".to_string(),
        (_, false) => "clocked on the rising edge".to_string(),
        (_, true) => "clocked on the falling edge".to_string(),
    };
    let held: Vec<String> = sp.ctl.iter().zip(&c.held).map(|(x, &l)| format!("{} {}", names[x.pin], if l { "high" } else { "low" })).collect();
    let ignored: Vec<String> = sp
        .ctl
        .iter()
        .filter(|x| match x.kind {
            CtlKind::Hold => true,
            CtlKind::Oe => oe_pin != Some(x.pin),
            CtlKind::Set => !use_set,
            CtlKind::Rst => !use_rst,
        })
        .map(|x| names[x.pin].clone())
        .collect();
    let detail = format!(
        "{}{}: the vendor model is a {kind_txt}, {edge} (16 clocks with pseudo-random data{} in ngspice at {} V{}). Live block `gate` {variant}{}, family {family}, delay {}.{}{}{}",
        if nu > 1 { format!("{nu}-unit package of one {kind_txt} each") } else { kind_txt.clone() },
        if mixed { " (set and reset of opposite polarity)" } else { "" },
        if use_set || use_rst { ", the set / reset pins were pulsed and force the outputs" } else { "" },
        vdd,
        if held.is_empty() { String::new() } else { format!(" with {} held", held.join(", ")) },
        if nu > 1 { format!(" per unit (`multi` record, {nu} units)") } else { String::new() },
        match c.tpd {
            Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
            None => "the family's default".to_string(),
        },
        if oe_pin.is_some() { " The output-enable pin releases the outputs in the live block (the vendor model's released state was not measured)." } else { "" },
        if ignored.is_empty() { String::new() } else { format!(" The live block has no {}: they do nothing there.", ignored.join(" / ")) },
        if !c.async_ok && sp.units.iter().any(|u| u.set.is_some() || u.rst.is_some()) { " The set / reset pins did not force the outputs in the bench, so they are left out." } else { "" },
    );
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(if nu > 1 { format!("{nu}-unit package of one {kind_plain} each") } else { kind_plain.clone() });
    ht.figure(format!("{}{}", edge, if mixed { ", set and reset of opposite polarity" } else { "" }));
    match c.tpd {
        Some(d) => {
            ht.figure(format!("delay {} measured", ns_of(d)));
        },
        None => {
            ht.assumed("delay the family value");
        }
    }
    if oe_pin.is_some() {
        ht.not_modelled("the released state of the outputs");
    }
    if !ignored.is_empty() {
        ht.not_modelled("the unused control pins");
    }
    if !c.async_ok && sp.units.iter().any(|u| u.set.is_some() || u.rst.is_some()) {
        ht.not_modelled("the set and reset pins");
    }
    EquivOut { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), status: "fit".into(), family: "seq".into(), equiv: Some(equiv), err: 0.0, max: 0.0, band: (0.0, 0.0), how: ht.how(), detail, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn jk_flip_flops_and_their_controls() {
        let n = names("CLK PREBAR CLRBAR J K Q QBAR");
        let v = seq_pins(&n);
        // the plain reading first, then the J/K polarity trials a model may need without its pin names saying so
        assert_eq!(v.iter().skip(1).map(|s| (s.jinv, s.kinv)).collect::<Vec<_>>(), vec![(false, true), (true, false), (true, true)]);
        let s = &v[0];
        assert_eq!((s.kind, s.clk, s.units.len()), (SeqKind::Jk, 0, 1));
        assert_eq!(s.units[0].data, vec![3, 4]);
        assert_eq!((s.units[0].q, s.units[0].qn), (5, Some(6)));
        // PREBAR / CLRBAR idle high
        assert_eq!(s.ctl.iter().map(|c| (c.pin, c.kind, c.idle)).collect::<Vec<_>>(), vec![(1, CtlKind::Set, true), (2, CtlKind::Rst, true)]);
        // CD4027: active-high SET / RESET
        let s = &seq_pins(&names("SET RESET CLK J K Q QBAR"))[0];
        assert_eq!(s.ctl.iter().map(|c| (c.kind, c.idle)).collect::<Vec<_>>(), vec![(CtlKind::Set, false), (CtlKind::Rst, false)]);
        // inverted K (74F195 style KBAR) and several J inputs
        let s = &seq_pins(&names("CP SDBAR J KBAR Q QBAR"))[0];
        assert!(s.kinv && !s.jinv);
        // several J / K inputs on one unit (7472): ANDed inputs of the one unit, in the order of their numbers
        let s = &seq_pins(&names("PREBAR CLRBAR CLK J1 J2 J3 K1 K2 K3 Q QBAR"))[0];
        assert_eq!((s.nj, s.jmask, s.kmask, s.units.len()), (3, 0, 0, 1));
        assert_eq!(s.units[0].data, vec![3, 4, 5, 6, 7, 8]);
        // 7470: J1 J2 JBAR, K1 K2 KBAR: the third input of each is inverted
        let s = &seq_pins(&names("CLK PRE CLR J1 J2 JBAR K1 K2 KBAR Q QBAR"))[0];
        assert_eq!((s.nj, s.jmask, s.kmask), (3, 0b100, 0b100));
        // a dual package with numbered J / K is still two units
        assert_eq!(seq_pins(&names("CLK 1J 1K 1Q 2J 2K 2Q"))[0].units.len(), 2);
    }

    #[test]
    fn numbered_bar_outputs_and_leading_underscore_controls() {
        // 54ALS175 / 54S175: quad D flip-flop, shared clock and clear, Q1B means Q1 bar
        let s = &seq_pins(&names("clrb clk d1 d2 d3 d4 q1 q2 q3 q4 q1b q2b q3b q4b"))[0];
        assert_eq!((s.kind, s.units.len(), s.clk), (SeqKind::D, 4, 1));
        assert_eq!((s.units[0].data.clone(), s.units[0].q, s.units[0].qn), (vec![2], 6, Some(10)));
        assert_eq!(s.ctl.iter().map(|c| (c.kind, c.idle)).collect::<Vec<_>>(), vec![(CtlKind::Rst, true)]);
        // CD40175B: `_CLR` and `_Q1` / `_Q2` ... carry the active-low / bar meaning in a leading underscore
        let s = &seq_pins(&names("CLK D1 D2 D3 D4 _CLR Q1 _Q1 Q2 _Q2 Q3 _Q3 Q4 _Q4"))[0];
        assert_eq!((s.kind, s.units.len()), (SeqKind::D, 4));
        assert!(s.ctl.iter().any(|c| c.kind == CtlKind::Rst && c.idle), "{:?}", s.ctl);
        assert_eq!(s.units[0].qn, Some(7));
    }

    #[test]
    fn dual_jk_with_numbered_pins_is_two_units() {
        let s = &seq_pins(&names("CLK CLRBAR 1PREBAR 1J 1K 1Q 1QBAR 2PREBAR 2J 2K 2Q 2QBAR"))[0];
        assert_eq!(s.units.len(), 2);
        assert_eq!(s.units[0].data, vec![3, 4]);
        assert_eq!(s.units[1].data, vec![8, 9]);
        // the shared clear serves both units, each preset its own unit
        assert_eq!(s.units[0].rst, s.units[1].rst);
        assert_ne!(s.units[0].set, s.units[1].set);
    }

    #[test]
    fn registers_and_latches() {
        // 74175: four units, Q and QBAR, shared clear
        let s = &seq_pins(&names("CLRBAR CLK D1 D2 D3 D4 Q1 Q2 Q3 Q4 Q1BAR Q2BAR Q3BAR Q4BAR"))[0];
        assert_eq!((s.kind, s.units.len()), (SeqKind::D, 4));
        assert_eq!(s.units[2].data, vec![4]);
        assert_eq!((s.units[2].q, s.units[2].qn), (8, Some(12)));
        // 74273 style, 0-based names
        let s = &seq_pins(&names("MRBAR CP D0 D1 D2 D3 D4 D5 D6 D7 Q0 Q1 Q2 Q3 Q4 Q5 Q6 Q7"))[0];
        assert_eq!(s.units.len(), 8);
        assert!(s.units.iter().all(|u| u.qn.is_none()));
        // 74LS374 with an output control, 74LS377 with a clock enable
        let s = &seq_pins(&names("OCBAR CLK D1 D2 Q1 Q2"))[0];
        assert_eq!(s.ctl.iter().map(|c| (c.kind, c.idle)).collect::<Vec<_>>(), vec![(CtlKind::Oe, false)]);
        let s = &seq_pins(&names("GBAR CLK 1D 2D 1Q 2Q"))[0];
        assert_eq!(s.ctl.iter().map(|c| (c.kind, c.idle)).collect::<Vec<_>>(), vec![(CtlKind::Hold, false)]);
        // 7475 half: C is the latch enable, and also a possible clock
        let v = seq_pins(&names("C 1D 2D 1Q 1QBAR 2Q 2QBAR"));
        assert_eq!(v.iter().map(|s| s.kind).collect::<Vec<_>>(), vec![SeqKind::D, SeqKind::Latch]);
        let v = seq_pins(&names("D LAT R S Q QBAR"));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].kind, SeqKind::Latch);
        assert_eq!(v[0].ctl.len(), 2);
        // not a register: a counter, a multiplexer
        assert!(seq_pins(&names("A B C D E F G H Y")).is_empty());
        assert!(seq_pins(&names("CLK QA QB QC QD")).is_empty());
    }

    #[test]
    fn the_judge_tells_edges_and_latches_apart() {
        // hand-made waveforms of an ideal falling-edge JK, checked against both edge hypotheses
        let sp = SeqPins { kind: SeqKind::Jk, clk: 0, units: vec![SeqUnit { data: vec![1, 2], q: 3, qn: Some(4), set: None, rst: None }], ctl: vec![], jinv: false, kinv: false, nj: 1, jmask: 0, kmask: 0 };
        let vdd = 5.0;
        let stop = T0 + PER * NPER as f64 + 2.5 * PER;
        let n = (stop / 1e-9) as usize;
        let x: Vec<f64> = (0..n).map(|i| i as f64 * 1e-9).collect();
        for neg in [false, true] {
            let mut state = false;
            let mut changes: Vec<(f64, bool)> = vec![];
            for k in 0..NPER {
                let (j, kq) = jk_bits(0, k);
                state = match (j, kq) {
                    (false, false) => state,
                    (true, false) => true,
                    (false, true) => false,
                    (true, true) => !state,
                };
                changes.push((T0 + PER * k as f64 + if neg { 0.5 * PER } else { 0.0 } + 20e-9, state));
            }
            let q: Vec<f64> = x
                .iter()
                .map(|&t| {
                    let mut s = false;
                    for c in &changes {
                        if t >= c.0 {
                            s = c.1;
                        }
                    }
                    if s { vdd } else { 0.0 }
                })
                .collect();
            let qn: Vec<f64> = q.iter().map(|v| vdd - v).collect();
            let mut p = Plot { x: x.clone(), v: Default::default(), c: Default::default(), warnings: vec![] };
            p.v.insert("v(q0)".into(), q);
            p.v.insert("v(qn0)".into(), qn);
            let r = judge(&p, &sp, vdd, neg, &[], false);
            assert!(r.is_some(), "the right hypothesis (neg = {neg}) is accepted");
            assert!(judge(&p, &sp, vdd, !neg, &[], false).is_none(), "the wrong hypothesis (neg = {}) is refused", !neg);
            let tpd = r.unwrap().0.unwrap();
            assert!((tpd - 20e-9).abs() < 3e-9, "{tpd}");
        }
    }

    #[test]
    fn records_name_the_variant_and_the_pins() {
        let n = names("CLK PREBAR CLRBAR J K Q QBAR");
        let sp = seq_pins(&n).remove(0);
        let c = SeqCheck { neg: true, tpd: Some(2e-8), held: vec![true, true], async_ok: true };
        let job = EquivJob { id: "x".into(), mpn: "74LS76A".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let o = seq_record(&job, &sp, &c, &n, 5.0, "ls", None, None);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], "gate");
        assert_eq!(e["variant"], "ff_jk_s_r");
        assert_eq!(e["pins"], json!([3, 4, 0, 1, 2, 5, 6]));
        assert_eq!(e["p"]["neg"], 1);
        assert_eq!(e["p"]["slow"], 1);
        assert_eq!(e["p"]["vcc"], 5.0);
        assert!(o.how.contains("falling edge"), "{}", o.how);
        // a four-unit register is a multi record, one unit per bit
        let n = names("CLRBAR CLK D1 D2 Q1 Q2");
        let sp = seq_pins(&n).remove(0);
        let c = SeqCheck { neg: false, tpd: None, held: vec![true], async_ok: true };
        let e = seq_record(&job, &sp, &c, &n, 5.0, "ls", None, None).equiv.unwrap();
        assert_eq!(e["type"], "multi");
        assert_eq!(e["units"][1]["variant"], "ff_d_r_nq");
        assert_eq!(e["units"][1]["pins"], json!([3, 1, 0, 5]));
        // a package with supply pins uses the _p variant
        let n = names("D EN Q QN VCC GND");
        let sp = seq_pins(&n).remove(0);
        let c = SeqCheck { neg: false, tpd: None, held: vec![], async_ok: true };
        let e = seq_record(&job, &sp, &c, &n, 5.0, "ls", Some(4), Some(5)).equiv.unwrap();
        assert_eq!(e["variant"], "latch_d_p");
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4, 5]));
        assert!(e["p"].get("vcc").is_none());
    }

    // vendor-style models: a master-slave JK flip-flop that changes on the falling edge with real asynchronous preset / clear, a
    // transparent D latch, a two-bit register whose clear works only through the data (not asynchronous), a rising-edge D
    // flip-flop and a counter-like part (not a register)
    const LIB: &str = "* sequential test models
.MODEL SWM SW(VT=2.5 VH=0.1 RON=100 ROFF=1e12)
.MODEL SWS SW(VT=2.5 VH=0.1 RON=1 ROFF=1e12)
.SUBCKT MYDFF D CLK Q QN
BCN CLKN 0 V = V(CLK) < 2.5 ? 5 : 0
S1 D M CLKN 0 SWM
CM M 0 1p
S2 M S CLK 0 SWM
CS S 0 1p
BQ Q 0 V = V(S) > 2.5 ? 5 : 0
BQN QN 0 V = V(S) > 2.5 ? 0 : 5
.ENDS MYDFF
.SUBCKT MYJKA CLK PREBAR CLRBAR J K Q QBAR
VP P5 0 DC 5
BCB CLKB 0 V = V(CLK) < 2.5 ? 5 : 0
BCL CLRL 0 V = V(CLRBAR) < 2.5 ? 5 : 0
BST SETL 0 V = V(PREBAR) < 2.5 ? 5 : 0
BDD DD 0 V = ((V(J) > 2.5 && V(Q) < 2.5) || (V(K) < 2.5 && V(Q) > 2.5)) ? 5 : 0
S1 DD M CLK 0 SWM
CM M 0 1p
S2 M SL CLKB 0 SWM
CS SL 0 1p
S3 SL 0 CLRL 0 SWS
S4 P5 SL SETL 0 SWS
BQ Q 0 V = V(SL) > 2.5 ? 5 : 0
BQN QBAR 0 V = V(SL) > 2.5 ? 0 : 5
.ENDS MYJKA
.SUBCKT MYLATCH D EN Q QN
S1 D M EN 0 SWM
CM M 0 1p
BQ Q 0 V = V(M) > 2.5 ? 5 : 0
BQN QN 0 V = V(M) > 2.5 ? 0 : 5
.ENDS MYLATCH
.SUBCKT MYLATC C D Q QN
S1 D M C 0 SWM
CM M 0 1p
BQ Q 0 V = V(M) > 2.5 ? 5 : 0
BQN QN 0 V = V(M) > 2.5 ? 0 : 5
.ENDS MYLATC
.SUBCKT MYREG2 CLRBAR CLK D1 D2 Q1 Q2
X1 DA CLK Q1 QX1 MYDFF
X2 DB CLK Q2 QX2 MYDFF
BDA DA 0 V = V(CLRBAR) > 2.5 ? V(D1) : 0
BDB DB 0 V = V(CLRBAR) > 2.5 ? V(D2) : 0
.ENDS MYREG2
.SUBCKT MYJK3 CLK J1 J2 JBAR K1 K2 KBAR Q QBAR
BJ JJ 0 V = (V(J1) > 2.5 && V(J2) > 2.5 && V(JBAR) < 2.5) ? 5 : 0
BK KK 0 V = (V(K1) > 2.5 && V(K2) > 2.5 && V(KBAR) < 2.5) ? 5 : 0
BDD DD 0 V = ((V(JJ) > 2.5 && V(Q) < 2.5) || (V(KK) < 2.5 && V(Q) > 2.5)) ? 5 : 0
X1 DD CLK Q QBAR MYDFF
.ENDS MYJK3
.SUBCKT MYMUX A B S Y
BY Y 0 V = V(S) > 2.5 ? V(B) : V(A)
.ENDS MYMUX
";

    #[test]
    fn worker_maps_jk_latch_and_register_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-jk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("j.lib");
        std::fs::write(&file, LIB).unwrap();
        let line_of = |name: &str| LIB.lines().position(|l| l.to_ascii_uppercase().starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() };
        // JK, falling edge, asynchronous preset and clear (active low)
        let o = w.run(&job("MYJKA"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["type"].as_str(), e["variant"].as_str(), &e["pins"]), (Some("gate"), Some("ff_jk_s_r"), &json!([3, 4, 0, 1, 2, 5, 6])), "{e}");
        assert_eq!((e["p"]["neg"].as_i64(), e["p"]["slow"].as_i64()), (Some(1), Some(1)), "{e}");
        assert!(o.how.contains("falling edge") && o.detail.contains("force the outputs") && how_problems(&o.how).is_empty(), "{} | {}", o.how, o.detail);
        // transparent latch
        let o = w.run(&job("MYLATCH"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"].get("neg").is_none()), (Some("latch_d"), &json!([0, 1, 2, 3]), true), "{e}");
        // the same latch with a pin called C (a clock-like name): it is still a latch, not a rising-edge flip-flop
        let o = w.run(&job("MYLATC"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"]), (Some("latch_d"), &json!([1, 0, 2, 3])), "{e}");
        // two-bit register: a multi record; its clear works through the data, so the clear pin is left out and the record says so
        let o = w.run(&job("MYREG2"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["type"], "multi", "{e}");
        assert_eq!((e["units"][0]["variant"].as_str(), &e["units"][0]["pins"], &e["units"][1]["pins"]), (Some("ff_d_nq"), &json!([2, 1, 4]), &json!([3, 1, 5])), "{e}");
        assert!(o.how.contains("2-unit") && o.detail.contains("CLRBAR") && how_problems(&o.how).is_empty(), "{} | {}", o.how, o.detail);
        // JK with ANDed inputs, the third of J and K inverted (7470 style): ff_jk3 with masks
        let o = w.run(&job("MYJK3"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["jmask"].as_i64(), e["p"]["kmask"].as_i64()), (Some("ff_jk3"), &json!([1, 2, 3, 4, 5, 6, 0, 7, 8]), Some(4), Some(4)), "{e} {}", o.how);
        assert!(o.how.contains("ANDed"), "{}", o.how);
        // a D flip-flop maps to a D block: the plain bench (`dff`) when it gets there first, else this one (with the other tests
        // sharing the machine the plain bench can lose its timing window); a multiplexer is not a register
        let o = w.run(&job("MYDFF"));
        assert!(o.family == "dff" || (o.family == "seq" && o.equiv.as_ref().unwrap()["variant"].as_str().is_some_and(|v| v.starts_with("ff_d"))), "{} {}", o.family, o.how);
        let o = w.run(&job("MYMUX"));
        // a multiplexer is not a register: the vendor network runs it when its elements translate (V3), else the N-port
        assert!(matches!(o.family.as_str(), "network" | "nport"), "{} {}", o.family, o.how);
    }
}
