//! Overstress warnings: a part that runs over a rating, and a diode straight across a voltage source. They are computed
//! from a finished solution (an operating point, or a recorded transient), never during one, so no result changes.
//!
//! A rating is a note on the part (`prated`, `vwork`, `iwork`, `ifmax`, `vrmax`, `vmax`, `imax`, `pmax`, the same fields
//! `ui/src/editor/rating.ts` writes). A part without a rating is never warned about, except for the one case that needs
//! none: a diode or LED across an ideal source with a forward current no diode of any size carries.
//!
//! Power is compared as its average over a window of 1 % of the run (a spike shorter than that is heat the part's mass
//! absorbs), voltage and current as their peaks.

use crate::analysis::current_names;
use crate::circuit::Circuit;
use crate::diag::{codes, eng, Diag};
use crate::types::{OpResult, Waves};
use serde_json::Value;

/// Forward current (A) through a diode, and through an LED, sitting straight across an ideal source that counts as the part
/// being destroyed or the source collapsing: far above anything such a part is rated for in steady state (a 5 V source
/// across an LED reads 1.5 A here, across a diode millions of amperes).
pub const ACROSS_SOURCE_A: f64 = 5.0;
pub const ACROSS_SOURCE_LED_A: f64 = 1.0;

/// Reverse voltage a polarised capacitor takes (V), as `rating.ts` REVERSE_MARGIN.
const REVERSE_MARGIN: f64 = 0.5;
const EPS: f64 = 1e-9;

/// A node voltage (V) or a part current (A) past these is no circuit anyone builds: it only comes out of a loop with no
/// resistance in it (a source across two diodes, a 1 nOhm short), where the solver returns whatever its last step gave.
pub const UNPHYSICAL_V: f64 = 1e6;
pub const UNPHYSICAL_I: f64 = 1e6;

/// The warning for the largest voltage and current found, or none (`worst_v` / `worst_i`: the size, the net or part, the time).
fn unphysical(c: &Circuit, worst_v: Option<(f64, usize, Option<f64>)>, worst_i: Option<(f64, usize, Option<f64>)>) -> Option<Diag> {
    let v = worst_v.filter(|w| w.0 > UNPHYSICAL_V);
    let i = worst_i.filter(|w| w.0 > UNPHYSICAL_I);
    if v.is_none() && i.is_none() {
        return None;
    }
    let mut what = vec![];
    let mut parts = vec![];
    if let Some((x, net, _)) = v {
        what.push(format!("the voltage on {} reaches {}", c.nets.get(net).map(|n| n.name.as_str()).unwrap_or("a net"), eng(x, "V")));
    }
    if let Some((x, pi, _)) = i {
        let id = c.parts.get(pi).map(|p| p.id.clone()).unwrap_or_default();
        what.push(format!("the current in {id} reaches {}", eng(x, "A")));
        parts.push(id);
    }
    let mut d = Diag::warning(
        codes::W_UNPHYSICAL,
        format!("The result is not physical: {}. A loop has no resistance, so nothing limits the current.", what.join(" and ")),
        "Add a series resistor to the loop, or remove the short.",
    )
    .with_parts(parts);
    d.time = v.and_then(|w| w.2).or(i.and_then(|w| w.2));
    Some(d)
}

pub fn rating(c: &Circuit, i: usize, key: &str) -> Option<f64> {
    let fp = c.file.parts.get(i).filter(|fp| fp.id == c.parts[i].id)?;
    // (never `p`: a level-2 MOSFET has a vmax of its own there, a Darlington array an imax)
    let v = fp.extra.get(key)?;
    let x = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => crate::params::parse_value(s)?,
        _ => return None,
    };
    (x.is_finite() && x > 0.0).then_some(x)
}

#[derive(Clone, Copy, PartialEq)]
enum Sense {
    Abs,
    Pos,
    Neg,
}

#[derive(Clone, Copy)]
struct Limit {
    key: &'static str,
    /// 0 volts across the first and last pin, 1 current into the first pin, 2 power
    fig: u8,
    sense: Sense,
}

fn limits(kind: &str, variant: Option<&str>) -> Vec<Limit> {
    let l = |key, fig, sense| Limit { key, fig, sense };
    match kind {
        "res" | "pot" => vec![l("prated", 2, Sense::Abs)],
        "ind" => vec![l("iwork", 1, Sense::Abs)],
        "diode" => match variant {
            Some("zener") => vec![l("prated", 2, Sense::Abs), l("ifmax", 1, Sense::Pos)],
            Some("tvs") | Some("varactor") => vec![],
            _ => vec![l("ifmax", 1, Sense::Pos), l("vrmax", 0, Sense::Neg)],
        },
        "led" => vec![l("ifmax", 1, Sense::Pos)],
        "cap" => vec![l("vwork", 0, Sense::Abs)],
        "npn" | "pnp" | "nmos" | "pmos" | "njf" | "pjf" | "igbt" => vec![l("vmax", 0, Sense::Abs), l("imax", 1, Sense::Abs), l("pmax", 2, Sense::Abs)],
        _ => vec![],
    }
}

/// The kinds with a junction temperature: a `tjmax` rating (degC) and a junction-to-ambient `rth` (degC/W) give the
/// Temperature row, Tj = Ta + P x Rth against Tj max.
fn thermal(kind: &str, variant: Option<&str>) -> bool {
    match kind {
        "diode" => !matches!(variant, Some("zener") | Some("tvs") | Some("varactor")),
        "npn" | "pnp" | "nmos" | "pmos" | "njf" | "pjf" | "igbt" | "reg" => true,
        _ => false,
    }
}

/// The Temperature row's words.
pub const TEMP_WHAT: &str = "temperature";

fn polarised(variant: Option<&str>) -> bool {
    matches!(variant, Some("polarized") | Some("tantalum") | Some("polymer") | Some("supercap"))
}

struct Sampler<'a> {
    c: &'a Circuit,
    n: usize,
    t: Vec<f64>,
    volt: Box<dyn Fn(usize, usize) -> f64 + 'a>,
    cur: Box<dyn Fn(usize, usize, usize) -> f64 + 'a>,
    /// Switching energy of a loss-model part up to a sample (J): heat that its pins do not carry (devices/loss.rs).
    esw: Box<dyn Fn(usize, usize) -> f64 + 'a>,
}

/// The [`Sampler::esw`] of a recorded run: the part's `e_sw` readout, 0 for every other part.
fn switching_energy<'a>(c: &'a Circuit, w: &'a Waves) -> Box<dyn Fn(usize, usize) -> f64 + 'a> {
    let of: Vec<Option<&Vec<f64>>> = c
        .parts
        .iter()
        .map(|p| crate::devices::loss::wants(p).then(|| crate::readouts::signal(&p.id, "e_sw")).and_then(|n| w.series.iter().find(|s| s.name == n)).map(|s| &s.values))
        .collect();
    Box::new(move |p, j| of[p].and_then(|v| v.get(j)).copied().filter(|e| e.is_finite()).unwrap_or(0.0))
}

/// (V across first and last pin, I into the first pin, power taken in) of part `pi` at sample `j`.
fn figures(s: &Sampler, pi: usize, j: usize) -> Option<(f64, f64, f64)> {
    let p = &s.c.parts[pi];
    let np = p.nets.len();
    if np < 2 {
        return None;
    }
    let v = (s.volt)(p.nets[0], j) - (s.volt)(p.nets[np - 1], j);
    let i = (s.cur)(pi, 0, j);
    let pw = if np == 2 { v * i } else { (0..np).map(|k| (s.cur)(pi, k, j) * (s.volt)(p.nets[k], j)).sum() };
    (v.is_finite() && i.is_finite() && pw.is_finite()).then_some((v, i, pw))
}

fn run(s: &Sampler) -> Vec<Diag> {
    let c = s.c;
    let mut out: Vec<Diag> = Vec::new();
    let span = if s.n > 1 { s.t[s.n - 1] - s.t[0] } else { 0.0 };
    let win = span * 0.01;
    for (pi, p) in c.parts.iter().enumerate() {
        let lim = limits(&p.kind, p.variant.as_deref());
        let across = matches!(p.kind.as_str(), "diode" | "led");
        let rev_cap = p.kind == "cap" && polarised(p.variant.as_deref());
        let have: Vec<(&Limit, f64)> = lim.iter().filter_map(|l| rating(c, pi, l.key).map(|r| (l, r))).collect();
        if have.is_empty() && !across {
            continue;
        }
        let mut fig: Vec<(f64, f64, f64)> = Vec::with_capacity(s.n);
        for j in 0..s.n {
            match figures(s, pi, j) {
                Some(f) => fig.push(f),
                None => break,
            }
        }
        if fig.len() != s.n || s.n == 0 {
            continue;
        }
        // peaks of V and I as [abs, positive, negative], and the time of each voltage peak
        let (mut pv, mut pi_, mut tv) = ([0.0f64; 3], [0.0f64; 3], [None; 3]);
        let mut cum = Vec::with_capacity(s.n);
        let mut acc = 0.0;
        for (j, &(v, i, pw)) in fig.iter().enumerate() {
            if j > 0 {
                acc += 0.5 * (fig[j - 1].2.abs() + pw.abs()) * (s.t[j] - s.t[j - 1]) + (s.esw)(pi, j) - (s.esw)(pi, j - 1);
            }
            cum.push(acc);
            for m in 0..3 {
                let (av, ai) = ([v.abs(), v, -v][m], [i.abs(), i, -i][m]);
                if av > pv[m] {
                    pv[m] = av;
                    tv[m] = Some(s.t[j]);
                }
                if ai > pi_[m] {
                    pi_[m] = ai;
                }
            }
        }
        let mut pp = 0.0f64;
        if span > 0.0 && win > 0.0 {
            let mut j0 = 0;
            for j in 0..s.n {
                while s.t[j] - s.t[j0] > win {
                    j0 += 1;
                }
                let dt = s.t[j] - s.t[j0];
                if dt >= 0.5 * win {
                    pp = pp.max((cum[j] - cum[j0]) / dt);
                }
            }
        } else {
            pp = fig.iter().fold(0.0f64, |m, f| m.max(f.2.abs()));
        }
        let pin_at: Vec<[i32; 2]> = p.pins.first().copied().into_iter().collect();
        let mk = |code: &str, msg: String, fix: String| Diag::warning(code, msg, fix).with_parts([p.id.clone()]).with_at(pin_at.clone());
        let mut done: Vec<&str> = vec![];
        for (l, r) in &have {
            let m = match l.sense {
                Sense::Abs => 0,
                Sense::Pos => 1,
                Sense::Neg => 2,
            };
            let (val, code, what, fix) = match l.fig {
                2 => (
                    pp,
                    codes::W_OVER_POWER,
                    format!("{} dissipates {}, over its {} power rating", p.id, eng(pp, "W"), eng(*r, "W")),
                    format!("Use a part rated for more than {} or lower the voltage or current of {}.", eng(pp, "W"), p.id),
                ),
                0 => (
                    pv[m],
                    codes::W_OVER_VOLTAGE,
                    format!(
                        "{} sees {}{}, over its {} {}",
                        p.id,
                        eng(pv[m], "V"),
                        if l.sense == Sense::Neg { " in reverse" } else { "" },
                        eng(*r, "V"),
                        if l.key == "vrmax" { "reverse voltage rating" } else { "voltage rating" }
                    ),
                    format!("Use a part rated above {} or lower the voltage across {}.", eng(pv[m], "V"), p.id),
                ),
                _ => (
                    pi_[m],
                    codes::W_OVER_CURRENT,
                    format!("{} carries {}, over its {} current rating", p.id, eng(pi_[m], "A"), eng(*r, "A")),
                    format!("Use a part rated above {} or add a series resistance to limit the current of {}.", eng(pi_[m], "A"), p.id),
                ),
            };
            if val > r * (1.0 + EPS) && !done.contains(&code) {
                done.push(code);
                let mut d = mk(code, format!("{what}."), fix);
                if l.fig == 0 {
                    d.time = tv[m];
                }
                out.push(d);
            }
        }
        // a polarised capacitor that has a voltage rating, driven backwards
        if rev_cap && rating(c, pi, "vwork").is_some() && pv[2] > REVERSE_MARGIN * (1.0 + EPS) && !done.contains(&codes::W_OVER_VOLTAGE) {
            let mut d = mk(
                codes::W_OVER_VOLTAGE,
                format!("{} is reverse-biased by {}, over the {} a polarised part takes.", p.id, eng(pv[2], "V"), eng(REVERSE_MARGIN, "V")),
                format!("Turn {} around or use a non-polarised capacitor.", p.id),
            );
            d.time = tv[2];
            out.push(d);
        }
        // a diode or LED straight across an ideal source
        if across && p.nets.len() == 2 && pi_[1] > if p.kind == "led" { ACROSS_SOURCE_LED_A } else { ACROSS_SOURCE_A } {
            let (a, b) = (p.nets[0], p.nets[1]);
            let src = c.parts.iter().find(|q| matches!(q.kind.as_str(), "vdc" | "battery") && q.nets.len() >= 2 && a != b && ((q.nets[0] == a && q.nets[1] == b) || (q.nets[0] == b && q.nets[1] == a)));
            if let Some(q) = src {
                out.push(
                    mk(
                        codes::W_DIODE_ACROSS_SOURCE,
                        if pi_[1] >= 1e6 {
                            format!("{} sits straight across {}. Nothing limits its forward current past {}.", p.id, q.id, eng(1e6, "A"))
                        } else {
                            format!("{} sits straight across {}: nothing limits its forward current, which reaches {}.", p.id, q.id, eng(pi_[1], "A"))
                        },
                        format!("Put a resistor in series with {}, or move it off {}.", p.id, q.id),
                    )
                    .with_parts([q.id.clone()]),
                );
            }
        }
    }
    out
}

/// Warnings for an operating point.
pub fn check_op(c: &Circuit, r: &OpResult) -> Vec<Diag> {
    let s = Sampler {
        c,
        n: 1,
        t: vec![0.0],
        volt: Box::new(|n, _| if n == 0 { 0.0 } else { r.node_v.get(n).copied().unwrap_or(f64::NAN) }),
        cur: Box::new(|p, k, _| r.pin_i.get(p).and_then(|v| v.get(k)).copied().unwrap_or(f64::NAN)),
        esw: Box::new(|_, _| 0.0),
    };
    let mut out = run(&s);
    let wv = r.node_v.iter().enumerate().filter(|(_, v)| v.is_finite()).map(|(n, v)| (v.abs(), n, None)).fold(None, |m: Option<(f64, usize, Option<f64>)>, x| if m.is_none_or(|y| x.0 > y.0) { Some(x) } else { m });
    let wi = r.pin_i.iter().enumerate().flat_map(|(p, v)| v.iter().filter(|x| x.is_finite()).map(move |x| (x.abs(), p, None))).fold(None, |m: Option<(f64, usize, Option<f64>)>, x| if m.is_none_or(|y| x.0 > y.0) { Some(x) } else { m });
    out.extend(unphysical(c, wv, wi));
    out
}

/// One rated quantity of a part at the operating point (for the report): the figure, the rating, both in `unit`.
#[derive(Clone, Debug, PartialEq)]
pub struct RatingLine {
    pub part: String,
    pub what: &'static str,
    pub value: f64,
    pub rating: f64,
    pub unit: &'static str,
}

fn what_of(key: &str) -> &'static str {
    match key {
        "prated" => "power",
        "pmax" => "power",
        "vwork" => "working voltage",
        "vmax" => "maximum voltage",
        "vrmax" => "reverse voltage",
        "iwork" => "rated current",
        "ifmax" => "forward current",
        "imax" => "maximum current",
        "tjmax" => TEMP_WHAT,
        _ => "rating",
    }
}

/// Every rating a part has, with its figure at the operating point: the same figures and signs the warnings use, so a
/// margin of zero or less here is exactly a warning there (power at the operating point is the steady value).
pub fn rating_lines_op(c: &Circuit, r: &OpResult) -> Vec<RatingLine> {
    let s = Sampler {
        c,
        n: 1,
        t: vec![0.0],
        volt: Box::new(|n, _| if n == 0 { 0.0 } else { r.node_v.get(n).copied().unwrap_or(f64::NAN) }),
        cur: Box::new(|p, k, _| r.pin_i.get(p).and_then(|v| v.get(k)).copied().unwrap_or(f64::NAN)),
        esw: Box::new(|_, _| 0.0),
    };
    let mut out = vec![];
    for (pi, p) in c.parts.iter().enumerate() {
        for l in limits(&p.kind, p.variant.as_deref()) {
            let Some(rt) = rating(c, pi, l.key) else { continue };
            let Some((v, i, pw)) = figures(&s, pi, 0) else { continue };
            let sign = |x: f64| match l.sense {
                Sense::Abs => x.abs(),
                Sense::Pos => x,
                Sense::Neg => -x,
            };
            let (value, unit) = match l.fig {
                0 => (sign(v), "V"),
                1 => (sign(i), "A"),
                _ => (pw.abs(), "W"),
            };
            out.push(RatingLine { part: p.id.clone(), what: what_of(l.key), value, rating: rt, unit });
        }
    }
    out
}

/// Every figure of `peaks` plus what the derating report needs beside it: the time of each peak, the largest power
/// itself (`p_peak`, the figure the derating verdict uses) and the time-weighted RMS of each figure (information only).
#[derive(Clone, Copy, Debug, Default)]
struct FullPeaks {
    /// Voltage peaks as [abs, positive, negative].
    v: [f64; 3],
    /// Current peaks as [abs, positive, negative].
    i: [f64; 3],
    /// Time of each voltage peak (the first sample that reaches it).
    tv: [Option<f64>; 3],
    /// Time of each current peak (the first sample that reaches it).
    ti: [Option<f64>; 3],
    /// The largest power, |P| (`run` compares the 1 %-window average of this, the derating verdict this peak).
    p_peak: f64,
    /// Time of the largest power.
    tp: Option<f64>,
    /// The largest power averaged over a window of 1 % of the run (the figure `run` and `peaks` judge).
    p_avg: f64,
    /// Time-weighted RMS of the voltage over the run.
    v_rms: f64,
    /// Time-weighted RMS of the current over the run.
    i_rms: f64,
    /// Time-weighted RMS of the power over the run.
    p_rms: f64,
    /// Time-weighted mean of |P| over the run: the heat a junction settles on.
    p_mean: f64,
}

/// Peak figures of one part over a recorded run: voltage peaks and current peaks as [abs, positive, negative], and the
/// largest power averaged over a window of 1 % of the run (the same figures `run` judges).
fn peaks(s: &Sampler, pi: usize) -> Option<([f64; 3], [f64; 3], f64)> {
    peaks_full(s, pi).map(|p| (p.v, p.i, p.p_avg))
}

/// [`peaks`] with the times and RMS figures of [`FullPeaks`]. The peaks and the 1 %-window average are the same numbers
/// `run` compares, so the report and the warnings never disagree on a figure.
fn peaks_full(s: &Sampler, pi: usize) -> Option<FullPeaks> {
    let mut fig: Vec<(f64, f64, f64)> = Vec::with_capacity(s.n);
    for j in 0..s.n {
        fig.push(figures(s, pi, j)?);
    }
    if s.n == 0 {
        return None;
    }
    let (v0, i0, p0) = fig[0];
    // the first sample is the peak until a larger one is found, so every time is Some even for a part at rest
    let mut out = FullPeaks {
        v: [v0.abs(), v0.max(0.0), (-v0).max(0.0)],
        i: [i0.abs(), i0.max(0.0), (-i0).max(0.0)],
        tv: [Some(s.t[0]); 3],
        ti: [Some(s.t[0]); 3],
        p_peak: p0.abs(),
        tp: Some(s.t[0]),
        ..FullPeaks::default()
    };
    let span = if s.n > 1 { s.t[s.n - 1] - s.t[0] } else { 0.0 };
    let mut acc = 0.0;
    let (mut sa_v, mut sa_i, mut sa_p) = (0.0, 0.0, 0.0);
    let mut cum = Vec::with_capacity(s.n);
    for (j, &(v, i, pw)) in fig.iter().enumerate() {
        if j > 0 {
            let dt = s.t[j] - s.t[j - 1];
            acc += 0.5 * (fig[j - 1].2.abs() + pw.abs()) * dt + (s.esw)(pi, j) - (s.esw)(pi, j - 1);
            sa_v += 0.5 * (fig[j - 1].0 * fig[j - 1].0 + v * v) * dt;
            sa_i += 0.5 * (fig[j - 1].1 * fig[j - 1].1 + i * i) * dt;
            sa_p += 0.5 * (fig[j - 1].2 * fig[j - 1].2 + pw * pw) * dt;
        }
        cum.push(acc);
        let t = s.t[j];
        for m in 0..3 {
            let av = [v.abs(), v, -v][m];
            if av > out.v[m] {
                out.v[m] = av;
                out.tv[m] = Some(t);
            }
            let ai = [i.abs(), i, -i][m];
            if ai > out.i[m] {
                out.i[m] = ai;
                out.ti[m] = Some(t);
            }
        }
        let ap = pw.abs();
        if ap > out.p_peak {
            out.p_peak = ap;
            out.tp = Some(t);
        }
    }
    let win = span * 0.01;
    if span > 0.0 && win > 0.0 {
        let mut j0 = 0;
        for j in 0..s.n {
            while s.t[j] - s.t[j0] > win {
                j0 += 1;
            }
            let dt = s.t[j] - s.t[j0];
            if dt >= 0.5 * win {
                out.p_avg = out.p_avg.max((cum[j] - cum[j0]) / dt);
            }
        }
    } else {
        out.p_avg = fig.iter().fold(0.0f64, |m, f| m.max(f.2.abs()));
    }
    if span > 0.0 {
        out.v_rms = (sa_v / span).sqrt();
        out.i_rms = (sa_i / span).sqrt();
        out.p_rms = (sa_p / span).sqrt();
        out.p_mean = acc / span;
    } else {
        out.v_rms = v0.abs();
        out.i_rms = i0.abs();
        out.p_rms = p0.abs();
        out.p_mean = p0.abs();
    }
    Some(out)
}

/// Every rating a part has with its worst figure over a recorded transient (the report's second column next to
/// `rating_lines_op`). A part whose currents were not recorded is left out.
pub fn rating_lines_waves(c: &Circuit, w: &Waves) -> Vec<RatingLine> {
    let n = w.t.len();
    if n == 0 {
        return vec![];
    }
    let nn = c.nets.len();
    let mut idx = std::collections::HashMap::new();
    for (k, (pi, pin, _)) in current_names(c).iter().enumerate() {
        idx.insert((*pi, *pin), nn - 1 + k);
    }
    let get = move |i: usize, j: usize| w.series.get(i).and_then(|s| s.values.get(j)).copied().unwrap_or(f64::NAN);
    let s = Sampler {
        c,
        n,
        t: w.t.clone(),
        volt: Box::new(move |net, j| if net == 0 { 0.0 } else { get(net - 1, j) }),
        cur: Box::new(move |p, k, j| {
            if c.parts[p].pins.len() == 2 && k == 1 {
                return idx.get(&(p, 0)).map(|&i| -get(i, j)).unwrap_or(f64::NAN);
            }
            idx.get(&(p, k)).map(|&i| get(i, j)).unwrap_or(f64::NAN)
        }),
        esw: switching_energy(c, w),
    };
    let mut out = vec![];
    for (pi, p) in c.parts.iter().enumerate() {
        let have: Vec<(Limit, f64)> = limits(&p.kind, p.variant.as_deref()).into_iter().filter_map(|l| rating(c, pi, l.key).map(|r| (l, r))).collect();
        if have.is_empty() {
            continue;
        }
        let Some((pv, pi_, pp)) = peaks(&s, pi) else { continue };
        for (l, rt) in have {
            let m = match l.sense {
                Sense::Abs => 0,
                Sense::Pos => 1,
                Sense::Neg => 2,
            };
            let (value, unit) = match l.fig {
                0 => (pv[m], "V"),
                1 => (pi_[m], "A"),
                _ => (pp, "W"),
            };
            out.push(RatingLine { part: p.id.clone(), what: what_of(l.key), value, rating: rt, unit });
        }
    }
    out
}

/// Warnings for a recorded transient (series a keep mask left out make the part skipped).
pub fn check_waves(c: &Circuit, w: &Waves) -> Vec<Diag> {
    let n = w.t.len();
    if n == 0 {
        return vec![];
    }
    let nn = c.nets.len();
    let mut idx = std::collections::HashMap::new();
    for (k, (pi, pin, _)) in current_names(c).iter().enumerate() {
        idx.insert((*pi, *pin), nn - 1 + k);
    }
    let get = move |i: usize, j: usize| w.series.get(i).and_then(|s| s.values.get(j)).copied().unwrap_or(f64::NAN);
    let s = Sampler {
        c,
        n,
        t: w.t.clone(),
        volt: Box::new(move |net, j| if net == 0 { 0.0 } else { get(net - 1, j) }),
        cur: Box::new(move |p, k, j| {
            // a two-pin part has one current series (into pin 0): the other pin takes the negative
            if c.parts[p].pins.len() == 2 && k == 1 {
                return idx.get(&(p, 0)).map(|&i| -get(i, j)).unwrap_or(f64::NAN);
            }
            idx.get(&(p, k)).map(|&i| get(i, j)).unwrap_or(f64::NAN)
        }),
        esw: switching_energy(c, w),
    };
    let mut out = run(&s);
    // the largest voltage and current of the whole run, with the first time each passes its limit
    let (mut wv, mut wi): (Option<(f64, usize, Option<f64>)>, Option<(f64, usize, Option<f64>)>) = (None, None);
    let cur_of: std::collections::HashMap<usize, usize> = current_names(c).iter().enumerate().map(|(k, (pi, _, _))| (nn - 1 + k, *pi)).collect();
    for (si, ser) in w.series.iter().enumerate() {
        let (lim, is_v) = if si + 1 < nn { (UNPHYSICAL_V, true) } else { (UNPHYSICAL_I, false) };
        let Some((j, m)) = ser.values.iter().enumerate().filter(|(_, v)| v.is_finite()).map(|(j, v)| (j, v.abs())).fold(None, |a: Option<(usize, f64)>, x| if a.is_none_or(|b| x.1 > b.1) { Some(x) } else { a }) else { continue };
        let who = if is_v { si + 1 } else { match cur_of.get(&si) { Some(&p) => p, None => continue } };
        let slot = if is_v { &mut wv } else { &mut wi };
        if m > lim && slot.is_none_or(|b| m > b.0) {
            let first = ser.values.iter().position(|v| v.is_finite() && v.abs() > lim).unwrap_or(j);
            *slot = Some((m, who, w.t.get(first).copied()));
        }
    }
    out.extend(unphysical(c, wv, wi));
    // a part's readout (a physical quantity, @M1[rpm]) that is not a finite number: said, never left silently in the
    // result (a parameter near 1e308 or 1e-308, as a gear ratio of 1e-308, overflows the quantity it scales)
    for ser in &w.series {
        let Some((id, key)) = crate::readouts::parse(&ser.name) else { continue };
        let Some(k) = ser.values.iter().position(|v| !v.is_finite()) else { continue };
        let t = w.t.get(k).copied().unwrap_or(0.0);
        out.push(
            Diag::warning(
                codes::W_UNPHYSICAL,
                format!("{id}'s {key} ({}) is not finite from t = {}. A parameter of {id} is near 1e308 or 1e-308.", ser.name, eng(t, "s")),
                format!("Check the parameters of {id}."),
            )
            .with_parts([id.to_string()])
            .at_time(t),
        );
    }
    out
}

// ------------------------------------------------------------------------------------------------ derating report

/// The state of one part of the derating report (P4). The verdict is on the worst peak over the run, the same figure the
/// live view flags: `Smoke` when it is over the rating (`> 100 %`, the warnings' rule), `Derate` when it is over the
/// derating limit, else `Pass`. `NoRating` and `NotChecked` are the parts the report cannot judge and must never drop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeratingState {
    /// The worst figure is under the derating limit.
    Pass,
    /// The worst figure is over the derating limit but not over the rating (or exactly at it: 100 % is not smoke).
    Derate,
    /// The worst figure is over the rating (`> 100 %` with the warnings' 1e-9 epsilon).
    Smoke,
    /// The part carries no rating its kind uses: listed with its kind, never dropped.
    NoRating,
    /// The part could not be checked: bypassed, or no result its figures could be read from.
    NotChecked,
}

impl DeratingState {
    /// The state as the CLI and MCP JSON spell it: `PASS`, `DERATE`, `SMOKE`, `NO_RATING` or `NOT_CHECKED`.
    pub fn as_str(self) -> &'static str {
        match self {
            DeratingState::Pass => "PASS",
            DeratingState::Derate => "DERATE",
            DeratingState::Smoke => "SMOKE",
            DeratingState::NoRating => "NO_RATING",
            DeratingState::NotChecked => "NOT_CHECKED",
        }
    }
}

/// One row of the derating report: a part against one rating, or a part with none (P4). Every rated part gives one row
/// per rating; a power row also carries the 1 %-window average the `W_OVER_POWER` warning judges (`avg`, `avg_percent`,
/// `continuous`) beside the peak the verdict and the live view use. A part with no rating gives one `NoRating` row; a
/// bypassed part one `NotChecked` row.
#[derive(Clone, Debug)]
pub struct DeratingRow {
    /// The part id ("R1").
    pub part: String,
    /// The part kind ("res").
    pub kind: String,
    /// The rating note: "prated" | "pmax" | "vwork" | "vmax" | "vrmax" | "iwork" | "ifmax" | "imax" | "vreverse"
    /// (the derived polarised-capacitor reverse margin) | "none" (a part with no rating).
    pub key: &'static str,
    /// The rating in words: "power", "working voltage", "reverse voltage", "forward current", ... (empty with no rating).
    pub what: &'static str,
    /// "W", "V", "A" or "°C" (empty with no rating).
    pub unit: &'static str,
    /// The worst figure over the run, the sign rule of the rating already applied (power: the peak |P|).
    pub value: f64,
    /// The rating the figure is compared with (0.5 V for `vreverse`; 0 with no rating).
    pub rating: f64,
    /// `100 * value / rating` (0 with no rating).
    pub percent: f64,
    /// The sample time of the worst figure (the operating point: `0.0`; no figure: `None`).
    pub time: Option<f64>,
    /// Time-weighted RMS of the figure over the recorded run, information only (`None` with no rating).
    pub rms: Option<f64>,
    /// Power rows: the 1 %-window average the `W_OVER_POWER` warning judges (information beside the peak). Temperature
    /// rows: the mean power over the run that sets the junction temperature.
    pub avg: Option<f64>,
    /// Power rows: `100 * avg / rating`.
    pub avg_percent: Option<f64>,
    /// What the verdict uses: "peak" on every rated row (empty with no rating).
    pub statistic: &'static str,
    /// Power rows: is the 1 %-window average itself over the rating (the warning's own over test).
    pub continuous: Option<bool>,
    /// The verdict.
    pub state: DeratingState,
    /// Why the part was not checked ("bypassed", "no operating point or transient", ...).
    pub note: Option<String>,
}

/// The counts of a derating report: parts (the ground symbol is not one), rated parts (a part counts when it has at least
/// one rating the report could read: a bypassed part's rating cannot be read, so a `NOT_CHECKED` row with no rating must
/// never make a part "rated"), the row verdicts, and the two states the report must never hide (no rating, not checked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeratingSummary {
    pub parts: usize,
    pub rated: usize,
    pub pass: usize,
    pub derate: usize,
    pub smoke: usize,
    pub no_rating: usize,
    pub not_checked: usize,
}

/// A sampler over an operating point: one sample at t = 0.
fn op_sampler<'a>(c: &'a Circuit, r: &'a OpResult) -> Sampler<'a> {
    Sampler {
        c,
        n: 1,
        t: vec![0.0],
        volt: Box::new(|n, _| if n == 0 { 0.0 } else { r.node_v.get(n).copied().unwrap_or(f64::NAN) }),
        cur: Box::new(|p, k, _| r.pin_i.get(p).and_then(|v| v.get(k)).copied().unwrap_or(f64::NAN)),
        esw: Box::new(|_, _| 0.0),
    }
}

/// A sampler over a recorded run (the same series mapping `check_waves` and `rating_lines_waves` use).
fn waves_sampler<'a>(c: &'a Circuit, w: &'a Waves) -> Sampler<'a> {
    let nn = c.nets.len();
    let mut idx = std::collections::HashMap::new();
    for (k, (pi, pin, _)) in current_names(c).iter().enumerate() {
        idx.insert((*pi, *pin), nn - 1 + k);
    }
    let get = move |i: usize, j: usize| w.series.get(i).and_then(|s| s.values.get(j)).copied().unwrap_or(f64::NAN);
    Sampler {
        c,
        n: w.t.len(),
        t: w.t.clone(),
        volt: Box::new(move |net, j| if net == 0 { 0.0 } else { get(net - 1, j) }),
        cur: Box::new(move |p, k, j| {
            if c.parts[p].pins.len() == 2 && k == 1 {
                return idx.get(&(p, 0)).map(|&i| -get(i, j)).unwrap_or(f64::NAN);
            }
            idx.get(&(p, k)).map(|&i| get(i, j)).unwrap_or(f64::NAN)
        }),
        esw: switching_energy(c, w),
    }
}

/// The figure a limit reads from [`FullPeaks`] with its time: voltage, current or the peak power.
fn figure_of(p: &FullPeaks, l: &Limit) -> (f64, Option<f64>) {
    let m = match l.sense {
        Sense::Abs => 0,
        Sense::Pos => 1,
        Sense::Neg => 2,
    };
    match l.fig {
        0 => (p.v[m], p.tv[m]),
        1 => (p.i[m], p.ti[m]),
        _ => (p.p_peak, p.tp),
    }
}

/// The larger of the operating point's and the run's figure (`true`: the run's won), and its time.
fn pick(po: Option<&FullPeaks>, pw: Option<&FullPeaks>, l: &Limit) -> Option<(f64, Option<f64>, bool)> {
    match (po, pw) {
        (Some(a), Some(b)) => {
            let (va, ta) = figure_of(a, l);
            let (vb, tb) = figure_of(b, l);
            if vb > va {
                Some((vb, tb, true))
            } else {
                Some((va, ta, false))
            }
        }
        (Some(a), None) => {
            let (v, t) = figure_of(a, l);
            Some((v, t, false))
        }
        (None, Some(b)) => {
            let (v, t) = figure_of(b, l);
            Some((v, t, true))
        }
        (None, None) => None,
    }
}

/// `Smoke` over the rating, `Derate` over the limit, else `Pass`: the warnings' `>` rule with the same 1e-9 epsilon, so
/// exactly 100 % is a derate (and exactly the limit a pass).
fn classify(percent: f64, limit: f64) -> DeratingState {
    if percent > 100.0 * (1.0 + EPS) {
        DeratingState::Smoke
    } else if percent > limit * (1.0 + EPS) {
        DeratingState::Derate
    } else {
        DeratingState::Pass
    }
}

/// The one row of a part its kind carries no rating for.
fn no_rating_row(p: &crate::circuit::Part) -> DeratingRow {
    DeratingRow {
        part: p.id.clone(),
        kind: p.kind.clone(),
        key: "none",
        what: "",
        unit: "",
        value: 0.0,
        rating: 0.0,
        percent: 0.0,
        time: None,
        rms: None,
        avg: None,
        avg_percent: None,
        statistic: "",
        continuous: None,
        state: DeratingState::NoRating,
        note: None,
    }
}

/// The report order: smoke rows (worst first), derate, pass, not checked, no rating (by part id).
fn rank(s: DeratingState) -> u8 {
    match s {
        DeratingState::Smoke => 0,
        DeratingState::Derate => 1,
        DeratingState::Pass => 2,
        DeratingState::NotChecked => 3,
        DeratingState::NoRating => 4,
    }
}

/// The derating and smoke report (P4): every non-ground part against every rating its kind carries, as the percent of
/// that rating, with the derating limit and the PASS / DERATE / SMOKE verdict on the worst peak over the run (the figure
/// the live view flags). Parts with no rating are listed as `NoRating` and bypassed parts as `NotChecked`, never left out.
///
/// `op` and `waves` are both optional; with both, the larger percent wins (a transient starts at the operating point for
/// most circuits, but a circuit with an initial condition does not). The limit is clamped to something usable when it is
/// not a positive finite number (80 %, the default). The function changes no diagnostic and runs no analysis.
pub fn derate(c: &Circuit, op: Option<&OpResult>, waves: Option<&Waves>, limit_pct: f64) -> (DeratingSummary, Vec<DeratingRow>) {
    let limit = if limit_pct.is_finite() && limit_pct > 0.0 { limit_pct } else { 80.0 };
    let op_s = op.map(|r| op_sampler(c, r));
    let wave_s = waves.filter(|w| !w.t.is_empty()).map(|w| waves_sampler(c, w));
    let mut rows: Vec<DeratingRow> = Vec::new();
    for (pi, p) in c.parts.iter().enumerate() {
        if p.kind == "gnd" {
            continue;
        }
        let have: Vec<(Limit, f64)> = limits(&p.kind, p.variant.as_deref()).into_iter().filter_map(|l| rating(c, pi, l.key).map(|r| (l, r))).collect();
        // a polarised capacitor's reverse margin is a second rating, derived from the 0.5 V a polarised part takes
        let rev = p.kind == "cap" && polarised(p.variant.as_deref()) && rating(c, pi, "vwork").is_some();
        // the junction temperature: Tj max and Rth both set
        let therm = if thermal(&p.kind, p.variant.as_deref()) { rating(c, pi, "tjmax").zip(rating(c, pi, "rth")) } else { None };
        if have.is_empty() && !rev && therm.is_none() {
            rows.push(no_rating_row(p));
            continue;
        }
        let po = op_s.as_ref().and_then(|s| peaks_full(s, pi));
        let pw = wave_s.as_ref().and_then(|s| peaks_full(s, pi));
        if po.is_none() && pw.is_none() {
            let why = match (op_s.is_some(), wave_s.is_some()) {
                (_, true) => "the recorded run has no current for this part",
                (true, false) => "the operating point has no current for this part",
                _ => "no operating point or transient was recorded",
            };
            let mut push = |key: &'static str, what: &'static str, unit: &'static str, rating: f64| {
                rows.push(DeratingRow {
                    part: p.id.clone(),
                    kind: p.kind.clone(),
                    key,
                    what,
                    unit,
                    value: 0.0,
                    rating,
                    percent: 0.0,
                    time: None,
                    rms: None,
                    avg: None,
                    avg_percent: None,
                    statistic: "peak",
                    continuous: None,
                    state: DeratingState::NotChecked,
                    note: Some(why.to_string()),
                });
            };
            for (l, rt) in &have {
                let unit = match l.fig {
                    0 => "V",
                    1 => "A",
                    _ => "W",
                };
                push(l.key, what_of(l.key), unit, *rt);
            }
            if rev {
                push("vreverse", REVERSE_WHAT, "V", REVERSE_MARGIN);
            }
            if let Some((tj, _)) = therm {
                push("tjmax", TEMP_WHAT, "°C", tj);
            }
            continue;
        }
        // the run the RMS is read from: the recorded run when there is one, else the operating point
        let rms_src = pw.or(po);
        for (l, rt) in &have {
            let Some((value, time, from_waves)) = pick(po.as_ref(), pw.as_ref(), l) else { continue };
            let src = if from_waves { pw.as_ref() } else { po.as_ref() };
            let percent = 100.0 * value / rt;
            let state = classify(percent, limit);
            let (avg, avg_percent, continuous) = if l.fig == 2 {
                let a = src.map(|x| x.p_avg).unwrap_or(value);
                (Some(a), Some(100.0 * a / rt), Some(a > rt * (1.0 + EPS)))
            } else {
                (None, None, None)
            };
            let rms = rms_src.map(|x| match l.fig {
                0 => x.v_rms,
                1 => x.i_rms,
                _ => x.p_rms,
            });
            let unit = match l.fig {
                0 => "V",
                1 => "A",
                _ => "W",
            };
            rows.push(DeratingRow {
                part: p.id.clone(),
                kind: p.kind.clone(),
                key: l.key,
                what: what_of(l.key),
                unit,
                value,
                rating: *rt,
                percent,
                time,
                rms,
                avg,
                avg_percent,
                statistic: "peak",
                continuous,
                state,
                note: None,
            });
        }
        if rev {
            let (value, time) = match (po.map(|x| x.v[2]), pw.map(|x| x.v[2])) {
                (Some(va), Some(vb)) => {
                    if vb > va {
                        (vb, pw.and_then(|x| x.tv[2]))
                    } else {
                        (va, po.and_then(|x| x.tv[2]))
                    }
                }
                (Some(va), None) => (va, po.and_then(|x| x.tv[2])),
                (None, Some(vb)) => (vb, pw.and_then(|x| x.tv[2])),
                (None, None) => (0.0, None),
            };
            let percent = 100.0 * value / REVERSE_MARGIN;
            rows.push(DeratingRow {
                part: p.id.clone(),
                kind: p.kind.clone(),
                key: "vreverse",
                what: REVERSE_WHAT,
                unit: "V",
                value,
                rating: REVERSE_MARGIN,
                percent,
                time,
                rms: rms_src.map(|x| x.v_rms),
                avg: None,
                avg_percent: None,
                statistic: "peak",
                continuous: None,
                state: classify(percent, limit),
                note: None,
            });
        }
        if let Some((tjmax, rth)) = therm {
            // Tj = Ta + P x Rth on the run's mean power (the junction does not follow the mains cycle); the percent is the
            // share of the rise allowed above the temperature around the part
            let ta = crate::temperature::circuit_temp(&c.file).unwrap_or(25.0);
            let (pwr, time) = match (po.map(|x| (x.p_mean, x.tp)), pw.map(|x| (x.p_mean, x.tp))) {
                (Some(a), Some(b)) => if b.0 > a.0 { b } else { a },
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => (0.0, None),
            };
            let tj = ta + pwr.max(0.0) * rth;
            let percent = if tjmax > ta { 100.0 * (tj - ta) / (tjmax - ta) } else { f64::INFINITY };
            rows.push(DeratingRow {
                part: p.id.clone(),
                kind: p.kind.clone(),
                key: "tjmax",
                what: TEMP_WHAT,
                unit: "°C",
                value: tj,
                rating: tjmax,
                percent,
                time,
                rms: None,
                avg: Some(pwr),
                avg_percent: None,
                statistic: "average",
                continuous: None,
                state: classify(percent, limit),
                note: None,
            });
        }
    }
    // bypassed parts are not in `c.parts`: they are listed as not checked, never as "no rating"
    for b in &c.bypassed {
        rows.push(DeratingRow {
            part: b.id.clone(),
            kind: b.kind.clone(),
            key: "none",
            what: "",
            unit: "",
            value: 0.0,
            rating: 0.0,
            percent: 0.0,
            time: None,
            rms: None,
            avg: None,
            avg_percent: None,
            statistic: "",
            continuous: None,
            state: DeratingState::NotChecked,
            note: Some("bypassed".to_string()),
        });
    }
    rows.sort_by(|a, b| {
        rank(a.state)
            .cmp(&rank(b.state))
            .then_with(|| b.percent.partial_cmp(&a.percent).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.part.cmp(&b.part))
            .then_with(|| a.key.cmp(b.key))
    });
    let mut summary = DeratingSummary::default();
    let mut parts: Vec<&str> = Vec::new();
    let mut rated: Vec<&str> = Vec::new();
    for r in &rows {
        match r.state {
            DeratingState::Smoke => summary.smoke += 1,
            DeratingState::Derate => summary.derate += 1,
            DeratingState::Pass => summary.pass += 1,
            DeratingState::NoRating => summary.no_rating += 1,
            DeratingState::NotChecked => summary.not_checked += 1,
        }
        if !parts.contains(&r.part.as_str()) {
            parts.push(&r.part);
        }
        // a part is rated when a rating could be read for it: `key == "none"` is the row of a part with no rating (and the
        // single row of a bypassed part, whose rating the circuit no longer holds), never a rated part
        if r.key != "none" && !rated.contains(&r.part.as_str()) {
            rated.push(&r.part);
        }
    }
    summary.parts = parts.len();
    summary.rated = rated.len();
    (summary, rows)
}

/// "reverse voltage (polarised)": the derived 0.5 V margin is not a user rating and the row says so.
const REVERSE_WHAT: &str = "reverse voltage (polarised)";

#[cfg(test)]
mod tests {
    use super::*;

    /// A source `v` across one two-pin part X1 between the 0 V and the `v` rail, the part's `p` and `extra` (rating notes)
    /// as JSON fragments. The ground symbol is a part like any other and must never be in the report.
    fn two_pin(v: f64, ty: &str, p: &str, extra: &str, variant: &str) -> Circuit {
        let json = format!(
            r#"{{"bsc":1,"name":"t","parts":[
                {{"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{{"v":{v}}}}},
                {{"id":"G","type":"gnd","pins":[[0,8]]}},
                {{"id":"X1","type":"{ty}"{variant},"pins":[[10,0],[10,8]],"p":{{{p}}}{extra}}}],
                "wires":[[0,0,10,0],[0,8,10,8]],"labels":[]}}"#
        );
        crate::load(&json).unwrap_or_else(|d| panic!("{d:#?}"))
    }

    fn op_of(c: &Circuit) -> OpResult {
        crate::analysis::op(c).unwrap_or_else(|d| panic!("{d:#?}"))
    }

    /// The Temperature row: Tj = Ta + P x Rth on the part's power, its percent the share of the rise allowed above the
    /// circuit temperature; a part with Tj max but no Rth has no such row, and one with neither has no rating.
    #[test]
    fn the_temperature_row_is_the_share_of_the_allowed_rise() {
        let json = |extra: &str| format!(
            r#"{{"bsc":1,"name":"t","sim":{{"temp":55}},"parts":[
                {{"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{{"v":5}}}},
                {{"id":"G","type":"gnd","pins":[[0,8]]}},
                {{"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{{"r":100}}}},
                {{"id":"D1","type":"diode","pins":[[10,0],[10,8]],"p":{{}}{extra}}}],
                "wires":[[0,8,10,8]],"labels":[]}}"#
        );
        let c = crate::load(&json(r#","tjmax":125,"rth":500"#)).unwrap_or_else(|d| panic!("{d:#?}"));
        let op = op_of(&c);
        let (_, rows) = derate(&c, Some(&op), None, 80.0);
        let r = rows.iter().find(|r| r.part == "D1" && r.key == "tjmax").unwrap_or_else(|| panic!("{rows:#?}"));
        let pw = r.avg.unwrap_or_else(|| panic!("{r:#?}"));
        assert!(pw > 0.02 && pw < 0.05, "about 43 mA at 0.7 V: {r:#?}");
        assert!((r.value - (55.0 + pw * 500.0)).abs() < 1e-9, "{r:#?}");
        assert!((r.percent - 100.0 * pw * 500.0 / 70.0).abs() < 1e-9, "{r:#?}");
        assert_eq!((r.unit, r.what, r.rating), ("°C", TEMP_WHAT, 125.0));
        let c = crate::load(&json(r#","tjmax":125"#)).unwrap_or_else(|d| panic!("{d:#?}"));
        let (_, rows) = derate(&c, Some(&op_of(&c)), None, 80.0);
        assert!(rows.iter().any(|r| r.part == "D1" && r.state == DeratingState::NoRating), "Tj max without Rth: {rows:#?}");
    }

    #[test]
    fn the_limit_is_the_verdicts_and_not_a_fixed_threshold() {
        // 8.5 V into 1 kOhm is 72.25 mW, 85 % of a 85 mW rating
        let c = two_pin(8.5, "res", r#""r":1000"#, r#","prated":0.085"#, "");
        let op = op_of(&c);
        let (s80, rows) = derate(&c, Some(&op), None, 80.0);
        let r = rows.iter().find(|r| r.part == "X1" && r.key == "prated").unwrap_or_else(|| panic!("{rows:#?}"));
        assert!((r.percent - 85.0).abs() < 1e-9, "{r:#?}");
        assert_eq!(r.state, DeratingState::Derate, "{r:#?}");
        assert_eq!((s80.pass, s80.derate, s80.smoke), (0, 1, 0), "{s80:#?}");
        // the same figures under a 90 % limit pass
        let (s90, rows) = derate(&c, Some(&op), None, 90.0);
        let r = rows.iter().find(|r| r.part == "X1" && r.key == "prated").unwrap_or_else(|| panic!("{rows:#?}"));
        assert_eq!(r.state, DeratingState::Pass, "{r:#?}");
        assert_eq!((s90.pass, s90.derate, s90.smoke), (1, 0, 0), "{s90:#?}");
        // a limit that is not usable falls back to the 80 % default instead of accepting everything
        let (s, _) = derate(&c, Some(&op), None, f64::NAN);
        assert_eq!(s.derate, 1, "{s:#?}");
        let (s, _) = derate(&c, Some(&op), None, 0.0);
        assert_eq!(s.derate, 1, "{s:#?}");
    }

    #[test]
    fn exactly_the_limit_passes_and_exactly_the_rating_is_not_smoke() {
        // 4 V into 100 Ohm is 160 mW: 80 % of 200 mW (exactly the 80 % limit), 100 % of 160 mW (exactly the rating)
        let at_limit = two_pin(4.0, "res", r#""r":100"#, r#","prated":0.2"#, "");
        let (_, rows) = derate(&at_limit, Some(&op_of(&at_limit)), None, 80.0);
        let r = rows.iter().find(|r| r.part == "X1").unwrap_or_else(|| panic!("{rows:#?}"));
        assert!((r.percent - 80.0).abs() < 1e-9 && r.state == DeratingState::Pass, "{r:#?}");
        let at_rating = two_pin(4.0, "res", r#""r":100"#, r#","prated":0.16"#, "");
        let (s, rows) = derate(&at_rating, Some(&op_of(&at_rating)), None, 80.0);
        let r = rows.iter().find(|r| r.part == "X1").unwrap_or_else(|| panic!("{rows:#?}"));
        assert!((r.percent - 100.0).abs() < 1e-9, "{r:#?}");
        assert_eq!(r.state, DeratingState::Derate, "100 % is not smoke: {r:#?}");
        assert_eq!(s.smoke, 0, "{s:#?}");
    }

    #[test]
    fn a_polarised_capacitor_gets_its_reverse_margin_row() {
        // driven 5 V backwards through a polarised 16 V part: 31.25 % of vwork, but 1000 % of the 0.5 V it takes
        let c = two_pin(-5.0, "cap", r#""c":1e-6"#, r#","vwork":16"#, r#","variant":"polarized""#);
        let (s, rows) = derate(&c, Some(&op_of(&c)), None, 80.0);
        let fwd = rows.iter().find(|r| r.part == "X1" && r.key == "vwork").unwrap_or_else(|| panic!("{rows:#?}"));
        assert!((fwd.value - 5.0).abs() < 1e-12 && (fwd.percent - 31.25).abs() < 1e-9, "{fwd:#?}");
        assert_eq!(fwd.state, DeratingState::Pass, "{fwd:#?}");
        let rev = rows.iter().find(|r| r.part == "X1" && r.key == "vreverse").unwrap_or_else(|| panic!("{rows:#?}"));
        assert_eq!((rev.what, rev.unit), (REVERSE_WHAT, "V"), "{rev:#?}");
        assert!((rev.value - 5.0).abs() < 1e-12 && (rev.rating - REVERSE_MARGIN).abs() < 1e-15, "{rev:#?}");
        assert!((rev.percent - 1000.0).abs() < 1e-9, "{rev:#?}");
        assert_eq!(rev.state, DeratingState::Smoke, "{rev:#?}");
        assert_eq!(rev.time, Some(0.0), "an op has one sample at t = 0: {rev:#?}");
        assert_eq!((s.pass, s.smoke, s.rated), (1, 1, 1), "{s:#?}");
        // a non-polarised capacitor has the vwork row only
        let plain = two_pin(-5.0, "cap", r#""c":1e-6"#, r#","vwork":16"#, "");
        let (_, rows) = derate(&plain, Some(&op_of(&plain)), None, 80.0);
        assert!(rows.iter().all(|r| r.key != "vreverse"), "{rows:#?}");
    }

    #[test]
    fn a_bypassed_part_is_not_checked_never_no_rating() {
        // R1 has a rating but the simulation leaves it out: the report says so instead of judging it
        let json = r#"{"bsc":1,"name":"t","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{"v":5}},
            {"id":"G","type":"gnd","pins":[[0,8]]},
            {"id":"X1","type":"res","pins":[[10,0],[10,8]],"p":{"r":1000},"prated":0.25,"bypass":"open"}],
            "wires":[[0,0,10,0],[0,8,10,8]],"labels":[]}"#;
        let c = crate::load(json).unwrap_or_else(|d| panic!("{d:#?}"));
        assert!(c.parts.iter().all(|p| p.id != "X1") && c.bypassed.len() == 1, "the bypass is in the circuit model: {:#?}", c.bypassed);
        let (s, rows) = derate(&c, Some(&op_of(&c)), None, 80.0);
        let x = rows.iter().find(|r| r.part == "X1").unwrap_or_else(|| panic!("{rows:#?}"));
        assert_eq!(x.state, DeratingState::NotChecked, "{x:#?}");
        assert_eq!(x.note.as_deref(), Some("bypassed"), "{x:#?}");
        assert!((x.value - 0.0).abs() < 1e-15 && x.time.is_none(), "{x:#?}");
        assert_eq!((s.not_checked, s.no_rating), (1, 1), "V1 has no rating: {s:#?}");
        // a bypassed part's rating is not in the circuit any more: the row must not count it as rated (W85 finding 2)
        assert_eq!(s.rated, 0, "a bypassed part has no readable rating: {s:#?}");
    }

    #[test]
    fn a_part_with_no_rating_carries_no_numbers() {
        let c = two_pin(5.0, "res", r#""r":1000"#, "", "");
        let (s, rows) = derate(&c, Some(&op_of(&c)), None, 80.0);
        let r = rows.iter().find(|r| r.kind == "res").unwrap_or_else(|| panic!("{rows:#?}"));
        assert_eq!((r.key, r.what, r.unit, r.statistic), ("none", "", "", ""), "{r:#?}");
        assert_eq!(r.state, DeratingState::NoRating, "{r:#?}");
        assert!(r.time.is_none() && r.rms.is_none() && r.avg.is_none() && r.avg_percent.is_none() && r.continuous.is_none(), "{r:#?}");
        // the spelling the CLI's JSON uses for every state
        assert_eq!(
            [DeratingState::Pass, DeratingState::Derate, DeratingState::Smoke, DeratingState::NoRating, DeratingState::NotChecked].map(DeratingState::as_str),
            ["PASS", "DERATE", "SMOKE", "NO_RATING", "NOT_CHECKED"]
        );
        assert_eq!((s.parts, s.no_rating, s.rated), (2, 2, 0), "{s:#?}");
    }

    #[test]
    fn the_rms_is_the_time_weighted_one() {
        // 10 V step into 1 kOhm + 1 uF from 0 V: P(t) = 0.1 e^(-2t/tau) W, tau = RC = 1 ms
        let json = r#"{"bsc":1,"name":"t","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{"v":10}},
            {"id":"G","type":"gnd","pins":[[0,8]]},
            {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000},"prated":0.2},
            {"id":"C1","type":"cap","pins":[[10,0],[10,8]],"p":{"c":1e-6,"ic":0},"vwork":6.3}],
            "wires":[[0,8,10,8]],"labels":[]}"#;
        let c = crate::load(json).unwrap_or_else(|d| panic!("{d:#?}"));
        let w = crate::analysis::tran(&c, 10e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
        let (summary, rows) = derate(&c, None, Some(&w), 80.0);
        let r = rows.iter().find(|r| r.part == "R1" && r.key == "prated").unwrap_or_else(|| panic!("{rows:#?}"));
        let tau = 1e-3f64;
        let t = 10e-3f64;
        let p_rms = (0.01 * tau / (4.0 * t) * (1.0 - crate::math::exp(-4.0 * t / tau))).sqrt();
        let got = r.rms.unwrap_or_else(|| panic!("power row without rms: {r:#?}"));
        assert!((got - p_rms).abs() <= p_rms * 1e-3, "closed form {p_rms} W, report {got}: {r:#?}");
        assert_eq!(r.time, Some(w.t[0]), "the resistor peak is the first sample: {r:#?}");
        assert_eq!(r.state, DeratingState::Pass, "{r:#?}");
        assert_eq!((summary.pass, summary.smoke), (1, 1), "R1 passes, C1 is over vwork: {summary:#?}");
    }

    #[test]
    fn the_peak_is_the_verdict_and_the_window_average_is_beside_it() {
        // the pulse case docs/USER_GUIDE.md documents: 0.1 ms of 4 W in a 0.3 s run is far under a 250 mW rating
        // averaged over its 1 % window, while the peak is 1600 % of it: the live view and the report say smoke
        let json = r#"{"bsc":1,"name":"t","parts":[
            {"id":"V1","type":"vpulse","pins":[[0,0],[0,8]],"p":{"v1":0,"v2":20,"delay":0.1,"rise":1e-6,"fall":1e-6,"width":1e-4,"period":2}},
            {"id":"G","type":"gnd","pins":[[0,8]]},
            {"id":"R1","type":"res","pins":[[10,0],[10,8]],"p":{"r":100},"prated":0.25}],
            "wires":[[0,0,10,0],[0,8,10,8]],"labels":[]}"#;
        let c = crate::load(json).unwrap_or_else(|d| panic!("{d:#?}"));
        let w = crate::analysis::tran(&c, 0.3, 1e-3).unwrap_or_else(|d| panic!("{d:#?}"));
        let (_, rows) = derate(&c, None, Some(&w), 80.0);
        let r = rows.iter().find(|r| r.part == "R1" && r.key == "prated").unwrap_or_else(|| panic!("{rows:#?}"));
        assert!((r.percent - 1600.0).abs() < 1e-6, "4 W against 250 mW: {r:#?}");
        assert_eq!(r.state, DeratingState::Smoke, "{r:#?}");
        let avg_pct = r.avg_percent.unwrap_or_else(|| panic!("power row without avg_percent: {r:#?}"));
        assert!(avg_pct < 100.0, "the 1 %-window average is under the rating: {r:#?}");
        assert_eq!(r.continuous, Some(false), "{r:#?}");
    }
}
