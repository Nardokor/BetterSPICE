//! Live-view equivalents of two-terminal vendor subcircuits (`bspice models equiv`).
//!
//! The live engine runs a vendor `.subckt` only through an `equiv` (crates/bs-engine/src/devices/subckt.rs): one engine
//! part that stands in for it. About 70 000 catalog entries are two-terminal subcircuits (Murata / TDK / Wurth / Kemet
//! capacitors, inductors and ferrite beads, plus diode macros). This module measures each in ngspice and fits that one part:
//!
//! - **linear passives**: a 1 A AC sweep (10 Hz to 3 GHz) gives Z(f). Candidates are `cap` (C, ESR, ESL), `ind`
//!   (L, DCR, parallel Cp and Rp: Z = (DCR + sL) || 1/(sCp) || Rp, the ferrite-bead model) and `res`; each is fitted to the
//!   complex log ratio ln(Zmodel / Zvendor) over its band by Levenberg-Marquardt, then simplified (parameters that do not
//!   matter are dropped). The error is the RMS of |ln(Zmodel / Zvendor)| over the band (a relative error, magnitude and
//!   phase together);
//! - **diode-like parts** (diode macros, Zener, TVS, Schottky, LED): a DC I-V sweep (forward to 1500 V in segments, reverse
//!   likewise). `diode` IS, N, RS from V = N Vt ln(I/IS + 1) + I RS (linear least squares), BV where the reverse current
//!   reaches 1 mA, CJ0 from the small-signal capacitance at zero bias. The error is the worst relative current error between
//!   1 mA and 100 mA;
//! - anything else (sources, tubes, saturating or multi-resonance models) is rejected above the error limits.
//!
//! Output (`model-equiv/<kind>[-n].json`, keyed by catalog id): `{equiv: {type, variant?, p, pins?}, err, max, band, how}`.
//! The UI attaches it to the placed `subckt` as `p.equiv` (+ `approx`, `err`, `how`); Simulate keeps running the vendor model.

use crate::catalog::{default_search_dirs, Catalog, Entry};
use crate::convert::convert;
pub mod terminals;

use crate::deck::Deck;
use crate::ng::{self, Mode, NgFail};
use crate::parse::{DefRef, Library};
use crate::text::fmt_num;
use crate::validate::{assemble, dut_lines};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------------------------------------ limits

/// Highest RMS |ln(Zmodel / Zvendor)| over the band for an impedance fit to be kept (0.30 = within about 30 %).
pub const MAX_Z_RMS: f64 = 0.30;
/// Highest worst-point error of an impedance fit (resonances move a lot of phase for a small shift of frequency).
pub const MAX_Z_PEAK: f64 = 1.5;
/// Highest worst relative current error between 1 mA and 100 mA for a diode fit.
pub const MAX_I_ERR: f64 = 0.40;
/// Highest worst relative voltage error between 0.1 mA and 50 mA for a varistor / clamp fit.
pub const MAX_V_ERR: f64 = 0.15;
/// Lowest frequency of the fit band (below it the sweep only measures leakage and DC resistance).
pub const F_LO: f64 = 100.0;
const AC_F1: f64 = 10.0;
const AC_F2: f64 = 3e9;
const AC_PPD: u32 = 10;
/// Thermal voltage at ngspice's 300.15 K.
const VT: f64 = 0.025864186;

// ------------------------------------------------------------------------------------------------------ complex

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cx {
    pub re: f64,
    pub im: f64,
}

impl Cx {
    pub fn new(re: f64, im: f64) -> Cx {
        Cx { re, im }
    }
    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    pub fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }
    pub fn add(self, o: Cx) -> Cx {
        Cx::new(self.re + o.re, self.im + o.im)
    }
    pub fn mul(self, o: Cx) -> Cx {
        Cx::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    pub fn inv(self) -> Cx {
        let d = self.re * self.re + self.im * self.im;
        Cx::new(self.re / d, -self.im / d)
    }
    pub fn div(self, o: Cx) -> Cx {
        self.mul(o.inv())
    }
}

/// Z(f) of a vendor model.
#[derive(Clone, Debug, Default)]
pub struct ZSweep {
    pub f: Vec<f64>,
    pub z: Vec<Cx>,
}

// ------------------------------------------------------------------------------------------------------ networks

pub fn z_cap(w: f64, c: f64, esr: f64, esl: f64) -> Cx {
    Cx::new(esr, w * esl - 1.0 / (w * c))
}

pub fn z_ind(w: f64, l: f64, dcr: f64, cp: f64, rp: f64) -> Cx {
    let y = Cx::new(dcr, w * l).inv().add(Cx::new(1.0 / rp, w * cp));
    y.inv()
}

/// (ln |zm / zr|, arg(zm / zr)): the complex log of the ratio, so magnitude and phase errors count alike.
fn log_ratio(zm: Cx, zr: Cx) -> (f64, f64) {
    let d = zm.div(zr);
    (d.abs().max(1e-300).ln(), d.arg())
}

// ------------------------------------------------------------------------------------------------------ Levenberg-Marquardt

/// Minimise sum r(x)^2 over x = ln(parameters), box-bounded. Returns (x, cost = sum r^2).
pub(crate) fn lm(x0: &[f64], lo: &[f64], hi: &[f64], resid: &dyn Fn(&[f64]) -> Vec<f64>, iters: usize) -> (Vec<f64>, f64) {
    let n = x0.len();
    let clamp = |x: &mut Vec<f64>| {
        for k in 0..n {
            x[k] = x[k].clamp(lo[k], hi[k]);
        }
    };
    let mut x = x0.to_vec();
    clamp(&mut x);
    let cost_of = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let mut r = resid(&x);
    let mut cost = cost_of(&r);
    let mut lambda = 1e-2;
    for _ in 0..iters {
        // forward-difference Jacobian in ln space
        let m = r.len();
        let mut jac = vec![vec![0.0; n]; m];
        for k in 0..n {
            let h = 1e-5;
            let mut xp = x.clone();
            xp[k] += h;
            let rp = resid(&xp);
            for i in 0..m {
                jac[i][k] = (rp[i] - r[i]) / h;
            }
        }
        let mut a = vec![vec![0.0; n]; n];
        let mut g = vec![0.0; n];
        for i in 0..m {
            for p in 0..n {
                g[p] += jac[i][p] * r[i];
                for q in 0..n {
                    a[p][q] += jac[i][p] * jac[i][q];
                }
            }
        }
        let mut improved = false;
        for _ in 0..12 {
            let mut aa = a.clone();
            for p in 0..n {
                aa[p][p] += lambda * (a[p][p] + 1e-12);
            }
            let Some(d) = solve(&aa, &g.iter().map(|v| -v).collect::<Vec<_>>()) else {
                lambda *= 10.0;
                continue;
            };
            let mut xn: Vec<f64> = x.iter().zip(&d).map(|(a, b)| a + b.clamp(-3.0, 3.0)).collect();
            clamp(&mut xn);
            let rn = resid(&xn);
            let cn = cost_of(&rn);
            if cn.is_finite() && cn < cost {
                let rel = (cost - cn) / cost.max(1e-30);
                x = xn;
                r = rn;
                cost = cn;
                lambda = (lambda * 0.3).max(1e-9);
                improved = rel > 1e-9;
                break;
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    (x, cost)
}

/// Gaussian elimination with partial pivoting.
pub(crate) fn solve(a: &[Vec<f64>], b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = (0..n).map(|i| a[i].iter().cloned().chain(std::iter::once(b[i])).collect()).collect();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| m[i][c].abs().partial_cmp(&m[j][c].abs()).unwrap_or(std::cmp::Ordering::Equal))?;
        if m[p][c].abs() < 1e-300 {
            return None;
        }
        m.swap(c, p);
        for r in c + 1..n {
            let f = m[r][c] / m[c][c];
            for k in c..=n {
                m[r][k] -= f * m[c][k];
            }
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| m[i][k] * x[k]).sum();
        x[i] = (m[i][n] - s) / m[i][i];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

// ------------------------------------------------------------------------------------------------------ passive fit

/// A fitted engine part and how well it matches.
#[derive(Clone, Debug)]
pub struct Fit {
    pub ty: &'static str,
    pub p: BTreeMap<String, f64>,
    /// RMS of |ln(Zmodel / Zvendor)| over the band (impedance fits) or worst relative current error (diode fits).
    pub err: f64,
    /// Worst single point.
    pub max: f64,
    /// Band (Hz) or current window (A) the error covers.
    pub band: (f64, f64),
    /// Subcircuit pin per equivalent pin (diode: anode, cathode).
    pub pins: Vec<usize>,
    /// Human sentence for the live-view notice.
    pub how: String,
}

fn median(v: &mut Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(v[v.len() / 2])
}

/// Frequency where `Im Z` changes sign in the direction `up` (from negative to positive when true), log-interpolated.
fn reactance_zero(z: &ZSweep, up: bool) -> Option<f64> {
    for k in 1..z.f.len() {
        let (a, b) = (z.z[k - 1].im, z.z[k].im);
        let hit = if up { a < 0.0 && b >= 0.0 } else { a > 0.0 && b <= 0.0 };
        if hit && z.f[k - 1] >= F_LO {
            let t = a / (a - b);
            return Some((z.f[k - 1].ln() + t * (z.f[k].ln() - z.f[k - 1].ln())).exp());
        }
    }
    None
}

fn band_idx(z: &ZSweep, lo: f64, hi: f64) -> Vec<usize> {
    (0..z.f.len()).filter(|&k| z.f[k] >= lo * 0.999 && z.f[k] <= hi * 1.001).collect()
}

/// Residuals over the band for a model function.
fn resid_of(z: &ZSweep, idx: &[usize], model: &dyn Fn(f64, &[f64]) -> Cx, x: &[f64]) -> Vec<f64> {
    let p: Vec<f64> = x.iter().map(|v| v.exp()).collect();
    let mut r = Vec::with_capacity(idx.len() * 2);
    for &k in idx {
        let w = 2.0 * std::f64::consts::PI * z.f[k];
        let (a, b) = log_ratio(model(w, &p), z.z[k]);
        r.push(a);
        r.push(b);
    }
    r
}

/// (rms, max) of |ln(Zmodel / Zvendor)| over the band.
fn band_error(z: &ZSweep, idx: &[usize], model: &dyn Fn(f64, &[f64]) -> Cx, p: &[f64]) -> (f64, f64) {
    let mut s = 0.0;
    let mut mx: f64 = 0.0;
    for &k in idx {
        let w = 2.0 * std::f64::consts::PI * z.f[k];
        let (a, b) = log_ratio(model(w, p), z.z[k]);
        let e = a.hypot(b);
        s += e * e;
        mx = mx.max(e);
    }
    ((s / idx.len().max(1) as f64).sqrt(), mx)
}

/// Fit parameters `x0` (ln-space, `lo..hi` bounds) of `model` to `z` over `idx`; best of several starts.
fn fit_model(z: &ZSweep, idx: &[usize], model: &dyn Fn(f64, &[f64]) -> Cx, starts: &[Vec<f64>], lo: &[f64], hi: &[f64]) -> (Vec<f64>, f64) {
    let f = |x: &[f64]| resid_of(z, idx, model, x);
    let mut best: Option<(Vec<f64>, f64)> = None;
    for s in starts {
        let (x, c) = lm(s, lo, hi, &f, 80);
        if best.as_ref().map_or(true, |b| c < b.1) {
            best = Some((x, c));
        }
    }
    best.unwrap()
}

/// Fit the parameters still in use again after the others were dropped (`dropped[k]` is what a dropped parameter stands
/// for: 0, or infinity for a parallel resistance), starting from `p`.
fn refine(z: &ZSweep, idx: &[usize], model: &dyn Fn(f64, &[f64]) -> Cx, p: &[f64], keep: &[bool], dropped: &[f64], lo: &[f64], hi: &[f64]) -> Vec<f64> {
    let ks: Vec<usize> = (0..p.len()).filter(|&k| keep[k]).collect();
    if ks.is_empty() || ks.len() == p.len() {
        return p.to_vec();
    }
    let full = |x: &[f64]| -> Vec<f64> {
        let mut q = dropped.to_vec();
        for (j, &k) in ks.iter().enumerate() {
            q[k] = x[j].exp();
        }
        q
    };
    let f = |x: &[f64]| {
        let q = full(x);
        let mut r = Vec::with_capacity(idx.len() * 2);
        for &k in idx {
            let (a, b) = log_ratio(model(2.0 * std::f64::consts::PI * z.f[k], &q), z.z[k]);
            r.push(a);
            r.push(b);
        }
        r
    };
    let x0: Vec<f64> = ks.iter().map(|&k| p[k].ln()).collect();
    let (l, h): (Vec<f64>, Vec<f64>) = ks.iter().map(|&k| (lo[k], hi[k])).unzip();
    let (x, _) = lm(&x0, &l, &h, &f, 80);
    full(&x)
}

fn ln_all(v: &[f64]) -> Vec<f64> {
    v.iter().map(|x| x.ln()).collect()
}

/// Capacitor: C, ESR, ESL. Needs a capacitive low-frequency response.
pub fn fit_cap(z: &ZSweep) -> Option<Fit> {
    let lo_idx: Vec<usize> = (0..z.f.len()).filter(|&k| z.f[k] >= F_LO && z.z[k].im < 0.0 && z.z[k].arg() < -60f64.to_radians()).take(6).collect();
    if lo_idx.len() < 3 {
        return None;
    }
    let c0 = median(&mut lo_idx.iter().map(|&k| -1.0 / (2.0 * std::f64::consts::PI * z.f[k] * z.z[k].im)).collect())?;
    let srf = reactance_zero(z, true);
    let fmax = *z.f.last()?;
    let hi = srf.map(|s| (2.0 * s).min(fmax)).unwrap_or(fmax);
    let idx = band_idx(z, F_LO, hi);
    if idx.len() < 6 {
        return None;
    }
    let (esl0, esr0) = match srf {
        Some(s) => {
            let k = (0..z.f.len()).min_by(|&a, &b| (z.f[a] / s).ln().abs().partial_cmp(&(z.f[b] / s).ln().abs()).unwrap_or(std::cmp::Ordering::Equal))?;
            (1.0 / ((2.0 * std::f64::consts::PI * s).powi(2) * c0), z.z[k].abs().max(1e-4))
        }
        None => (1e-10, idx.iter().map(|&k| z.z[k].re).fold(f64::MAX, f64::min).clamp(1e-3, 1e3)),
    };
    let model = |w: f64, p: &[f64]| z_cap(w, p[0], p[1], p[2]);
    let lo = ln_all(&[1e-15, 1e-6, 1e-13]);
    let hi_b = ln_all(&[10.0, 1e4, 1e-3]);
    let starts: Vec<Vec<f64>> = [[1.0, 1.0, 1.0], [0.9, 3.0, 0.6], [1.1, 0.3, 1.6], [1.0, 10.0, 1.0]].iter().map(|m| ln_all(&[c0 * m[0], (esr0 * m[1]).clamp(1e-6, 1e4), (esl0 * m[2]).clamp(1e-13, 1e-3)])).collect();
    let (x, _) = fit_model(z, &idx, &model, &starts, &lo, &hi_b);
    let mut p: Vec<f64> = x.iter().map(|v| v.exp()).collect();
    let (rms, _) = band_error(z, &idx, &model, &p);
    // simplify: ESL below the point where it matters (SRF beyond the band) and a negligible ESR go
    let try_drop = |p: &mut Vec<f64>, k: usize, floor: f64| {
        let mut q = p.clone();
        q[k] = floor;
        let (r2, _) = band_error(z, &idx, &model, &q);
        if r2 <= rms * 1.03 + 0.005 {
            *p = q;
            true
        } else {
            false
        }
    };
    let mut keep = [true, true, true];
    if try_drop(&mut p, 2, 0.0) {
        keep[2] = false;
    }
    if try_drop(&mut p, 1, 0.0) {
        keep[1] = false;
    }
    let p = refine(z, &idx, &model, &p, &keep, &[0.0, 0.0, 0.0], &lo, &hi_b);
    let (rms, mx) = band_error(z, &idx, &model, &p);
    let mut m = BTreeMap::new();
    m.insert("c".to_string(), sig(p[0]));
    if keep[1] {
        m.insert("esr".to_string(), sig(p[1]));
    }
    if keep[2] {
        m.insert("esl".to_string(), sig(p[2]));
    }
    let band = (z.f[idx[0]], z.f[*idx.last()?]);
    let mut how = format!("capacitor {}F", eng(p[0]));
    if keep[1] {
        how += &format!(", ESR {}Ω", eng(p[1]));
    }
    if keep[2] {
        how += &format!(", ESL {}H", eng(p[2]));
    }
    how += &format!(", impedance fit within {} ({} to {})", within(rms), engf(F_LO), engf(band.1));
    Some(Fit { ty: "cap", p: m, err: rms, max: mx, band, pins: vec![0, 1], how })
}

/// Inductor / ferrite bead: L, DCR, Cp, Rp (Z = (DCR + sL) || 1/(sCp) || Rp).
pub fn fit_ind(z: &ZSweep) -> Option<Fit> {
    let fmax = *z.f.last()?;
    let xover = reactance_zero(z, false);
    let hi = xover.map(|s| (2.0 * s).min(fmax)).unwrap_or(fmax);
    let idx = band_idx(z, F_LO, hi);
    if idx.len() < 6 {
        return None;
    }
    // L from the inductive low-frequency part, DCR from its real part
    let mut ls: Vec<f64> = idx.iter().take(24).filter(|&&k| z.z[k].arg() > 40f64.to_radians()).take(6).map(|&k| z.z[k].im / (2.0 * std::f64::consts::PI * z.f[k])).collect();
    let l0 = median(&mut ls).unwrap_or_else(|| {
        // resistive over the band: take the reactance at the top as the inductance
        let k = *idx.last().unwrap();
        (z.z[k].im.max(1e-3 * z.z[k].abs()) / (2.0 * std::f64::consts::PI * z.f[k])).max(1e-12)
    });
    let dcr0 = z.z[idx[0]].re.max(1e-5);
    let pk = idx.iter().cloned().max_by(|&a, &b| z.z[a].abs().partial_cmp(&z.z[b].abs()).unwrap_or(std::cmp::Ordering::Equal))?;
    let f_pk = z.f[pk];
    let cp0 = if f_pk < fmax * 0.8 { 1.0 / ((2.0 * std::f64::consts::PI * f_pk).powi(2) * l0) } else { 1e-14 };
    let rp0 = if f_pk < fmax * 0.8 { z.z[pk].abs() } else { 10.0 * z.z[pk].abs() };
    let model = |w: f64, p: &[f64]| z_ind(w, p[0], p[1], p[2], p[3]);
    let lo = ln_all(&[1e-12, 1e-6, 1e-16, 1e-1]);
    let hi_b = ln_all(&[10.0, 1e6, 1e-3, 1e12]);
    let starts: Vec<Vec<f64>> = [[1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 0.5, 0.3], [1.0, 1.0, 2.0, 3.0], [0.8, 2.0, 1.0, 10.0]]
        .iter()
        .map(|m| ln_all(&[(l0 * m[0]).clamp(1e-12, 10.0), (dcr0 * m[1]).clamp(1e-6, 1e6), (cp0 * m[2]).clamp(1e-16, 1e-3), (rp0 * m[3]).clamp(1e-1, 1e12)]))
        .collect();
    let (x, _) = fit_model(z, &idx, &model, &starts, &lo, &hi_b);
    let mut p: Vec<f64> = x.iter().map(|v| v.exp()).collect();
    let (rms, _) = band_error(z, &idx, &model, &p);
    let try_drop = |p: &mut Vec<f64>, k: usize, off: f64| {
        let mut q = p.clone();
        q[k] = off;
        let (r2, _) = band_error(z, &idx, &model, &q);
        if r2 <= rms * 1.03 + 0.005 {
            *p = q;
            true
        } else {
            false
        }
    };
    let mut keep = [true; 4];
    // Rp first (it caps the peak), then Cp, then DCR
    if try_drop(&mut p, 3, f64::INFINITY) {
        keep[3] = false;
    }
    if try_drop(&mut p, 2, 0.0) {
        keep[2] = false;
    }
    if try_drop(&mut p, 1, 0.0) {
        keep[1] = false;
    }
    let p = refine(z, &idx, &model, &p, &keep, &[0.0, 0.0, 0.0, f64::INFINITY], &lo, &hi_b);
    let (rms, mx) = band_error(z, &idx, &model, &p);
    let mut m = BTreeMap::new();
    m.insert("l".to_string(), sig(p[0]));
    if keep[1] {
        m.insert("dcr".to_string(), sig(p[1]));
    }
    if keep[2] {
        m.insert("cp".to_string(), sig(p[2]));
    }
    if keep[3] {
        m.insert("rp".to_string(), sig(p[3]));
    }
    let band = (z.f[idx[0]], z.f[*idx.last()?]);
    let mut how = format!("inductor {}H", eng(p[0]));
    if keep[1] {
        how += &format!(", DCR {}Ω", eng(p[1]));
    }
    if keep[2] {
        how += &format!(", Cp {}F", eng(p[2]));
    }
    if keep[3] {
        how += &format!(", Rp {}Ω", eng(p[3]));
    }
    how += &format!(", impedance fit within {} ({} to {})", within(rms), engf(F_LO), engf(band.1));
    Some(Fit { ty: "ind", p: m, err: rms, max: mx, band, pins: vec![0, 1], how })
}

/// Resistor: one value, the median |Z| over 100 Hz to 10 kHz, checked up to 1 MHz.
pub fn fit_res(z: &ZSweep) -> Option<Fit> {
    let idx = band_idx(z, F_LO, 1e6);
    if idx.len() < 6 {
        return None;
    }
    let r = median(&mut idx.iter().take(21).map(|&k| z.z[k].re.abs().max(1e-9)).collect())?;
    let model = |_w: f64, p: &[f64]| Cx::new(p[0], 0.0);
    let (rms, mx) = band_error(z, &idx, &model, &[r]);
    let band = (z.f[idx[0]], z.f[*idx.last()?]);
    let mut m = BTreeMap::new();
    m.insert("r".to_string(), sig(r));
    Some(Fit { ty: "res", p: m, err: rms, max: mx, band, pins: vec![0, 1], how: format!("resistor {}Ω, impedance fit within {} ({} to {})", eng(r), within(rms), engf(F_LO), engf(band.1)) })
}

/// The best passive equivalent of Z(f): the lowest error among the networks whose character matches. None when the
/// response is none of them well enough ([`MAX_Z_RMS`], [`MAX_Z_PEAK`]); the error of the best candidate is returned
/// either way for the statistics.
pub fn fit_passive(z: &ZSweep) -> (Option<Fit>, Option<f64>) {
    let mut cands: Vec<Fit> = vec![];
    cands.extend(fit_cap(z));
    cands.extend(fit_ind(z));
    cands.extend(fit_res(z));
    let best_err = cands.iter().map(|c| c.err).fold(None, |a: Option<f64>, e| Some(a.map_or(e, |a| a.min(e))));
    // the simplest part that is nearly as good wins; a capacitive low end (an ideal capacitor also fits an inductor with a huge
    // DCR and Cp = C) prefers the capacitor, an inductive or resistive one the inductor
    let cap_like = (0..z.f.len()).find(|&k| z.f[k] >= F_LO).is_some_and(|k| z.z[k].arg() < -60f64.to_radians());
    let rank = |t: &str| match (t, cap_like) {
        ("res", _) => 0,
        ("cap", true) | ("ind", false) => 1,
        _ => 2,
    };
    let mut pick: Option<Fit> = None;
    for c in cands {
        let better = match &pick {
            None => true,
            Some(b) => {
                if rank(c.ty) < rank(b.ty) {
                    c.err <= b.err + 0.02
                } else if rank(c.ty) > rank(b.ty) {
                    c.err + 0.02 < b.err
                } else {
                    c.err < b.err
                }
            }
        };
        if better {
            pick = Some(c);
        }
    }
    let ok = pick.filter(|f| f.err <= MAX_Z_RMS && f.max <= MAX_Z_PEAK);
    (ok, best_err)
}

// ------------------------------------------------------------------------------------------------------ diode fit

/// Measured DC characteristic of a two-terminal part: (V across pin0 - pin1, current into pin0).
#[derive(Clone, Debug, Default)]
pub struct Iv {
    pub v: Vec<f64>,
    pub i: Vec<f64>,
}

/// Current of a diode (IS, N, RS) at voltage `v` across the whole part (Newton on the junction voltage).
pub fn diode_i(v: f64, is: f64, n: f64, rs: f64) -> f64 {
    // v = n VT ln(i/is + 1) + i rs  ->  solve for i by bisection on ln i (robust over 30 decades)
    if v <= 0.0 {
        return 0.0;
    }
    let f = |i: f64| n * VT * (i / is + 1.0).ln() + i * rs - v;
    let (mut lo, mut hi) = (1e-30_f64, 1e4_f64);
    if f(hi) < 0.0 {
        return hi;
    }
    for _ in 0..120 {
        let mid = (lo * hi).sqrt();
        if f(mid) > 0.0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    (lo * hi).sqrt()
}

/// First |V| at which the current magnitude reaches `i_at` on one branch (points sorted by |V|).
fn v_at_current(br: &[(f64, f64)], i_at: f64) -> Option<f64> {
    let mut prev: Option<(f64, f64)> = None;
    for &(v, i) in br {
        if i >= i_at {
            return Some(match prev {
                Some((pv, pi)) if i > pi => {
                    // log-linear interpolation between the two sweep points
                    let t = (i_at.ln() - pi.max(1e-30).ln()) / (i.ln() - pi.max(1e-30).ln());
                    pv + t.clamp(0.0, 1.0) * (v - pv)
                }
                _ => v,
            });
        }
        prev = Some((v, i));
    }
    None
}

/// Split a sweep into its two branches as (|V|, |I|) sorted by |V|: positive voltages (current into pin0) and negative.
pub fn branches(iv: &Iv) -> (Vec<(f64, f64)>, Vec<(f64, f64)>) {
    let mut pos: Vec<(f64, f64)> = vec![];
    let mut neg: Vec<(f64, f64)> = vec![];
    for (&v, &i) in iv.v.iter().zip(&iv.i) {
        if v > 0.0 {
            pos.push((v, i.max(0.0)));
        } else if v < 0.0 {
            neg.push((-v, (-i).max(0.0)));
        }
    }
    pos.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    neg.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    (pos, neg)
}

/// `diode` fit to the conducting branch (|V|, I): IS, N, RS by least squares of V = a + b ln I + RS I over 10 uA to
/// 1 A, plus BV from the other branch where its current reaches 1 mA. `rev` is the opposite branch.
pub fn fit_diode(fwd: &[(f64, f64)], rev: &[(f64, f64)]) -> Option<Fit> {
    // monotone, positive currents in the fit window
    let mut pts: Vec<(f64, f64)> = vec![];
    let mut imax: f64 = 0.0;
    for &(v, i) in fwd {
        imax = imax.max(i);
        if i >= 1e-5 && i <= 1.0 && v > 0.0 && pts.last().map_or(true, |p| i > p.1 * 1.0001 && v > p.0) {
            pts.push((v, i));
        }
    }
    if pts.len() < 8 {
        return None;
    }
    // normal equations for [a, b, rs]; b and rs may be pinned (refit when out of range)
    let lsq = |fix_b: Option<f64>, fix_rs: Option<f64>| -> Option<(f64, f64, f64)> {
        // unknown vector over the free parameters, target V - fixed parts
        let mut idx = vec![0usize]; // a always free
        if fix_b.is_none() {
            idx.push(1);
        }
        if fix_rs.is_none() {
            idx.push(2);
        }
        let n = idx.len();
        let mut a = vec![vec![0.0; n]; n];
        let mut y = vec![0.0; n];
        for &(v, i) in &pts {
            let basis = [1.0, i.ln(), i];
            let mut t = v;
            if let Some(b) = fix_b {
                t -= b * i.ln();
            }
            if let Some(r) = fix_rs {
                t -= r * i;
            }
            for (p, &ip) in idx.iter().enumerate() {
                y[p] += basis[ip] * t;
                for (q, &iq) in idx.iter().enumerate() {
                    a[p][q] += basis[ip] * basis[iq];
                }
            }
        }
        let s = solve(&a, &y)?;
        let mut it = s.iter();
        let av = *it.next()?;
        let bv = match fix_b {
            Some(b) => b,
            None => *it.next()?,
        };
        let rv = match fix_rs {
            Some(r) => r,
            None => *it.next()?,
        };
        Some((av, bv, rv))
    };
    let (mut a, mut b, mut rs) = lsq(None, None)?;
    if rs < 0.0 {
        let r = lsq(None, Some(0.0))?;
        a = r.0;
        b = r.1;
        rs = 0.0;
    }
    let nmin = 0.9 * VT;
    let nmax = 8.0 * VT;
    if b < nmin || b > nmax {
        let bb = b.clamp(nmin, nmax);
        let r = lsq(Some(bb), None)?;
        a = r.0;
        b = bb;
        rs = r.2.max(0.0);
        if r.2 < 0.0 {
            a = lsq(Some(bb), Some(0.0))?.0;
        }
    }
    let n = b / VT;
    let is = (-a / b).exp().clamp(1e-30, 1e-3);
    // error in the window the part is used in: 1 mA to 100 mA, else what the sweep reached
    let (w_lo, w_hi) = if imax >= 1e-3 { (1e-3, 0.1_f64.min(imax)) } else { (1e-5, imax.max(2e-5)) };
    let mut worst: f64 = 0.0;
    let mut cnt = 0;
    for &(v, i) in fwd {
        if i >= w_lo && i <= w_hi {
            let im = diode_i(v, is, n, rs);
            worst = worst.max((im / i - 1.0).abs());
            cnt += 1;
        }
    }
    if cnt < 3 {
        return None;
    }
    let mut m = BTreeMap::new();
    m.insert("is".to_string(), sig(is));
    m.insert("n".to_string(), sig(n));
    if rs > 1e-4 {
        m.insert("rs".to_string(), sig(rs));
    }
    let mut how = format!("diode IS {}A, N {:.2}", eng(is), n);
    if rs > 1e-4 {
        how += &format!(", RS {}Ω", eng(rs));
    }
    // breakdown: reverse current reaches 1 mA below 1500 V
    if let Some(bv) = v_at_current(rev, 1e-3) {
        if bv >= 1.0 {
            m.insert("bv".to_string(), sig(bv));
            how += &format!(", BV {}V", eng(bv));
        }
    }
    how += &format!(", forward current fit within {} ({}A to {}A)", within(worst), eng(w_lo), eng(w_hi));
    Some(Fit { ty: "diode", p: m, err: worst, max: worst, band: (w_lo, w_hi), pins: vec![0, 1], how })
}

/// `mov` (varistor, bidirectional TVS): i = 1 mA sign(v) (|v| / v1ma)^alpha. `v1ma` is the mean of the voltages that pass
/// 1 mA either way, `alpha` the slope of ln I against ln V through the voltages at 0.1, 0.3, 1, 3, 10, 30 and 50 mA on both
/// branches (the engine takes 2 to 100; the sweep steps are coarser than a TVS's knee, so the voltages are interpolated). The
/// error is the worst relative VOLTAGE error at those currents: a clamp is judged by where it clamps, and a steep part is
/// off by a few percent of voltage where a current error would be 100s of percent. The core resistance `r_bulk` stays at the
/// engine's default: the sweep stops at 50 mA, where it does not matter yet.
pub fn fit_mov(pos: &[(f64, f64)], neg: &[(f64, f64)]) -> Option<Fit> {
    let v1 = 0.5 * (v_at_current(pos, 1e-3)? + v_at_current(neg, 1e-3)?);
    if v1 < 1.5 {
        return None;
    }
    const CURRENTS: [f64; 7] = [1e-4, 3e-4, 1e-3, 3e-3, 1e-2, 3e-2, 5e-2];
    let mut pts: Vec<(f64, f64)> = vec![]; // (i, v)
    for br in [pos, neg] {
        for &i in &CURRENTS {
            if let Some(v) = v_at_current(br, i) {
                pts.push((i, v));
            }
        }
    }
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for &(i, v) in &pts {
        let (x, y) = ((v / v1).ln(), (i / 1e-3).ln());
        sxy += x * y;
        sxx += x * x;
    }
    if pts.len() < 8 || sxx <= 1e-12 {
        return None;
    }
    let alpha = (sxy / sxx).clamp(2.0, 100.0);
    let worst = pts.iter().map(|&(i, v)| (v1 * (i / 1e-3).powf(1.0 / alpha) / v - 1.0).abs()).fold(0.0_f64, f64::max);
    let mut m = BTreeMap::new();
    m.insert("v1ma".to_string(), sig(v1));
    m.insert("alpha".to_string(), sig(alpha));
    let how = format!("varistor / bidirectional clamp V1mA {}V, alpha {:.0}, voltage fit within {} (0.1 mA to 50 mA)", eng(v1), alpha, within(worst));
    Some(Fit { ty: "mov", p: m, err: worst, max: worst, band: (1e-4, 5e-2), pins: vec![0, 1], how })
}

// ------------------------------------------------------------------------------------------------------ formatting

/// 4 significant digits.
fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

/// 3 significant digits with an SI prefix and no unit ("4.7 µ").
fn eng(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x} ");
    }
    let pre = ["f", "p", "n", "µ", "m", "", "k", "M", "G", "T"];
    let mut e = ((x.abs().log10() / 3.0).floor() as i32).clamp(-5, 4);
    let mut v = x / 10f64.powi(3 * e);
    if v.abs() >= 999.5 && e < 4 {
        e += 1;
        v = x / 10f64.powi(3 * e);
    }
    let s = if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    format!("{s} {}", pre[(e + 5) as usize])
}

/// Frequency as "100 Hz" / "2.5 MHz".
fn engf(f: f64) -> String {
    format!("{}Hz", eng(f))
}

/// "within 3 %" / "within 1 %" (an error under 1 % reads as 1 %).
fn within(e: f64) -> String {
    format!("{:.0} %", (e * 100.0).ceil().max(1.0))
}

// ------------------------------------------------------------------------------------------------------ jobs and results

/// One catalog entry to fit (a JSON line to a worker).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EquivJob {
    pub id: String,
    pub mpn: String,
    pub kind: String,
    pub path: PathBuf,
    pub line: usize,
    #[serde(default)]
    pub native_only: bool,
    /// "" = two-terminal part (this module); "multi" | "mos" | "logic" | "nport" = multi-pin part (equiv_multi.rs)
    #[serde(default)]
    pub mode: String,
}

/// Result for one entry: a fit (`status: "fit"`) or the reason there is none (`"rejected"`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EquivOut {
    pub id: String,
    pub mpn: String,
    pub kind: String,
    pub status: String,
    /// cap | ind | res | diode, or the family of a rejected entry when known
    #[serde(default)]
    pub family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equiv: Option<Value>,
    /// The live-view record of a `.model` card fit: a `model-params` record (`class: "approx"`) the live view applies
    /// to a placed part (a `.model` part gets its values from `model-params`, not from a `model-equiv` record). `None`
    /// for the two-terminal and multi-pin families, whose record is `equiv`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default)]
    pub err: f64,
    #[serde(default)]
    pub max: f64,
    #[serde(default)]
    pub band: (f64, f64),
    #[serde(default)]
    pub how: String,
    /// The full text of a datasheet-built record: rows, limits, residuals and pin maps. The live view does not show
    /// it; `how` is the short sentence a user reads.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Short reason class for the statistics, then the sentence.
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub ms: u64,
    /// Error limit the family keeps `err` within (`err <= limit`; a table fit that must match exactly has 0, and so
    /// has a record with no numeric limit).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub limit: f64,
    /// The fit is a real candidate but misses its limit: the automatic run keeps the best of these and flags it;
    /// `models equiv` ignores it and tries the next family.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub over_limit: bool,
    /// A stand-in built from datasheet values for a Cadence-encrypted model (its vendor file was never opened): the
    /// coverage report counts it as live and flags it "built from datasheet"; only an encrypted model without such a
    /// record is counted `encrypted`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub built_from_datasheet: bool,
    /// The live class when it differs from the class the record type gives (a nominal cap / ind built from the maker's
    /// part-number code is `functional`). Used by the coverage report and the automatic run when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default)]
    pub dead: bool,
    /// No worker ran the job (none could start, or it exited before taking the job): the result says nothing about the
    /// entry. It never replaces a stored result and is not stored (the next run tries again).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_verdict: bool,
}

fn is_zero_f64(x: &f64) -> bool {
    *x == 0.0
}

impl EquivOut {
    pub(crate) fn rejected(job: &EquivJob, class: &str, reason: impl Into<String>) -> EquivOut {
        EquivOut { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), status: "rejected".into(), reason: format!("{class}: {}", reason.into()), ..Default::default() }
    }
    fn not_run(job: &EquivJob, reason: impl Into<String>) -> EquivOut {
        EquivOut { no_verdict: true, ..EquivOut::rejected(job, "no-run", reason) }
    }
    fn fitted(job: &EquivJob, f: Fit) -> EquivOut {
        let mut equiv = Map::new();
        equiv.insert("type".into(), json!(f.ty));
        equiv.insert("p".into(), json!(f.p));
        if f.pins != [0, 1] {
            equiv.insert("pins".into(), json!(f.pins));
        }
        EquivOut {
            id: job.id.clone(),
            mpn: job.mpn.clone(),
            kind: job.kind.clone(),
            status: "fit".into(),
            family: f.ty.into(),
            equiv: Some(Value::Object(equiv)),
            err: sig(f.err),
            max: sig(f.max),
            band: (sig(f.band.0), sig(f.band.1)),
            // the limit each two-terminal family keeps its fit within (a fit beyond it is never returned)
            limit: match f.ty {
                "mov" => MAX_V_ERR,
                "diode" => MAX_I_ERR,
                _ => MAX_Z_RMS,
            },
            how: f.how,
            ..Default::default()
        }
    }
    /// The record stored in `model-equiv/<kind>.json`.
    pub fn record(&self) -> Value {
        let mut v = json!({ "equiv": self.equiv, "err": self.err, "max": self.max, "band": [self.band.0, self.band.1], "how": self.how });
        if !self.detail.is_empty() {
            v["detail"] = json!(self.detail);
        }
        if self.limit > 0.0 {
            v["limit"] = json!(self.limit);
        }
        // a family verdict that can include a figure the record does not keep (e.g. the live step budget): the
        // stored record must carry it, so a reader of the catalog judges the record as the family did
        if self.over_limit {
            v["over_limit"] = json!(true);
        }
        if self.built_from_datasheet {
            v["built_from_datasheet"] = json!(true);
        }
        if let Some(c) = &self.class {
            v["class"] = json!(c);
        }
        v
    }
}

/// A fit made across the two signal pins of a subckt with N.C. pins: its pin map in the subckt's own pin numbers.
fn with_signal_pins(mut o: EquivOut, sig: &[usize], n: usize) -> EquivOut {
    if sig == [0, 1] && n == 2 {
        return o;
    }
    if let Some(Value::Object(e)) = o.equiv.as_mut() {
        let own: Vec<usize> = e.get("pins").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64().map(|x| x as usize)).collect()).unwrap_or_else(|| vec![0, 1]);
        e.insert("pins".into(), json!(own.iter().map(|&i| sig[i]).collect::<Vec<_>>()));
    }
    o
}

/// The `U` card a deck line starts: (instance name, primitive kind lowercase), None for any other line.
fn u_card(l: &str) -> Option<(String, String)> {
    let mut t = l.split(|c: char| c.is_whitespace() || c == '(').filter(|x| !x.is_empty());
    let (name, kind) = (t.next()?, t.next()?);
    if !name.starts_with(['u', 'U']) {
        return None;
    }
    Some((name.to_string(), kind.to_ascii_lowercase()))
}

/// A deck with PSpice tri-state primitives (`U1 BUF3A(4) ...`, `INV3`, `AO3`) or a `PINDLY` card with a `TRISTATE:`
/// section (74ALS258, 74LS353). ngspice's own emulation of them in `ltpsa` mode ignores the enable (74AC125: the output
/// stays driven and its truth table reads B0 instead of high impedance; 74ALS258: a disabled output reads 0), while the
/// converter's XSPICE primitives follow it. The live-view benches run only the converted text for such a deck when it
/// converts cleanly. Every other digital deck keeps the raw text first: the flip-flop and counter benches read the raw
/// text of parts whose converted text they cannot follow (74F193, 74HC597, and a PINDLY without a TRISTATE section).
fn tristate_deck(deck: &Deck) -> bool {
    let tri_u = |l: &str| {
        let Some((_, k)) = u_card(l) else { return false };
        let k = k.strip_suffix('a').unwrap_or(&k);
        matches!(k, "buf3" | "inv3" | "and3" | "nand3" | "or3" | "nor3" | "xor3" | "nxor3" | "ao3" | "oa3" | "aoi3" | "oai3")
    };
    if deck.lines.iter().any(|l| tri_u(l)) {
        return true;
    }
    // A PINDLY card and its sections are one logical line: the card's continuation lines are joined, so `TRISTATE:` sits
    // in the same line as the `U... PINDLY(...)` card (`BOOLEAN: ... TRISTATE: ENABLE LO=GBAR ...`).
    let pindly_tri = |l: &str| {
        let Some((_, k)) = u_card(l) else { return false };
        k == "pindly" && l.to_ascii_uppercase().split(|c: char| c.is_whitespace() || c == '(' || c == ')').any(|t| t == "TRISTATE:")
    };
    if deck.lines.iter().any(|l| pindly_tri(l)) {
        return true;
    }
    // a deck that keeps the sections as their own lines (a converted or re-wrapped deck): they follow the PINDLY card up
    // to the next card of the same subcircuit
    for (i, l) in deck.lines.iter().enumerate() {
        if !u_card(l).is_some_and(|(_, k)| k == "pindly") {
            continue;
        }
        for body in &deck.lines[i + 1..] {
            let u = body.trim().to_ascii_uppercase();
            if u.starts_with('.') || u_card(body).is_some() {
                break;
            }
            if u.starts_with("TRISTATE:") {
                return true;
            }
        }
    }
    false
}

// ------------------------------------------------------------------------------------------------------ worker (ngspice)

/// One bench rig: the vendor deck and the mode it runs in.
struct Rig<'a> {
    deck: &'a Deck,
    mode: Mode,
    model: String,
    timeout: Duration,
    dead: bool,
    series: bool,
    /// see [`EquivWorker::no_clamp`]
    no_clamp: bool,
    /// the node of each subckt pin on the XDUT line: "a" and "0" for the two terminals, its own node for a pin named N.C.
    /// (tied to ground through 1 TOhm: an unconnected pin inside the vendor model would leave the node floating)
    xnodes: Vec<String>,
    /// bench lines every run carries (the temperature source of a thermal model's pins)
    extra: Vec<String>,
}

/// A pin a vendor symbol marks as not connected ("N.C.", "NC", "NC2", "N/C"): no terminal of the part.
pub fn nc_pin(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    n == "n/c" || n.strip_prefix("n.c.").or_else(|| n.strip_prefix("nc")).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))
}

/// The subckt pins that are terminals of the part (every pin not named N.C.), by index.
pub fn signal_pins(pins: &[String]) -> Vec<usize> {
    (0..pins.len()).filter(|&i| !nc_pin(&pins[i])).collect()
}

impl Rig<'_> {
    fn run(&mut self, title: &str, src: &str, ana: &str) -> Result<ng::Plot, NgFail> {
        let mut last: Option<NgFail> = None;
        // plain options first; a convergence failure gets one more try with the graded relaxations
        for opts in [".options reltol=1e-3 itl1=500 itl2=200".to_string(), ".options reltol=1e-3 abstol=1e-10 vntol=1e-5 gmin=1e-10 rshunt=1e12 itl1=1000 itl2=500 method=gear".to_string()] {
            let mut lines = vec![opts];
            lines.extend(src.lines().map(|l| l.to_string()));
            lines.extend(self.extra.iter().cloned());
            for n in self.xnodes.iter().filter(|n| n.starts_with("nc")) {
                lines.push(format!("R{n} {n} 0 1e12"));
            }
            lines.extend(dut_lines(self.deck, &self.xnodes, &self.model));
            lines.push(ana.to_string());
            let a = assemble(self.deck, title, &lines);
            match ng::run(&a.lines, self.mode, self.timeout) {
                Ok(p) => return Ok(p),
                Err(mut f) => {
                    if f.fatal {
                        self.dead = true;
                    }
                    let retry = f.kind == "run" && !f.fatal;
                    f.message = format!("{title}: {}", f.message);
                    last = Some(f);
                    if !retry {
                        break;
                    }
                }
            }
        }
        Err(last.unwrap())
    }

    /// DC sweep of V1 across the part: (V, current into pin 0). With `series`, 1 mOhm sits between the source and the part
    /// (ideal inductors and links would otherwise be a voltage source across a short: a singular matrix).
    fn dc(&mut self, start: f64, stop: f64, step: f64) -> Result<Iv, NgFail> {
        let src = if self.series { "V1 s 0 DC 0
RSER s a 1m" } else { "V1 a 0 DC 0" };
        let p = self.run("equiv dc", src, &format!(".dc V1 {} {} {}", fmt_num(start), fmt_num(stop), fmt_num(step)))?;
        let i = p.get("i(v1)").ok_or_else(|| NgFail { kind: "run", message: "no i(v1) in the DC sweep".into(), deck_line: None, lines: vec![], fatal: false })?;
        Ok(Iv { v: p.x.clone(), i: i.iter().map(|x| -x).collect() })
    }

    /// Z(f) = 1 / (-I(V1)) for a 1 V AC source (less the 1 mOhm of the series resistor when the DC probe needed one).
    fn ac(&mut self) -> Result<ZSweep, NgFail> {
        let src = if self.series { "V1 s 0 DC 0 AC 1
RSER s a 1m" } else { "V1 a 0 DC 0 AC 1" };
        let p = self.run("equiv ac", src, &format!(".ac dec {AC_PPD} {} {}", fmt_num(AC_F1), fmt_num(AC_F2)))?;
        let i = p.cget("i(v1)").ok_or_else(|| NgFail { kind: "run", message: "no i(v1) in the AC sweep".into(), deck_line: None, lines: vec![], fatal: false })?;
        let rs = if self.series { 1e-3 } else { 0.0 };
        let z = i.iter().map(|&(re, im)| Cx::new(-re, -im).inv().add(Cx::new(-rs, 0.0))).collect();
        Ok(ZSweep { f: p.x.clone(), z })
    }
}

impl Rig<'_> {
    /// Saturation of a fitted inductor from a current ramp (0.8.1): a current source ramps the part from 0 to `imax` in 200 us and
    /// L(i) = (v - i DCR) / (di/dt), the small-signal inductance at each current. A first ramp to 100 A looks for saturation (the
    /// vendor models of Wuerth, TDK and Coilcraft stay flat); where L has fallen to half (else to 80 %) a second ramp to three times
    /// that current gives the curve: ten points [[A, L(i) / L0]] for the engine's `lisat` (flux = integral, exact energy). None for a
    /// part that does not saturate up to 100 A, or when the ramp does not run (the part then stays linear, as before).
    fn lisat(&mut self, l: f64, dcr: f64) -> Option<Vec<[f64; 2]>> {
        const T: f64 = 200e-6;
        if !(l > 0.0 && l.is_finite()) {
            return None;
        }
        let mut ramp = |rig: &mut Rig<'_>, imax: f64| -> Option<Vec<(f64, f64)>> {
            let src = format!("I1 0 a PWL(0 0 {} {})", fmt_num(T), fmt_num(imax));
            let t = rig.timeout;
            rig.timeout = Duration::from_secs(8);
            let p = rig.run("equiv bias", &src, &format!(".tran {} {}", fmt_num(T / 500.0), fmt_num(T)));
            rig.timeout = t;
            let p = p.ok()?;
            let v = p.get("v(a)")?;
            let slope = imax / T;
            let pts: Vec<(f64, f64)> = p.x.iter().zip(v).map(|(&t, &v)| (t * slope, (v - t * slope * dcr) / slope)).filter(|(i, l)| *i >= 0.02 * imax && l.is_finite()).collect();
            (pts.len() >= 20).then_some(pts)
        };
        let ratio_at = |pts: &[(f64, f64)], i: f64, width: f64| -> f64 {
            let near: Vec<f64> = pts.iter().filter(|(x, _)| (x - i).abs() <= width).map(|(_, y)| y / l).collect();
            if near.is_empty() {
                let k = pts.iter().min_by(|a, b| (a.0 - i).abs().partial_cmp(&(b.0 - i).abs()).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
                k.1 / l
            } else {
                near.iter().sum::<f64>() / near.len() as f64
            }
        };
        let first = ramp(self, 100.0)?;
        let min = first.iter().map(|p| p.1 / l).fold(f64::INFINITY, f64::min);
        if min >= 0.9 {
            return None;
        }
        let cross = |lvl: f64| first.iter().find(|p| p.1 / l < lvl).map(|p| p.0);
        let i_ref = cross(0.5).or_else(|| cross(0.8)).or_else(|| cross(0.9))?;
        let imax = (3.0 * i_ref).min(100.0);
        let pts = if (imax - 100.0).abs() < 1e-9 { first } else { ramp(self, imax)? };
        let mut out: Vec<[f64; 2]> = vec![[0.0, 1.0]];
        let mut last = 1.0_f64;
        for k in 1..=10 {
            let i = imax * k as f64 / 10.0;
            // never rising: the model's noise at the start of the ramp must not make the curve rise
            let r = ratio_at(&pts, i, imax / 40.0).clamp(1e-3, 1.0).min(last);
            last = r;
            out.push([sig(i), sig(r)]);
        }
        Some(out)
    }
}

/// How a DC probe at +-1 V classifies the part.
#[derive(Debug, PartialEq)]
enum Dc {
    /// Below 1 uA at 1 V: capacitor-like, or a clamp that only conducts at higher voltage.
    Open,
    /// Current proportional to voltage through the origin.
    Linear,
    Nonlinear,
}

/// Capacitance above which a part with a nonlinear DC curve is still a capacitor.
const BIG_C: f64 = 20e-9;

/// C from the median of -1 / (w Im Z) over 500 Hz to 5 kHz, where the part is capacitive (None when it is not).
fn low_frequency_c(z: &ZSweep) -> Option<f64> {
    let mut cs: Vec<f64> = (0..z.f.len()).filter(|&k| z.f[k] >= 500.0 && z.f[k] <= 5e3 && z.z[k].im < 0.0 && z.z[k].arg() < -60f64.to_radians()).map(|k| -1.0 / (2.0 * std::f64::consts::PI * z.f[k] * z.z[k].im)).collect();
    median(&mut cs)
}

fn classify_dc(iv: &Iv) -> Dc {
    let imax = iv.i.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    if imax < 1e-6 {
        return Dc::Open;
    }
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (&v, &i) in iv.v.iter().zip(&iv.i) {
        sxy += v * i;
        sxx += v * v;
    }
    let g = sxy / sxx.max(1e-300);
    let worst = iv.v.iter().zip(&iv.i).map(|(&v, &i)| (i - g * v).abs()).fold(0.0_f64, f64::max);
    if worst <= 0.03 * imax {
        Dc::Linear
    } else {
        Dc::Nonlinear
    }
}

/// Sweep segments (start, stop, step) of one branch of the I-V curve; the next one runs while the current stays low.
const SEGMENTS: [(f64, f64, f64); 4] = [(0.0, 6.0, 0.02), (6.0, 60.0, 0.3), (60.0, 600.0, 3.0), (600.0, 1500.0, 9.0)];

pub struct EquivWorker {
    lib: Option<(PathBuf, Library)>,
    pub search: Vec<PathBuf>,
    pub timeout: Duration,
    /// Leave the converter of a switching regulator out: its vendor run timed out twice. The part is not live then.
    pub no_converter: bool,
    /// Largest difference in the converter; [`crate::equiv_multi::switcher::LIMIT`] in every run, a test sets its own.
    pub converter_limit: f64,
    /// Try a linear regulator in its circuit before the families: the sweeps between its pins ran out of time before.
    pub circuit_first: bool,
    /// Leave that circuit out: the vendor model stopped or ran out of time in it.
    pub no_circuit: bool,
    /// Leave the clamp bench out: the vendor model has no operating point under its current drive (a spark gap that
    /// switches between two states). The voltage-driven benches and the part's own network measure it.
    pub no_clamp: bool,
    pub dead: bool,
    /// `mode: "caps"`: the stored live record of the job's part
    pub live: Option<crate::equiv_multi::caps::Live>,
    /// The vendor figures the simple fit of the job's part missed: a two-terminal fit is judged on them too.
    pub figures: Option<crate::ic::discrete::Figures>,
}

impl EquivWorker {
    pub fn new(search: Vec<PathBuf>) -> EquivWorker {
        // BSPICE_EQUIV_BENCH_TIMEOUT=<seconds>: the per-bench ngspice limit (the driver sets it from `--timeout`; a
        // converted A-device shift register takes more than the 10 s fallback for its 70-slot run)
        let bench = std::env::var("BSPICE_EQUIV_BENCH_TIMEOUT").ok().and_then(|s| s.parse::<u64>().ok()).map_or(10, |n| n.clamp(5, 120));
        EquivWorker { lib: None, search, timeout: Duration::from_secs(bench), no_converter: false, converter_limit: crate::equiv_multi::switcher::LIMIT, circuit_first: false, no_circuit: false, no_clamp: false, dead: false, live: None, figures: None }
    }

    pub fn run(&mut self, job: &EquivJob) -> EquivOut {
        let t0 = Instant::now();
        let mut o = self.run_inner(job);
        o.ms = t0.elapsed().as_millis() as u64;
        o.dead = self.dead;
        o
    }

    fn run_inner(&mut self, job: &EquivJob) -> EquivOut {
        let path = job.path.clone();
        if !path.is_file() {
            return EquivOut::rejected(job, "no-file", format!("{} does not exist", path.display()));
        }
        let (p, mut lib) = match self.lib.take() {
            Some((p, l)) if p == path => (p, l),
            _ => {
                let mut l = Library::with_search(self.search.clone());
                l.load_file(&path);
                (path.clone(), l)
            }
        };
        let o = self.run_lib(job, &mut lib, &path);
        self.lib = Some((p, lib));
        o
    }

    fn run_lib(&mut self, job: &EquivJob, lib: &mut Library, path: &PathBuf) -> EquivOut {
        let Some(fid) = lib.file_index(path).or(if lib.files.is_empty() { None } else { Some(0) }) else {
            return EquivOut::rejected(job, "no-file", "cannot read the model file");
        };
        if lib.files[fid].encrypted.is_some() {
            return EquivOut::rejected(job, "encrypted", "the vendor file is encrypted");
        }
        let def = lib.at_line(fid, job.line).or_else(|| lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt));
        let Some(DefRef::Subckt(si)) = def else {
            return EquivOut::rejected(job, "no-def", format!("no .subckt {} at line {}", job.mpn, job.line));
        };
        let (name, pins) = (lib.subckts[si].name.clone(), lib.subckts[si].pins.clone());
        // a two-terminal part may carry pins its symbol marks N.C. (Diotec's BAT54, BAS40, BAS70, BAS21: `A N.C. K`)
        let sig = signal_pins(&pins);
        // one pin: a part between its pin and the circuit ground inside the model
        let one_pin = pins.len() == 1;
        if job.mode.is_empty() && sig.len() != 2 && !one_pin {
            return EquivOut::rejected(job, "not-2-pin", format!("{} has {} pins", name, pins.len()));
        }
        if !job.mode.is_empty() && !(3..=64).contains(&pins.len()) {
            return EquivOut::rejected(job, "pin-count", format!("{} has {} pins (3 to 64 are handled)", name, pins.len()));
        }
        let deck = crate::deck::closure_full(lib, DefRef::Subckt(si));
        let lib: &Library = lib;
        if deck.encrypted.is_some() {
            return EquivOut::rejected(job, "encrypted", "the model body is encrypted");
        }
        if let Some((m, _, _)) = deck.missing.first() {
            return EquivOut::rejected(job, "missing", format!("`{m}` is used but defined nowhere"));
        }
        let dialect = lib.files[fid].features.dialect().to_string();
        let conv = convert(lib, &deck, &dialect);
        // the converter gives an inner pull resistor its default rails and drops the rail the outer part passes to it
        // (`X1 A VCC2 VTT PULLDOWN_50`, a load to -2 V): the measured voltage would be another part's
        if one_pin && conv.rules.keys().any(|r| r.contains("passed explicitly->dropped")) {
            return EquivOut::rejected(job, "rail", "the converted text ties the load to another rail than the vendor text");
        }
        let mut modes: Vec<Mode> = vec![];
        // a deck with tri-state primitives runs its converted text only: ngspice's own PSpice emulation ignores the enable
        let native = conv.unsupported().is_none();
        let raw_runs = !job.native_only && conv.required().is_none();
        // ngspice's own reading of a PSpice PULLUP / PULLDN has no resistance; the converted text has the I/O model's
        let pull = |l: &String| u_card(l).is_some_and(|(_, k)| k == "pullup" || k == "pulldn");
        let raw_skipped = raw_runs && native && (tristate_deck(&deck) || (job.mode.is_empty() && deck.lines.iter().any(pull)));
        if raw_runs && !raw_skipped {
            modes.push(Mode::Ltpsa);
        }
        if native {
            modes.push(Mode::Native);
        }
        if raw_skipped && job.mode == "multi" {
            if let Some(o) = self.raw_register(job, &deck, &name, &pins) {
                return o;
            }
        }
        if modes.is_empty() {
            return EquivOut::rejected(job, "no-run", "neither the raw text nor the converted deck is usable");
        }
        let mut why = String::new();
        for mode in modes {
            let (d, model) = match mode {
                Mode::Ltpsa => (&deck, name.clone()),
                Mode::Native => (&conv.deck, conv.native_name(&name).to_string()),
            };
            let r = if job.mode.is_empty() {
                let xnodes = (0..pins.len()).map(|i| if i == sig[0] { "a".to_string() } else if Some(&i) == sig.get(1) { "0".to_string() } else { format!("nc{i}") }).collect();
                let mut rig = Rig { deck: d, mode, model: model.clone(), timeout: self.timeout, dead: false, series: false, no_clamp: self.no_clamp, xnodes, extra: vec![] };
                let mut r = if one_pin { terminals::measure_one_pin(job, &mut rig) } else { measure(job, &mut rig).map(|o| with_signal_pins(o, &sig, pins.len())) };
                self.dead |= rig.dead;
                // a two-terminal part the passive / diode fits rejected, or whose fit misses the figures of its class: the
                // vendor's own network of engine primitives (a valve, a behavioural two-terminal, an RC network):
                // `equiv_multi/network.rs`
                let missed = r.as_ref().is_ok_and(|o| o.status == "fit" && self.figures.as_ref().zip(o.equiv.as_ref()).is_some_and(|(f, e)| f.misses(e).is_some()));
                if (missed || r.as_ref().is_ok_and(|o| o.status != "fit")) && !self.dead {
                    let mut why2 = None;
                    match crate::equiv_multi::network::try_two_terminal(job, d, mode, &model, self.timeout, &mut self.dead, &mut why2) {
                        Ok(Some(o)) if !missed || !o.over_limit => r = Ok(o),
                        Ok(Some(_)) => {}
                        Ok(None) => {
                            if let (Ok(o), Some(w)) = (r.as_mut(), why2) {
                                o.reason = format!("{}; {w}", o.reason);
                            }
                        }
                        Err(_) => {}
                    }
                }
                r
            } else {
                let mut rig = crate::equiv_multi::PinRig { deck: d, mode, model: model.clone(), nodes: vec!["0".into(); pins.len()], timeout: self.timeout, dead: false, params: vec![], gentle: false };
                // `mode: "nport"` is the N-port-only retry after a family killed the worker: the generic loading model
                // is measured on the fresh worker instead of running the same families again (they would fail again).
                let r = if let (Some(live), "caps") = (&self.live, job.mode.as_str()) {
                    crate::equiv_multi::caps::measure_caps(job, &mut rig, &pins, live)
                } else if job.mode == "nport" {
                    crate::equiv_multi::nport_fallback(job, &mut rig, &pins, Some("the family benches failed on this model; the generic N-port is measured instead".into()))
                } else {
                    crate::equiv_multi::measure(job, &mut rig, &pins)
                };
                self.dead |= rig.dead;
                r
            };
            match r {
                Ok(o) => return o,
                Err(f) => {
                    // a two-terminal part whose first bench failed: the network family can still run it as the vendor's
                    // own network (a model the passive probe cannot even bias, e.g. one with a series source)
                    if job.mode.is_empty() && !self.dead {
                        let mut why2 = None;
                        if let Ok(Some(o)) = crate::equiv_multi::network::try_two_terminal(job, d, mode, &model, self.timeout, &mut self.dead, &mut why2) {
                            return o;
                        }
                    }
                    why = format!("{} ({:?}): {}", f.kind, mode, f.message);
                    if self.dead {
                        break;
                    }
                }
            }
        }
        EquivOut::rejected(job, "no-run", why)
    }
}

// ------------------------------------------------------------------------------------------------------ clamp bench

/// Currents of the clamp bench, both signs: 0.1 mA to 50 mA, the band `fit_mov` judges (and the currents an engine
/// varistor is fitted on). A varistor / bidirectional TVS is a voltage clamp: below its knee the vendor model's
/// behavioral clamp has no DC solution under a +-1 V voltage source (the clamped sense voltage still drives the clamp
/// far above 1 V), so the voltage-driven probe hangs or the converted expression walks into a log overflow. The clamp is
/// measured from a current drive instead: force a current, read the clamp voltage.
const CLAMP_CURRENTS: [f64; 7] = [1e-4, 3e-4, 1e-3, 3e-3, 1e-2, 3e-2, 5e-2];
/// Shunt across the part in the current bench: a capacitor or a reverse diode then still has a finite DC operating
/// point. At 1 mA and 1 kV it takes 1 uA; its current is subtracted, so the part really sees the bench current.
const CLAMP_SHUNT: f64 = 1e9;
/// Clamp voltage band the current look accepts at 1 mA: below it the part is a diode or a resistor, above it a
/// capacitor or a high-value resistor.
const CLAMP_MIN_V: f64 = 1.5;
const CLAMP_MAX_V: f64 = 1500.0;

/// The current that reaches the part when `i` amps are forced into pin 0 through [`CLAMP_SHUNT`].
fn clamp_part_current(i: f64, v: f64) -> f64 {
    i - v / CLAMP_SHUNT
}

/// The source and the analysis of one current-driven operating point (a 1 GOhm shunt across the part).
fn clamp_netlist(i: f64) -> (String, String) {
    (format!("I1 0 a DC {}\nRSHUNT a 0 {}", fmt_num(i), fmt_num(CLAMP_SHUNT)), ".op".into())
}

/// Is `v` the voltage of a clamp at 1 mA? A diode or a resistor is below the band, a capacitor or a high-value resistor
/// above it.
fn clamp_look_ok(v: f64) -> bool {
    (CLAMP_MIN_V..=CLAMP_MAX_V).contains(&v.abs())
}

/// A clamp fit from current-driven points `(v, i)` (voltage across the part, current into pin 0; both signs).
/// Both branches must reach 1 mA between [`CLAMP_MIN_V`] and [`CLAMP_MAX_V`]; the two must be alike (a symmetric clamp,
/// not a diode); and the `mov` fit must stay within [`MAX_V_ERR`]. Anything else returns None: the caller then runs
/// the voltage-driven bench unchanged.
fn clamp_fit(points: &[(f64, f64)]) -> Option<Fit> {
    let mut pos: Vec<(f64, f64)> = vec![];
    let mut neg: Vec<(f64, f64)> = vec![];
    for &(v, i) in points {
        if v > 0.0 && i > 0.0 {
            pos.push((v, i));
        } else if v < 0.0 && i < 0.0 {
            neg.push((-v, -i));
        }
    }
    pos.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    neg.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let reach = |b: &[(f64, f64)]| v_at_current(b, 1e-3);
    let (a, b) = match (reach(&pos), reach(&neg)) {
        (Some(a), Some(b)) => (a, b),
        _ => return None,
    };
    // a symmetric clamp (the shorter reach is not much shorter): both sides above a diode drop and within the band
    if !(a.min(b) > CLAMP_MIN_V && a.max(b) <= CLAMP_MAX_V && a.max(b) < 2.0 * a.min(b)) {
        return None;
    }
    let f = fit_mov(&pos, &neg)?;
    if f.err <= MAX_V_ERR {
        Some(f)
    } else {
        None
    }
}

impl Rig<'_> {
    /// Current-drive operating point: `i` amps into pin 0, through the 1 GOhm shunt. Returns (voltage across the part,
    /// current into pin 0 after the shunt current is removed).
    fn clamp_point(&mut self, i: f64) -> Result<(f64, f64), NgFail> {
        let (src, ana) = clamp_netlist(i);
        let p = self.run("equiv clamp", &src, &ana)?;
        let v = p.get("v(a)").and_then(|v| v.first().copied()).ok_or_else(|| NgFail { kind: "run", message: "no v(a) in the clamp operating point".into(), deck_line: None, lines: vec![], fatal: false })?;
        Ok((v, clamp_part_current(i, v)))
    }

    /// Small-signal capacitance at zero bias from a current-driven AC sweep (1 A into pin 0, shunted): the voltage drive
    /// at 0 V has no DC solution for a clamp, so [`zero_bias_c`] cannot measure it. Median of Im(Y) / w over 200 kHz to
    /// 2 MHz (None outside 0.1 pF to 1 uF).
    fn clamp_c(&mut self) -> Option<f64> {
        let src = format!("I1 0 a DC 0 AC 1\nRSHUNT a 0 {}", fmt_num(CLAMP_SHUNT));
        let p = self.run("equiv clamp ac", &src, &format!(".ac dec {AC_PPD} {} {}", fmt_num(AC_F1), fmt_num(AC_F2))).ok()?;
        let z = p.cget("v(a)")?;
        let mut cs: Vec<f64> = p.x.iter().zip(z).filter(|(f, _)| (2e5..=2e6).contains(*f)).map(|(f, &(re, im))| Cx::new(re, im).inv().im / (2.0 * std::f64::consts::PI * f)).collect();
        median(&mut cs).filter(|c| *c >= 1e-13 && *c <= 1e-6)
    }
}

/// Measure a varistor / bidirectional clamp from a current drive. None when the part is not a symmetric clamp or its
/// fit misses [`MAX_V_ERR`]: the voltage-driven bench then runs as before. A dead worker propagates as Err.
fn clamp_bench(rig: &mut Rig) -> Result<Option<Fit>, NgFail> {
    let t = rig.timeout;
    // one operating point per current: a few seconds is plenty, and a timeout costs the worker its ngspice
    rig.timeout = Duration::from_secs(4);
    let out = (|| -> Result<Option<Fit>, NgFail> {
        // quick look at +1 mA: the only clamp candidate; a diode, resistor, capacitor or inductor is below the band or
        // above it
        let (v, ip) = match rig.clamp_point(1e-3) {
            Ok(x) => x,
            Err(f) if f.kind == "run" && !f.fatal => return Ok(None),
            Err(f) => return Err(f),
        };
        if !clamp_look_ok(v) {
            return Ok(None);
        }
        let mut pts: Vec<(f64, f64)> = vec![(v, ip)];
        for &c in CLAMP_CURRENTS.iter() {
            for s in [1.0_f64, -1.0] {
                if s > 0.0 && c == 1e-3 {
                    continue; // the quick look measured it
                }
                let i = s * c;
                let (v, ip) = match rig.clamp_point(i) {
                    Ok(x) => x,
                    Err(f) if f.kind == "run" && !f.fatal => return Ok(None),
                    Err(f) => return Err(f),
                };
                if !v.is_finite() || !ip.is_finite() || v * ip <= 0.0 {
                    return Ok(None);
                }
                pts.push((v, ip));
            }
        }
        Ok(clamp_fit(&pts))
    })();
    rig.timeout = t;
    out
}

/// Measure the part in `rig` and fit it. Err only when ngspice cannot run the first bench.
fn measure(job: &EquivJob, rig: &mut Rig) -> Result<EquivOut, NgFail> {
    // a varistor / bidirectional clamp is measured from a current drive: below its knee the vendor model's behavioral
    // clamp has no DC solution under a +-1 V voltage source, so the voltage-driven probe below hangs or walks into a
    // log overflow. A part that is not a symmetric clamp goes on to the voltage-driven bench unchanged.
    let clamp = if rig.no_clamp { None } else { clamp_bench(rig)? };
    if let Some(f) = clamp {
        let mut o = EquivOut::fitted(job, f);
        if let Some(c) = rig.clamp_c() {
            if let Some(Value::Object(eq)) = o.equiv.as_mut() {
                if let Some(Value::Object(pm)) = eq.get_mut("p") {
                    pm.insert("c".into(), json!(sig(c)));
                }
            }
        }
        return Ok(o);
    }
    // the first look is a 41-point DC sweep: a model that needs more than a few seconds for it is not worth the wait,
    // and a timeout costs the worker its ngspice
    let t = rig.timeout;
    rig.timeout = Duration::from_secs(4);
    let mut probe = rig.dc(-1.0, 1.0, 0.05);
    if probe.as_ref().is_err_and(|f| f.kind == "run" && !f.fatal) {
        // an ideal inductor or link across the source: the same look through 1 mOhm
        rig.series = true;
        probe = rig.dc(-1.0, 1.0, 0.05);
    }
    rig.timeout = t;
    let probe = probe?;
    let mut class = classify_dc(&probe);
    if class == Dc::Open {
        // a clamp (varistor, TVS) conducts only above a few volts: look wider before calling it a capacitor
        // (a short time limit: a varistor model that does not converge up there is not worth waiting for)
        let t = rig.timeout;
        rig.timeout = Duration::from_secs(3);
        let wide = rig.dc(-1500.0, 1500.0, 15.0);
        rig.timeout = t;
        match wide {
            // current of 1 mA or more somewhere: a clamp, unless it is only a large leakage (an electrolytic with 1 Mohm in
            // parallel passes 1 mA at 1000 V) that stays proportional to the voltage
            Ok(w) if w.i.iter().any(|x| x.abs() >= 1e-3) => class = if classify_dc(&w) == Dc::Linear { Dc::Linear } else { Dc::Nonlinear },
            Ok(_) => {}
            // no convergence up there (MLCC models with a DC-bias term): a capacitor fits; a hang (SIOV varistors) stays rejected
            Err(f) if f.kind == "run" && !f.fatal => {}
            Err(f) => return Err(NgFail { message: format!("high-voltage look (+-1500 V): {}", f.message), ..f }),
        }
    }
    match class {
        Dc::Open | Dc::Linear => {
            let z = rig.ac()?;
            if z.f.len() < 20 {
                return Ok(EquivOut::rejected(job, "no-run", "the AC sweep returned too few points"));
            }
            if z.z.iter().any(|c| !c.re.is_finite() || !c.im.is_finite() || c.abs() == 0.0) {
                return Ok(EquivOut::rejected(job, "z-no-match", "the part draws no AC current (or an exact short) at some frequency"));
            }
            let (fit, best) = fit_passive(&z);
            Ok(match fit {
                Some(f) => {
                    // an inductor: look for saturation (the live view otherwise keeps a linear inductor of a saturating model)
                    let ind = (f.ty == "ind").then(|| (f.p.get("l").copied().unwrap_or(0.0), f.p.get("dcr").copied().unwrap_or(0.0)));
                    let mut o = EquivOut::fitted(job, f);
                    if let Some((l, dcr)) = ind {
                        if let Some(pts) = rig.lisat(l, dcr) {
                            if let Some(Value::Object(eq)) = o.equiv.as_mut() {
                                if let Some(Value::Object(pm)) = eq.get_mut("p") {
                                    pm.insert("lisat".into(), json!(pts));
                                }
                            }
                            let half = pts.iter().find(|q| q[1] <= 0.5).map(|q| q[0]);
                            o.how += &match half {
                                Some(i) => format!(", saturation from a current ramp (L falls to 50 % at {} A)", fmt_num(i)),
                                None => format!(", saturation from a current ramp (L is {:.0} % at {} A)", pts.last().map(|q| q[1] * 100.0).unwrap_or(100.0), fmt_num(pts.last().map(|q| q[0]).unwrap_or(0.0))),
                            };
                        }
                    }
                    o
                }
                None => {
                    let mut o = EquivOut::rejected(job, "z-no-match", format!("no capacitor, inductor or resistor matches |Z| (best RMS error {:.0} %)", best.unwrap_or(f64::NAN) * 100.0));
                    o.err = best.map(sig).unwrap_or(0.0);
                    o
                }
            })
        }
        Dc::Nonlinear => {
            // a big capacitance with a nonlinear leakage (polarised tantalum / niobium-oxide / electrolytic models conduct one
            // way at 1 V) is a capacitor first: its leakage diode would drop the 100 uF
            if let Ok(z) = rig.ac() {
                if z.z.iter().all(|c| c.re.is_finite() && c.im.is_finite() && c.abs() > 0.0) && low_frequency_c(&z).is_some_and(|c| c >= BIG_C) {
                    if let (Some(mut f), _) = fit_passive(&z) {
                        if f.ty == "cap" {
                            f.how += ", its nonlinear DC leakage is not modelled";
                            return Ok(EquivOut::fitted(job, f));
                        }
                    }
                }
            }
            let iv = iv_curve(rig)?;
            let (pos, neg) = branches(&iv);
            let reach = |b: &[(f64, f64)]| v_at_current(b, 1e-3);
            let (vp, vn) = (reach(&pos), reach(&neg));
            let (fwd, rev, flipped) = match (vp, vn) {
                (None, None) => return Ok(EquivOut::rejected(job, "no-conduction", "no 1 mA at any voltage up to 1500 V")),
                (Some(_), None) => (&pos, &neg, false),
                (None, Some(_)) => (&neg, &pos, true),
                (Some(a), Some(b)) => {
                    // both ways: the shorter reach is the forward side, unless the two are alike (a symmetric clamp, not a diode)
                    if a.max(b) < 2.0 * a.min(b) && a.min(b) > 1.5 {
                        return Ok(match fit_mov(&pos, &neg) {
                            Some(mut f) if f.err <= MAX_V_ERR => {
                                f.p.insert("c".into(), sig(zero_bias_c(rig).unwrap_or(0.0)));
                                EquivOut::fitted(job, f)
                            }
                            Some(f) => {
                                let mut o = EquivOut::rejected(job, "bidirectional", format!("a symmetric clamp (1 mA at +{a:.1} V and -{b:.1} V). The best varistor is off by {:.0} % in voltage between 0.1 mA and 50 mA", f.err * 100.0));
                                o.family = "mov".into();
                                o.err = sig(f.err);
                                o
                            }
                            None => EquivOut::rejected(job, "bidirectional", format!("conducts 1 mA at +{a:.1} V and -{b:.1} V: a symmetric clamp whose slope could not be fitted")),
                        });
                    }
                    if a <= b {
                        (&pos, &neg, false)
                    } else {
                        (&neg, &pos, true)
                    }
                }
            };
            let Some(mut f) = fit_diode(fwd, rev) else {
                return Ok(EquivOut::rejected(job, "diode-no-fit", "too few points between 10 uA and 1 A to fit IS, N and RS"));
            };
            if flipped {
                f.pins = vec![1, 0];
            }
            // zero-bias capacitance at 1 MHz
            if let Some(c) = zero_bias_c(rig) {
                f.p.insert("cj0".into(), sig(c));
                f.how += &format!(", CJ0 {}F at zero bias", eng(c));
            }
            if f.err > MAX_I_ERR {
                let mut o = EquivOut::rejected(job, "diode-no-fit", format!("the best diode is off by {:.0} % in current between 1 mA and 100 mA", f.err * 100.0));
                o.family = "diode".into();
                o.err = sig(f.err);
                return Ok(o);
            }
            Ok(EquivOut::fitted(job, f))
        }
    }
}

/// Small-signal capacitance at zero bias, the median of Im(Y) / w over 200 kHz to 2 MHz (None outside 0.1 pF to 1 uF).
fn zero_bias_c(rig: &mut Rig) -> Option<f64> {
    let z = rig.ac().ok()?;
    let mut cs: Vec<f64> = (0..z.f.len()).filter(|&k| z.f[k] >= 2e5 && z.f[k] <= 2e6).map(|k| z.z[k].inv().im / (2.0 * std::f64::consts::PI * z.f[k])).collect();
    median(&mut cs).filter(|c| *c >= 1e-13 && *c <= 1e-6)
}

/// The two branches of the I-V curve, each in segments until 50 mA flows (or 1500 V is reached).
fn iv_curve(rig: &mut Rig) -> Result<Iv, NgFail> {
    let mut out = Iv::default();
    for sign in [1.0, -1.0] {
        let mut imax: f64 = 0.0;
        for (k, &(a, b, step)) in SEGMENTS.iter().enumerate() {
            let r = rig.dc(sign * a, sign * b, sign * step);
            let iv = match r {
                Ok(iv) => iv,
                // a later segment that does not converge (a model that fails at 100s of volts) keeps what was measured
                Err(f) if k > 0 => {
                    let _ = f;
                    break;
                }
                Err(f) => return Err(f),
            };
            for (&v, &i) in iv.v.iter().zip(&iv.i) {
                imax = imax.max(i.abs());
                out.v.push(v);
                out.i.push(i);
            }
            if imax >= 0.05 {
                break;
            }
        }
    }
    Ok(out)
}

/// What measuring one multi-pin job through the family registry gave: the fit within its limit, the fits that missed
/// their limit (kept for the automatic run), the generic N-port fallback when no family fit, and the reasons.
/// Used by `bspice models generic`; `models equiv` keeps its own driver (`measure`).
#[derive(Clone, Debug, Default)]
pub struct MultiRun {
    /// The first fit within its limit.
    pub chosen: Option<EquivOut>,
    /// Fits that are real candidates but miss their limit, in family order.
    pub over: Vec<EquivOut>,
    /// The generic N-port (placeholder) record when no family fit within its limit and the N-port ran.
    pub nport: Option<EquivOut>,
    /// The last reason a family or the N-port gave.
    pub why: Option<String>,
    /// Set when neither a family nor the N-port could run: the rejection record (reason class `no-run` and the message).
    pub rejected: Option<EquivOut>,
    pub dead: bool,
    /// The family whose own bench left ngspice dead (a retry leaves it out so the families after it get their turn).
    pub failed_family: Option<String>,
}

impl EquivWorker {
    /// Measure one multi-pin job through the family registry, keeping the over-limit candidates (`models generic`).
    /// The job's `mode` is `multi` (or `nport` for the N-port-only retry); `native_only` runs the converted text only.
    pub fn run_multi(&mut self, job: &EquivJob, skip: &[String]) -> MultiRun {
        let path = job.path.clone();
        if !path.is_file() {
            let mut r = MultiRun::default();
            r.rejected = Some(EquivOut::rejected(job, "no-file", format!("{} does not exist", path.display())));
            r.dead = self.dead;
            return r;
        }
        let (p, mut lib) = match self.lib.take() {
            Some((p, l)) if p == path => (p, l),
            _ => {
                let mut l = Library::with_search(self.search.clone());
                l.load_file(&path);
                (path.clone(), l)
            }
        };
        let mut r = self.run_multi_lib(job, &mut lib, &path, skip);
        self.lib = Some((p, lib));
        r.dead = self.dead;
        r
    }

    /// The verdict on the pins an op-amp or comparator fit leaves open ([`crate::equiv_multi::openpins`]). None for a record of another kind
    /// and for one that connects every pin.
    pub fn open_pins(&mut self, job: &EquivJob, equiv: Option<&Value>, params: Option<&Value>) -> Option<crate::equiv_multi::openpins::Verdict> {
        use crate::equiv_multi::openpins;
        let path = job.path.clone();
        let (p, mut lib) = match self.lib.take() {
            Some((p, l)) if p == path => (p, l),
            _ => {
                let mut l = Library::with_search(self.search.clone());
                l.load_file(&path);
                (path.clone(), l)
            }
        };
        let r = (|| {
            let fid = lib.file_index(&path).or(if lib.files.is_empty() { None } else { Some(0) })?;
            let Some(DefRef::Subckt(si)) = lib.at_line(fid, job.line).or_else(|| lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt)) else { return None };
            let (name, pins) = (lib.subckts[si].name.clone(), lib.subckts[si].pins.clone());
            let f = openpins::fitted(equiv, params, pins.len()).filter(|f| !f.open.is_empty())?;
            let labels = crate::ic::pin_labels(&crate::ic::header_comments_at(&path, job.line), &pins);
            let deck = crate::deck::closure_full(&mut lib, DefRef::Subckt(si));
            let conv = convert(&lib, &deck, lib.files[fid].features.dialect());
            let mut decks = vec![];
            if !job.native_only && conv.required().is_none() {
                decks.push((&deck, Mode::Ltpsa, name.clone()));
            }
            if conv.unsupported().is_none() {
                decks.push((&conv.deck, Mode::Native, conv.native_name(&name).to_string()));
            }
            // the supply of the fit first
            let own = params.and_then(|p| p["at"]["vs"].as_f64()).map(|v| (v, -v));
            let supplies: Vec<(f64, f64)> = own.into_iter().chain([(5.0, -5.0), (15.0, -15.0), (2.5, -2.5), (5.0, 0.0), (1.5, -1.5)]).collect();
            let mut does = None;
            for (d, mode, model) in decks {
                if self.dead || does.is_some() {
                    break;
                }
                let mut rig = crate::equiv_multi::PinRig { deck: d, mode, model, nodes: vec!["0".into(); pins.len()], timeout: self.timeout, dead: false, params: vec![], gentle: false };
                does = openpins::moved(&mut rig, &f, &supplies).ok().flatten();
                self.dead |= rig.dead;
            }
            Some(openpins::judge(does.as_deref(), &f, &pins, &labels))
        })();
        self.lib = Some((p, lib));
        r
    }

    /// A register whose tri-state outputs make the other benches use the converted text: the raw text first, register
    /// families only. It proves the register in about a second, where the converted text can run into the time limit.
    fn raw_register(&mut self, job: &EquivJob, deck: &Deck, name: &str, pins: &[String]) -> Option<EquivOut> {
        let mut rig = crate::equiv_multi::PinRig { deck, mode: Mode::Ltpsa, model: name.to_string(), nodes: vec!["0".into(); pins.len()], timeout: self.timeout, dead: false, params: vec![], gentle: false };
        let r = crate::equiv_multi::try_registers(job, &mut rig, pins);
        self.dead |= rig.dead;
        r.ok().flatten()
    }

    fn run_multi_lib(&mut self, job: &EquivJob, lib: &mut Library, path: &PathBuf, skip: &[String]) -> MultiRun {
        let mut out = MultiRun::default();
        let Some(fid) = lib.file_index(path).or(if lib.files.is_empty() { None } else { Some(0) }) else {
            out.rejected = Some(EquivOut::rejected(job, "no-file", "cannot read the model file"));
            return out;
        };
        if lib.files[fid].encrypted.is_some() {
            out.rejected = Some(EquivOut::rejected(job, "encrypted", "the vendor file is encrypted"));
            return out;
        }
        let def = lib.at_line(fid, job.line).or_else(|| lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt));
        let Some(DefRef::Subckt(si)) = def else {
            out.rejected = Some(EquivOut::rejected(job, "no-def", format!("no .subckt {} at line {}", job.mpn, job.line)));
            return out;
        };
        let (name, pins) = (lib.subckts[si].name.clone(), lib.subckts[si].pins.clone());
        // an inverter or buffer without supply pins has two (`in out`, the ground inside the model)
        let gate = pins.len() == 2 && crate::equiv_multi::gate_of(&job.mpn, &pins).is_some();
        if !(3..=64).contains(&pins.len()) && !gate {
            out.rejected = Some(EquivOut::rejected(job, "pin-count", format!("{} has {} pins (3 to 64 are handled)", name, pins.len())));
            return out;
        }
        let deck = crate::deck::closure_full(lib, DefRef::Subckt(si));
        let lib: &Library = lib;
        if deck.encrypted.is_some() {
            out.rejected = Some(EquivOut::rejected(job, "encrypted", "the model body is encrypted"));
            return out;
        }
        if let Some((m, _, _)) = deck.missing.first() {
            out.rejected = Some(EquivOut::rejected(job, "missing", format!("`{m}` is used but defined nowhere")));
            return out;
        }
        let dialect = lib.files[fid].features.dialect().to_string();
        let conv = convert(lib, &deck, &dialect);
        let mut modes: Vec<Mode> = vec![];
        // a deck with tri-state primitives runs its converted text only: ngspice's own PSpice emulation ignores the enable
        let native = conv.unsupported().is_none();
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
            eprintln!(
                "equiv {}: native {native}, unsupported {:?}, required {:?}, tristate_deck {}, modes after:",
                job.mpn,
                conv.unsupported().map(|d| d.message.clone()),
                conv.required(),
                tristate_deck(&deck)
            );
        }
        let raw_runs = !job.native_only && conv.required().is_none();
        let raw_skipped = raw_runs && native && tristate_deck(&deck);
        if raw_runs && !raw_skipped {
            modes.push(Mode::Ltpsa);
        }
        if native {
            modes.push(Mode::Native);
        }
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
            eprintln!("equiv {}: modes {:?}", job.mpn, modes);
        }
        // (the network-only retry starts at the network: a family's bench stopped ngspice before)
        if raw_skipped && job.mode != "nport" && !job.mode.starts_with("network") {
            if let Some(o) = self.raw_register(job, &deck, &name, &pins) {
                out.chosen = Some(o);
                return out;
            }
        }
        if modes.is_empty() {
            out.rejected = Some(EquivOut::rejected(job, "no-run", "neither the raw text nor the converted deck is usable"));
            return out;
        }
        // a switching regulator is proven in a converter, a half-bridge driver in a half bridge and a linear regulator in
        // its circuit; `converter` keeps what that circuit said
        use crate::equiv_multi::proof::{circuit_of, noted, Circuit};
        let need = circuit_of(&job.kind, &job.mpn, &pins);
        let mut converter: Option<String> = None;
        let alone = job.mode == "nport" || job.mode.starts_with("network");
        if need == Some(Circuit::Converter) && !alone && !self.no_converter {
            let conv_deck = native.then(|| (&conv.deck, conv.native_name(&name)));
            match crate::equiv_multi::switcher::try_switcher(job, (&deck, &name), conv_deck, &pins, self.timeout, self.converter_limit, &mut self.dead, &mut converter) {
                Ok(Some(o)) => {
                    out.chosen = Some(o);
                    return out;
                }
                Ok(None) => {}
                Err(f) => {
                    out.rejected = Some(EquivOut::rejected(job, "no-run", format!("converter: {}", f.message)));
                    return out;
                }
            }
        }
        let timeout = self.timeout;
        // a linear regulator or a half-bridge driver no family fits runs in its circuit; before the families once their
        // sweeps ran out of time
        let in_circuit = |dead: &mut bool, why: &mut Option<String>, out: &mut MultiRun| {
            let conv_deck = native.then(|| (&conv.deck, conv.native_name(&name)));
            let (r, circuit) = if crate::equiv_multi::driver::nets_of(&pins).is_some() {
                (crate::equiv_multi::driver::try_driver(job, (&deck, &name), conv_deck, &pins, timeout, dead, why), "driver")
            } else {
                (crate::equiv_multi::linear::try_linear(job, (&deck, &name), conv_deck, &pins, timeout, dead, why), "regulator")
            };
            match r {
                Ok(o) => out.chosen = o,
                Err(f) => out.rejected = Some(EquivOut::rejected(job, "no-run", format!("{circuit} circuit: {}", f.message))),
            }
            out.chosen.is_some() || out.rejected.is_some()
        };
        let mut circuit = alone || self.no_circuit || need == Some(Circuit::Converter) || (need.is_some() && job.mode == "blocks");
        // without the converter the part is not live, and the network alone is no proof of a part with a circuit
        let nport_only = job.mode == "nport" || need == Some(Circuit::Converter) || (need.is_some() && alone);
        // the reason a part keeps names the circuit first, then what the families said
        let reason = |w: Option<String>, c: &Option<String>| match (w, c.clone().or_else(|| need.map(Circuit::not_compared))) {
            (Some(w), Some(c)) => Some(format!("{c}. {w}")),
            (w, c) => c.or(w),
        };
        if self.circuit_first && !circuit {
            circuit = true;
            if in_circuit(&mut self.dead, &mut converter, &mut out) {
                return out;
            }
        }
        let mut why = String::new();
        for mode in modes {
            let (d, model) = match mode {
                Mode::Ltpsa => (&deck, name.clone()),
                Mode::Native => (&conv.deck, conv.native_name(&name).to_string()),
            };
            let mut rig = crate::equiv_multi::PinRig { deck: d, mode, model, nodes: vec!["0".into(); pins.len()], timeout: self.timeout, dead: false, params: vec![], gentle: false };
            // `mode: "nport"` is the N-port-only retry: no family is tried, the generic loading record is measured
            // and `mode: "blocks"` the retry of a part whose network check stopped ngspice: every family but the network
            // and a part with a circuit of its kind is not live by the network's pin check
            let trial = match job.mode.as_str() {
                _ if nport_only => Ok(crate::equiv_multi::FamilyTrial::default()),
                "blocks" => crate::equiv_multi::try_blocks(job, &mut rig, &pins, skip),
                "network" | crate::equiv_multi::network::GROUND_MODE | crate::equiv_multi::network::SUPPLIED_MODE | crate::equiv_multi::network::HUNG_MODE => crate::equiv_multi::try_network_only(job, &mut rig, &pins),
                _ if need.is_some() => crate::equiv_multi::try_own_families(job, &mut rig, &pins, skip),
                _ => crate::equiv_multi::try_families(job, &mut rig, &pins, skip),
            };
            self.dead |= rig.dead;
            match trial {
                Ok(mut t) => {
                    // PSpice `U` gates are elements the network reads only in the converted text, where each is an
                    // XSPICE gate with the same function, delay and thresholds (74AC800, 74F37, CD4056B). The same for a raw text
                    // the network cannot read or run (an optocoupler's BV=0 card, A4N25)
                    let unread = t.why.as_deref().is_some_and(|w| w.starts_with("network-run:") || w.starts_with("network:"));
                    if t.chosen.is_none() && need.is_none() && mode == Mode::Ltpsa && native && !matches!(job.mode.as_str(), "nport" | "blocks") && (unread || deck.lines.iter().any(|l| u_card(l).is_some())) {
                        let mut on = crate::equiv_multi::PinRig {
                            deck: &conv.deck,
                            mode: Mode::Native,
                            model: conv.native_name(&name).to_string(),
                            nodes: vec!["0".into(); pins.len()],
                            timeout: self.timeout,
                            dead: false,
                            params: vec![],
                            gentle: false,
                        };
                        let r = crate::equiv_multi::try_network_only(job, &mut on, &pins);
                        self.dead |= on.dead;
                        match r {
                            Ok(n) => {
                                t.chosen = n.chosen;
                                t.over.extend(n.over);
                                t.why = n.why.or(t.why);
                            }
                            Err(f) => {
                                t.why = Some(format!("{} (Native): {}", f.kind, f.message));
                                if self.dead {
                                    out.over = t.over;
                                    out.why = t.why.clone();
                                    out.rejected = Some(EquivOut::rejected(job, "no-run", t.why.unwrap_or_default()));
                                    return out;
                                }
                            }
                        }
                    }
                    if let Some(o) = t.chosen {
                        // a block of the part's own family gives way to the vendor's network, once that passes the circuit
                        if need.is_some() && !circuit && !self.dead {
                            in_circuit(&mut self.dead, &mut converter, &mut out);
                            out.rejected = None;
                        }
                        out.chosen = Some(out.chosen.take().unwrap_or_else(|| noted(&job.kind, &pins, o)));
                        out.over = t.over;
                        out.why = t.why;
                        return out;
                    }
                    if !circuit && !self.dead {
                        circuit = true;
                        if in_circuit(&mut self.dead, &mut converter, &mut out) {
                            out.over = t.over;
                            return out;
                        }
                    }
                    t.why = reason(t.why, &converter);
                    // the generic N-port is the fallback of every family
                    match crate::equiv_multi::nport_fallback(job, &mut rig, &pins, t.why.clone()) {
                        Ok(o) => {
                            out.nport = Some(o);
                            out.over = t.over;
                            out.why = t.why;
                            return out;
                        }
                        Err(f) => {
                            if out.over.is_empty() {
                                out.over = t.over;
                                out.why = t.why;
                            }
                            why = format!("{} ({:?}): {}", f.kind, mode, f.message);
                            if self.dead {
                                break;
                            }
                        }
                    }
                }
                Err(f) => {
                    // try_families names the family that ended the stage ("opamp: ..."): the retry leaves it out
                    if out.failed_family.is_none() {
                        out.failed_family = f.message.split(':').next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s.len() <= 16);
                    }
                    why = format!("{} ({:?}): {}", f.kind, mode, f.message);
                    if self.dead {
                        break;
                    }
                }
            }
        }
        if !circuit && !self.dead && in_circuit(&mut self.dead, &mut converter, &mut out) {
            return out;
        }
        out.rejected = Some(EquivOut::rejected(job, "no-run", reason(Some(why), &converter).unwrap_or_default()));
        out
    }
}

pub fn worker_main(search: Vec<PathBuf>) -> i32 {
    use std::io::{BufRead, Write};
    let mut w = EquivWorker::new(search);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let o = match serde_json::from_str::<EquivJob>(&line) {
            Ok(job) => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.run(&job))) {
                Ok(o) => o,
                // a bug in the fit must cost one entry, not the worker (and the library it holds)
                Err(_) => EquivOut::rejected(&job, "panic", "the fit panicked on this model"),
            },
            Err(e) => EquivOut { status: "rejected".into(), reason: format!("bad-job: {e}"), ..Default::default() },
        };
        let _ = writeln!(out, "@@{}", serde_json::to_string(&o).unwrap_or_default());
        let _ = out.flush();
        if w.dead {
            return 3;
        }
    }
    0
}

// ------------------------------------------------------------------------------------------------------ driver

/// Entries to fit: two-pin subcircuits that run (`st` w / c), are not encrypted and have no live-view fit in model-params.
pub fn select(cat: &Catalog, kinds: &[String], only: Option<&std::collections::HashSet<String>>) -> Result<Vec<(Entry, PathBuf)>, String> {
    select_pins(cat, kinds, only, false)
}

/// [`select`], or with `multi` the subcircuits of three or more pins that the live engine does not already cover by pin
/// names (`auto_equiv`: gate drivers, optocouplers, thyristors, fixed regulators, current-sense amplifiers).
pub fn select_pins(cat: &Catalog, kinds: &[String], only: Option<&std::collections::HashSet<String>>, multi: bool) -> Result<Vec<(Entry, PathBuf)>, String> {
    let mut have: std::collections::HashSet<String> = Default::default();
    for kind in cat.kinds() {
        for (id, v) in crate::pool::load_shards(&cat.dir.join("model-params"), &kind) {
            if v.get("class").and_then(|c| c.as_str()) != Some("accurate-only") && v.get("type").and_then(|t| t.as_str()).is_some_and(|t| !t.is_empty()) {
                have.insert(id);
            }
        }
    }
    let mut out = vec![];
    for kind in kinds {
        // the shard files again, for the validation state `st` that Entry does not carry
        let mut st: std::collections::HashMap<String, String> = Default::default();
        for f in cat.files.get(kind).into_iter().flatten() {
            if let Ok(t) = std::fs::read_to_string(cat.dir.join(f)) {
                if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&t) {
                    for e in a {
                        if let (Some(id), Some(s)) = (e.get("id").and_then(|v| v.as_str()), e.get("st").and_then(|v| v.as_str())) {
                            st.insert(id.to_string(), s.to_string());
                        }
                    }
                }
            }
        }
        for e in cat.entries(kind)? {
            if !e.is_subckt() || e.encrypted || have.contains(&e.id) {
                continue;
            }
            // a part with two terminals and N.C. pins is a two-terminal part (HX4-13: Diotec's BAT54 `A N.C. K` went to the
            // multi-pin path and became a generic N-port that does not conduct)
            let two = signal_pins(&e.pins).len() == 2;
            if multi {
                if two || !(3..=64).contains(&e.pins.len()) || crate::equiv_multi::engine_covers(&e.mpn, &e.pins) {
                    continue;
                }
            } else if !two {
                continue;
            }
            if !matches!(st.get(&e.id).map(|s| s.as_str()), Some("w") | Some("c")) {
                continue;
            }
            if only.is_some_and(|s| !s.contains(&e.id)) {
                continue;
            }
            if let Some(p) = cat.path_of(&e) {
                out.push((e, p));
            }
        }
    }
    Ok(out)
}

fn percentile(v: &mut Vec<f64>, q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[((v.len() - 1) as f64 * q).round() as usize]
}

/// Counts and error percentiles per family and per rejection class, as the JSON written to `_stats.json`.
pub fn stats(outs: &[EquivOut]) -> Value {
    let mut fam: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut rej: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_kind: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for o in outs {
        let k = by_kind.entry(o.kind.clone()).or_default();
        if o.status == "fit" {
            fam.entry(o.family.clone()).or_default().push(o.err);
            k.0 += 1;
        } else {
            *rej.entry(o.reason.split(':').next().unwrap_or("").to_string()).or_default() += 1;
            k.1 += 1;
        }
    }
    let ms_of = |pred: &dyn Fn(&EquivOut) -> bool| {
        let v: Vec<f64> = outs.iter().filter(|o| pred(o)).map(|o| o.ms as f64).collect();
        sig(v.iter().sum::<f64>() / v.len().max(1) as f64)
    };
    let fams: Map<String, Value> = fam
        .iter_mut()
        .map(|(f, v)| {
            let n = v.len();
            let m = v.iter().sum::<f64>() / n.max(1) as f64;
            (f.clone(), json!({ "count": n, "mean": sig(m), "ms_mean": ms_of(&|o| o.status == "fit" && o.family == *f), "p50": sig(percentile(v, 0.5)), "p90": sig(percentile(v, 0.9)), "p99": sig(percentile(v, 0.99)), "max": sig(percentile(v, 1.0)) }))
        })
        .collect();
    json!({ "total": outs.len(), "ms_mean_fit": ms_of(&|o| o.status == "fit"), "ms_mean_rejected": ms_of(&|o| o.status != "fit"), "fit": outs.iter().filter(|o| o.status == "fit").count(), "families": fams, "rejected": rej, "kinds": by_kind.iter().map(|(k, (a, b))| (k.clone(), json!({ "fit": a, "rejected": b }))).collect::<Map<String, Value>>() })
}

/// Write `<out>/<kind>[-n].json` (fits), `_rejected.json` and `_stats.json`.
pub fn write_outputs(out: &Path, outs: &BTreeMap<String, EquivOut>) -> std::io::Result<()> {
    std::fs::create_dir_all(out)?;
    let mut by_kind: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    let mut rejected: BTreeMap<String, Value> = BTreeMap::new();
    for (id, o) in outs {
        if o.status == "fit" {
            by_kind.entry(o.kind.clone()).or_default().insert(id.clone(), o.record());
        } else {
            rejected.insert(id.clone(), json!({ "mpn": o.mpn, "kind": o.kind, "reason": o.reason, "err": o.err, "family": o.family }));
        }
    }
    let stamp = {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        s.to_string()
    };
    let mut index: Map<String, Value> = Map::new();
    for (kind, models) in &by_kind {
        let mut h = Map::new();
        h.insert("about".into(), json!("Live-view equivalents of two-terminal vendor subcircuits per catalog id: {equiv: {type, variant?, p, pins?}, err, max, band, how}. bspice models equiv; see docs/MODELS.md."));
        h.insert("kind".into(), json!(kind));
        h.insert("generated".into(), json!(stamp));
        h.insert("count".into(), json!(models.len()));
        let names = crate::pool::write_shards(out, kind, models, h)?;
        index.insert(kind.clone(), json!(names.len()));
    }
    // which kinds have equivalents (the UI looks a part up by id alone and loads exactly these)
    std::fs::write(out.join("index.json"), serde_json::to_string(&json!({ "kinds": index, "generated": stamp, "count": by_kind.values().map(|m| m.len()).sum::<usize>() }))?)?;
    std::fs::write(out.join("_rejected.json"), serde_json::to_string(&json!({ "rejected": rejected }))?)?;
    let all: Vec<EquivOut> = outs.values().cloned().collect();
    std::fs::write(out.join("_stats.json"), serde_json::to_string_pretty(&stats(&all))?)?;
    Ok(())
}

/// Previous results in `out` (resume): fits from the kind shards, rejections from `_rejected.json`. A file that cannot
/// be read is skipped: for readers. A run that writes `out` again uses [`try_load_previous`].
pub fn load_previous(out: &Path) -> BTreeMap<String, EquivOut> {
    previous(out, false).unwrap_or_default()
}

/// [`load_previous`] for a run that writes `out` again: a kind shard or `_rejected.json` that cannot be read is an
/// error naming it. Skipped, its records were dropped by the write (which removes the old shards).
pub fn try_load_previous(out: &Path) -> Result<BTreeMap<String, EquivOut>, String> {
    previous(out, true)
}

fn previous(out: &Path, strict: bool) -> Result<BTreeMap<String, EquivOut>, String> {
    let mut m = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(out) else { return Ok(m) };
    let mut kinds: std::collections::BTreeSet<String> = Default::default();
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if let Some(stem) = n.strip_suffix(".json") {
            if !stem.starts_with('_') && stem != "index" {
                kinds.insert(match stem.rsplit_once('-') {
                    Some((k, d)) if d.chars().all(|c| c.is_ascii_digit()) => k.to_string(),
                    _ => stem.to_string(),
                });
            }
        }
    }
    for kind in kinds {
        let shards = if strict { crate::pool::try_load_shards(out, &kind)? } else { crate::pool::load_shards(out, &kind) };
        for (id, v) in shards {
            let ty = v["equiv"]["type"].as_str().unwrap_or("").to_string();
            m.insert(
                id.clone(),
                EquivOut {
                    id,
                    kind: kind.clone(),
                    status: "fit".into(),
                    family: ty,
                    equiv: Some(v["equiv"].clone()),
                    err: v["err"].as_f64().unwrap_or(0.0),
                    max: v["max"].as_f64().unwrap_or(0.0),
                    band: (v["band"][0].as_f64().unwrap_or(0.0), v["band"][1].as_f64().unwrap_or(0.0)),
                    how: v["how"].as_str().unwrap_or("").to_string(),
                    detail: v["detail"].as_str().unwrap_or("").to_string(),
                    limit: v["limit"].as_f64().unwrap_or(0.0),
                    over_limit: v["over_limit"].as_bool().unwrap_or(false),
                    built_from_datasheet: v["built_from_datasheet"].as_bool().unwrap_or(false),
                    class: v["class"].as_str().map(|s| s.to_string()),
                    ..Default::default()
                },
            );
        }
    }
    let rejected = out.join("_rejected.json");
    if let Ok(t) = std::fs::read_to_string(&rejected) {
        let parsed = serde_json::from_str::<Value>(&t);
        if strict {
            if let Err(e) = &parsed {
                return Err(format!("{} is unreadable ({e}). Restore it (git checkout, a backup) before this run writes it again", rejected.display()));
            }
        }
        if let Ok(v) = parsed {
            for (id, r) in v["rejected"].as_object().into_iter().flatten() {
                m.insert(
                    id.clone(),
                    EquivOut {
                        id: id.clone(),
                        mpn: r["mpn"].as_str().unwrap_or("").into(),
                        kind: r["kind"].as_str().unwrap_or("").into(),
                        status: "rejected".into(),
                        reason: r["reason"].as_str().unwrap_or("").into(),
                        err: r["err"].as_f64().unwrap_or(0.0),
                        family: r["family"].as_str().unwrap_or("").into(),
                        ..Default::default()
                    },
                );
            }
        }
    }
    Ok(m)
}

/// A multi-pin job whose worker died (ngspice crashed or hung on a specific bench) goes once more with the converted text only
/// (many KiCad / Bordodynov digital libraries bring ngspice down as written and run as converted), and when that dies too as the
/// generic N-port, which is measured at an operating point and rarely brings ngspice down. None for any other result, or for a job
/// that already is the N-port.
fn retry_as_nport(job: &EquivJob, o: &EquivOut) -> Option<EquivJob> {
    // a bench timeout is fatal for the worker (its ngspice cannot run again safely) and reaches us as a `no-run`
    // whose reason names the timeout: it is the same kind of death as a crash or a hang
    let died = o.status != "fit" && (o.dead || o.reason.starts_with("crash") || o.reason.starts_with("hang") || o.reason.contains("timeout"));
    if !died || job.mode != "multi" {
        return None;
    }
    Some(if job.native_only { EquivJob { mode: "nport".into(), ..job.clone() } } else { EquivJob { native_only: true, ..job.clone() } })
}

/// `bspice models equiv`.
pub fn cmd(opts: &[(String, String)], flags: &[String]) -> i32 {
    use std::io::{BufRead, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::sync::{Arc, Mutex};
    let opt = |names: &[&str]| opts.iter().rev().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.clone());
    let force = flags.iter().any(|f| f == "force") || opts.iter().any(|(k, v)| k == "force" && (v == "1" || v == "true" || v.is_empty()));
    let cat_dir = match opt(&["catalog"]) {
        Some(d) => PathBuf::from(d),
        None => match Catalog::find_default() {
            Some(d) => d,
            None => {
                eprintln!("bspice models equiv: pass --catalog <dir>.");
                return 1;
            }
        },
    };
    let cat = match Catalog::open(&cat_dir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models equiv: {e}");
            return 1;
        }
    };
    let out_dir = opt(&["out"]).map(PathBuf::from).unwrap_or_else(|| cat_dir.join("model-equiv"));
    let workers: usize = opt(&["jobs", "j"]).and_then(|s| s.parse().ok()).unwrap_or(4);
    let limit: usize = opt(&["limit", "n"]).and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
    let job_timeout = Duration::from_secs(opt(&["timeout"]).and_then(|s| s.parse().ok()).unwrap_or(120));
    let kinds: Vec<String> = match opt(&["kind", "k"]).as_deref() {
        None | Some("all") => cat.kinds(),
        Some(k) => k.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
    };
    let only: Option<std::collections::HashSet<String>> = opt(&["ids"]).map(|f| std::fs::read_to_string(f).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect());
    let mpn = opt(&["mpn"]).map(|s| s.to_ascii_lowercase());
    // --family multi: the multi-pin parts (equiv_multi.rs); the default is the two-terminal parts
    let multi = matches!(opt(&["family"]).as_deref(), Some("multi") | Some("mos") | Some("logic") | Some("nport"));
    if let Some(f) = opt(&["family"]) {
        if !multi && f != "two" {
            eprintln!("bspice models equiv: unknown --family `{f}`. Use `two` (the two-terminal parts, the default) or `multi`.");
            return 2;
        }
    }
    // a store that cannot be read stops the run: the write at its end removes the old shards, so their records would be lost
    let mut done = match try_load_previous(&out_dir) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("bspice models equiv: {e}.");
            return 1;
        }
    };
    // --merge <dir>: the results of a run made elsewhere (a staging folder) replace those of the same ids in --out; nothing runs
    if let Some(m) = opt(&["merge"]) {
        let from = load_previous(Path::new(&m));
        if from.is_empty() {
            eprintln!("bspice models equiv: no results in {m} to merge.");
            return 1;
        }
        // a rejection there never replaces a record that is kept here
        let keep: Vec<(String, EquivOut)> = from.into_iter().filter(|(id, o)| o.status == "fit" || !done.get(id).is_some_and(|d| d.status == "fit")).collect();
        let n = keep.len();
        done.extend(keep);
        eprintln!("models equiv: merged {n} results from {m} into {}", out_dir.display());
        return match write_outputs(&out_dir, &done) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("bspice models equiv: {e}");
                1
            }
        };
    }
    let mut entries =match select_pins(&cat, &kinds, only.as_ref(), multi) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("bspice models equiv: {e}");
            return 1;
        }
    };
    if let Some(m) = &mpn {
        entries.retain(|(e, _)| e.mpn.to_ascii_lowercase() == *m || e.id == *m);
    }
    let total_sel = entries.len();
    // --force reruns the selected entries. Their stored results stay until a run gives a new one: removed up front, a job
    // no worker ran and every entry outside a --limit sample lost its fit without a run
    entries.retain(|(e, _)| force || !done.contains_key(&e.id));
    entries.sort_by(|a, b| (a.1.as_os_str(), a.0.line).cmp(&(b.1.as_os_str(), b.0.line)));
    if entries.len() > limit {
        // an even sample over the whole selection
        let step = entries.len() as f64 / limit as f64;
        entries = (0..limit).map(|i| entries[(i as f64 * step) as usize].clone()).collect();
    }
    eprintln!("models equiv: {total_sel} {} subcircuits selected, {} already done, {} to run with {workers} workers -> {}", if multi { "multi-pin" } else { "two-terminal" }, total_sel - entries.len().min(total_sel), entries.len(), out_dir.display());
    if entries.is_empty() {
        let _ = write_outputs(&out_dir, &done);
        return 0;
    }
    // BSPICE_EQUIV_WORKER=<program>: the worker program (tests); it gets `models equiv-worker`
    let exe = match std::env::var_os("BSPICE_EQUIV_WORKER").map(|p| Ok(PathBuf::from(p))).unwrap_or_else(std::env::current_exe) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("bspice models equiv: cannot find the bspice executable: {e}");
            return 1;
        }
    };
    // chunks of consecutive entries of one file (the worker keeps the parsed library)
    let mut chunks: std::collections::VecDeque<Vec<EquivJob>> = Default::default();
    for (e, p) in &entries {
        let j = EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path: p.clone(), line: e.line, native_only: false, mode: if multi { "multi".into() } else { String::new() } };
        match chunks.back_mut() {
            Some(c) if c[0].path == j.path && c.len() < 64 => c.push(j),
            _ => chunks.push_back(vec![j]),
        }
    }
    let total = entries.len();
    let queue = Arc::new(Mutex::new(chunks));
    let (tx, rx) = channel::<EquivOut>();
    let mut handles = vec![];
    for _ in 0..workers.max(1) {
        let q = queue.clone();
        let tx = tx.clone();
        let exe = exe.clone();
        handles.push(std::thread::spawn(move || {
            struct W {
                child: std::process::Child,
                stdin: std::process::ChildStdin,
                rx: std::sync::mpsc::Receiver<Option<String>>,
                done: usize,
            }
            let spawn = |exe: &Path| -> Option<W> {
                let mut cmd = Command::new(exe);
                cmd.args(["models", "equiv-worker"]).stdin(Stdio::piped()).stdout(Stdio::piped());
                // one bench gets at most a sixth of the job's time, so a job that hits several slow benches still ends
                let bench = (job_timeout.as_secs() / 4).clamp(10, 60);
                cmd.env("BSPICE_EQUIV_BENCH_TIMEOUT", bench.to_string());
                // BSPICE_EQUIV_STDERR=<file>: the workers' debug output (BSPICE_EQUIV_DEBUG) goes there instead of nowhere
                match std::env::var_os("BSPICE_EQUIV_STDERR").and_then(|f| std::fs::OpenOptions::new().create(true).append(true).open(f).ok()) {
                    Some(f) => cmd.stderr(Stdio::from(f)),
                    None => cmd.stderr(Stdio::null()),
                };
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0000_4000); // BELOW_NORMAL_PRIORITY_CLASS
                }
                let mut child = cmd.spawn().ok()?;
                let stdin = child.stdin.take()?;
                let stdout = child.stdout.take()?;
                let (t2, r2) = channel();
                std::thread::spawn(move || {
                    for l in std::io::BufReader::new(stdout).lines() {
                        match l {
                            Ok(l) => {
                                if let Some(j) = l.strip_prefix("@@") {
                                    if t2.send(Some(j.to_string())).is_err() {
                                        return;
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let _ = t2.send(None);
                });
                Some(W { child, stdin, rx: r2, done: 0 })
            };
            let mut cur: Option<W> = None;
            loop {
                let Some(chunk) = crate::pool::lock(&q).pop_front() else { break };
                for job in chunk {
                    if cur.as_ref().is_some_and(|c| c.done >= 500) {
                        if let Some(mut c) = cur.take() {
                            drop(c.stdin);
                            let _ = c.child.wait();
                        }
                    }
                    if cur.is_none() {
                        cur = spawn(&exe);
                    }
                    let Some(c) = cur.as_mut() else {
                        let _ = tx.send(EquivOut::not_run(&job, "cannot start the worker"));
                        continue;
                    };
                    let line = serde_json::to_string(&job).unwrap_or_default();
                    if writeln!(c.stdin, "{line}").and_then(|_| c.stdin.flush()).is_err() {
                        let _ = c.child.kill();
                        let _ = c.child.wait();
                        cur = None;
                        let _ = tx.send(EquivOut::not_run(&job, "the worker exited before taking the job"));
                        continue;
                    }
                    match c.rx.recv_timeout(job_timeout) {
                        Ok(Some(j)) => {
                            let mut o: EquivOut = serde_json::from_str(&j).unwrap_or_else(|e| EquivOut::rejected(&job, "no-run", format!("unreadable worker answer: {e}")));
                            if o.id.is_empty() {
                                o.id = job.id.clone();
                                o.mpn = job.mpn.clone();
                                o.kind = job.kind.clone();
                            }
                            c.done += 1;
                            let dead = o.dead;
                            // ngspice died on a specific bench (flip-flop, counter, wide gate ...): the generic N-port goes again on a fresh worker
                            if let Some(j2) = retry_as_nport(&job, &o) {
                                crate::pool::lock(&q).push_back(vec![j2]);
                            } else {
                                let _ = tx.send(o);
                            }
                            if dead {
                                let _ = c.child.wait();
                                cur = None;
                            }
                        }
                        Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                            let code = c.child.wait().ok().and_then(|s| s.code());
                            let fresh = c.done == 0;
                            cur = None;
                            // a process that could not even set up (out of desktop heap, memory) never ran the job
                            let o = if fresh && crate::pool::start_failure(code) {
                                EquivOut::not_run(&job, format!("the worker process could not start (exit code {})", code.unwrap_or(0)))
                            } else {
                                EquivOut::rejected(&job, "crash", format!("ngspice crashed the worker (exit code {})", code.map(|c| c.to_string()).unwrap_or_else(|| "none".into())))
                            };
                            if let Some(j2) = retry_as_nport(&job, &o) {
                                crate::pool::lock(&q).push_back(vec![j2]);
                            } else {
                                let _ = tx.send(o);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            let _ = c.child.kill();
                            let _ = c.child.wait();
                            cur = None;
                            let o = EquivOut::rejected(&job, "hang", format!("no answer within {} s. The worker was killed", job_timeout.as_secs()));
                            if let Some(j2) = retry_as_nport(&job, &o) {
                                crate::pool::lock(&q).push_back(vec![j2]);
                            } else {
                                let _ = tx.send(o);
                            }
                        }
                    }
                }
            }
            if let Some(mut c) = cur.take() {
                drop(c.stdin);
                let _ = c.child.wait();
            }
        }));
    }
    drop(tx);
    let t0 = Instant::now();
    let mut last_write = Instant::now();
    let mut n = 0usize;
    let mut not_run = 0usize;
    for o in rx {
        n += 1;
        // a job no worker ran says nothing about the entry: a stored result stays, and none is stored for it
        if o.no_verdict {
            not_run += 1;
        } else {
            done.insert(o.id.clone(), o);
        }
        if n % 500 == 0 || n == total {
            let fits = done.values().filter(|o| o.status == "fit").count();
            eprintln!("models equiv: {n}/{total} done in {:.0} s, {fits} fits so far", t0.elapsed().as_secs_f64());
        }
        if last_write.elapsed() > Duration::from_secs(180) {
            let _ = write_outputs(&out_dir, &done);
            last_write = Instant::now();
        }
        // every job has its answer: do not wait for a worker that spins after its stdin closed (a hung ngspice)
        if n == total {
            break;
        }
    }
    drop(handles);
    if not_run > 0 {
        eprintln!("models equiv: {not_run} of {total} jobs were not run (no worker could take them); their stored results stay");
    }
    if let Err(e) = write_outputs(&out_dir, &done) {
        eprintln!("bspice models equiv: cannot write {}: {e}", out_dir.display());
        return 1;
    }
    let all: Vec<EquivOut> = done.values().cloned().collect();
    println!("{}", serde_json::to_string_pretty(&stats(&all)).unwrap_or_default());
    0
}

/// Search folders the worker passes to the library (`default_search_dirs`).
pub fn worker_cmd() -> i32 {
    worker_main(default_search_dirs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tri_state_primitives_make_a_deck_run_converted_only() {
        let deck = |l: &str| Deck { lines: vec![".SUBCKT X A Y".into(), l.into(), ".ENDS".into()], ..Default::default() };
        for l in ["U1 BUF3A(4) DPWR DGND A G Y T IO", "Uq inv3 DPWR DGND A G Y T IO", "U2 AO3(2,2) DPWR DGND A B C D G Y T IO"] {
            assert!(tristate_deck(&deck(l)), "{l}");
        }
        for l in ["U1 JKFF(4) DPWR DGND A Y T IO", "U1 NAND(3) DPWR DGND A B C Y T IO", "U1 AO(2,3) DPWR DGND A Y T IO", "R1 BUF3 Y 1k", "A1 A 0 0 0 0 0 Y 0 BUF"] {
            assert!(!tristate_deck(&deck(l)), "{l}");
        }
    }

    #[test]
    fn a_pindly_card_with_a_tristate_section_runs_converted_only() {
        let deck = |body: &[&str]| {
            let mut lines = vec![".SUBCKT X A Y GBAR".to_string(), "U1 PINDLY(1,1,1) DPWR DGND Y_O GBAR A Y IO_STD".to_string()];
            lines.extend(body.iter().map(|s| s.to_string()));
            lines.push(".ENDS".to_string());
            Deck { lines, ..Default::default() }
        };
        // The real deck: a card's continuation lines are joined, so the whole PINDLY card with its BOOLEAN and
        // TRISTATE sections is one logical line (74ALS258 / 74LS353 in microcap dig250.lib)
        let joined = |tri: bool| Deck {
            lines: vec![
                ".SUBCKT 74ALS258 ABAR/B GBAR 1A 1B 2A 2B 3A 3B 4A 4B 1Y 2Y 3Y 4Y optional: DPWR=$G_DPWR DGND=$G_DGND".into(),
                "U1LOG LOGICEXP(9,4) DPWR DGND 1A 1B 2A 2B 3A 3B 4A 4B ABAR/B 1Y_O 2Y_O 3Y_O 4Y_O D0_GATE IO_ALS00 LOGIC: a/bbar = {~ABAR/B}".into(),
                format!(
                    "U2DLY PINDLY(4,1,9) DPWR DGND 1Y_O 2Y_O 3Y_O 4Y_O GBAR 1A 1B 2A 2B 3A 3B 4A 4B ABAR/B 1Y 2Y 3Y 4Y IO_ALS00 BOOLEAN: DATA = {{CHANGED(1A,0)}} SELECT = {{CHANGED(ABAR/B,0)}} {}",
                    if tri { "TRISTATE: ENABLE LO=GBAR 1Y 2Y 3Y 4Y = {CASE(SELECT & TRN_LH, DELAY(8ns,-1,20ns), DELAY(9ns,-1,26ns))}" } else { "PINDLY: 1Y 2Y 3Y 4Y = {CASE(DATA & TRN_LH, DELAY(2ns,-1,8ns))}" }
                ),
                ".ENDS 74ALS258".into(),
            ],
            ..Default::default()
        };
        assert!(tristate_deck(&joined(true)));
        // the same card without a TRISTATE section is not a tri-state deck
        assert!(!tristate_deck(&joined(false)));
        // a deck that keeps the sections as their own lines: still found (a second section may follow for the other
        // output), each up to the next card of the subcircuit
        let tri = deck(&["BOOLEAN:", "DATA = {CHANGED(A,0)}", "TRISTATE:", "ENABLE LO=GBAR", "Y = {CASE(DATA & TRN_LH, DELAY(2ns,-1,8ns))}"]);
        assert!(tristate_deck(&tri));
        let two = deck(&["TRISTATE:", "ENABLE LO=GBAR", "Y = {CASE(DATA & TRN_LH, DELAY(2ns,-1,8ns))}", "TRISTATE:", "ENABLE LO=GBAR", "Y = {DELAY(9ns,-1,26ns)}"]);
        assert!(tristate_deck(&two));
        // a PINDLY card without a TRISTATE section keeps the raw text first (74F193, 74HC597): the counter benches
        // read the raw text of such models
        let dly = deck(&["PINDLY:", "Y = {CASE(DATA & TRN_LH, DELAY(2ns,-1,8ns))}"]);
        assert!(!tristate_deck(&dly));
        // a subcircuit's TRISTATE section ends at the next card: another subcircuit's section does not count
        let mut other = vec![".SUBCKT X A Y GBAR".into(), "U1 PINDLY(1,1,1) DPWR DGND Y_O GBAR A Y IO_STD".into(), "PINDLY:".into(), "Y = {DELAY(2ns,-1,8ns)}".into(), ".ENDS".into(), ".SUBCKT Z".into(), "TRISTATE:".into(), "ENABLE LO=GBAR".into(), ".ENDS".into()];
        assert!(!tristate_deck(&Deck { lines: std::mem::take(&mut other), ..Default::default() }));
    }

    #[test]
    fn a_multi_pin_job_that_killed_ngspice_goes_again_as_the_nport() {
        let job = EquivJob { id: "x".into(), mpn: "SN74HC74".into(), kind: "logic".into(), path: Default::default(), line: 1, native_only: false, mode: "multi".into() };
        let crash = EquivOut::rejected(&job, "crash", "ngspice crashed the worker");
        // first with the converted text only, then as the N-port
        let first = retry_as_nport(&job, &crash).unwrap();
        assert_eq!((first.mode.as_str(), first.native_only), ("multi", true));
        assert_eq!(retry_as_nport(&first, &crash).map(|j| j.mode), Some("nport".to_string()));
        let hang = EquivOut::rejected(&job, "hang", "no answer");
        assert!(retry_as_nport(&job, &hang).is_some());
        // a worker that went dead during a bench and gave up
        let mut dead = EquivOut::rejected(&job, "no-run", "fatal");
        dead.dead = true;
        assert!(retry_as_nport(&job, &dead).is_some());
        // a plain rejection, a fit, the second try itself and a two-terminal job are final
        assert!(retry_as_nport(&job, &EquivOut::rejected(&job, "no-run", "load error")).is_none());
        let mut fit = EquivOut { status: "fit".into(), dead: true, ..Default::default() };
        fit.id = "x".into();
        assert!(retry_as_nport(&job, &fit).is_none());
        let again = EquivJob { mode: "nport".into(), ..job.clone() };
        assert!(retry_as_nport(&again, &crash).is_none());
        let two = EquivJob { mode: String::new(), ..job };
        assert!(retry_as_nport(&two, &crash).is_none());
    }

    fn sweep(f: impl Fn(f64) -> Cx) -> ZSweep {
        let mut z = ZSweep::default();
        let mut k = 0.0;
        while 10.0 * 10f64.powf(k / 10.0) <= 3e9 * 1.0001 {
            let fr = 10.0 * 10f64.powf(k / 10.0);
            z.f.push(fr);
            z.z.push(f(2.0 * std::f64::consts::PI * fr));
            k += 1.0;
        }
        z
    }

    fn near(a: f64, b: f64, tol: f64, what: &str) {
        assert!((a / b - 1.0).abs() < tol, "{what}: {a} vs {b}");
    }

    #[test]
    fn a_series_rlc_netlist_gives_back_its_values() {
        // R1 1 2 0.03; L1 2 3 0.5n; C1 3 0 100n  (an MLCC)
        let z = sweep(|w| z_cap(w, 100e-9, 0.03, 0.5e-9));
        let (f, _) = fit_passive(&z);
        let f = f.expect("fit");
        assert_eq!(f.ty, "cap");
        near(f.p["c"], 100e-9, 0.02, "C");
        near(f.p["esr"], 0.03, 0.05, "ESR");
        near(f.p["esl"], 0.5e-9, 0.05, "ESL");
        assert!(f.err < 0.02, "{}", f.err);
        assert!(f.how.contains("capacitor 100 nF"), "{}", f.how);
    }

    #[test]
    fn an_ideal_capacitor_is_a_capacitor() {
        let z = sweep(|w| Cx::new(0.0, -1.0 / (w * 100e-6)));
        let f = fit_passive(&z).0.expect("fit");
        assert_eq!(f.ty, "cap", "{}", f.how);
        near(f.p["c"], 100e-6, 0.01, "C");
        assert!(low_frequency_c(&z).unwrap() > BIG_C);
    }

    #[test]
    fn a_ferrite_bead_netlist_gives_back_its_values() {
        // Wurth WE-TMSB 10 ohm: Rp 1 2 14.0; Cp 1 2 1.31p; Rs 1 N3 0.055; L1 N3 2 20.857n
        let z = sweep(|w| z_ind(w, 20.857e-9, 0.055, 1.31e-12, 14.001647));
        let f = fit_passive(&z).0.expect("fit");
        assert_eq!(f.ty, "ind");
        near(f.p["l"], 20.857e-9, 0.03, "L");
        near(f.p["dcr"], 0.055, 0.1, "DCR");
        near(f.p["cp"], 1.31e-12, 0.05, "Cp");
        near(f.p["rp"], 14.0, 0.05, "Rp");
    }

    #[test]
    fn an_inductor_without_parasitics_and_a_resistor_get_the_simple_part() {
        let z = sweep(|w| z_ind(w, 10e-6, 0.2, 1e-17, 1e15));
        let f = fit_passive(&z).0.expect("fit");
        assert_eq!(f.ty, "ind");
        assert!(!f.p.contains_key("rp") && !f.p.contains_key("cp"), "{:?}", f.p);
        near(f.p["l"], 10e-6, 0.02, "L");
        let z = sweep(|_| Cx::new(4.7e3, 0.0));
        let f = fit_passive(&z).0.expect("fit");
        assert_eq!(f.ty, "res");
        near(f.p["r"], 4.7e3, 1e-3, "R");
    }

    #[test]
    fn a_response_that_is_none_of_them_is_rejected() {
        // a ripple of impedance across the decades (a filter or a controlled-source macro): no passive network follows it
        let z = sweep(|w| Cx::new(10.0 + 9.0 * (3.0 * w.ln()).sin(), 40.0 * (5.0 * w.ln()).cos()));
        let (f, best) = fit_passive(&z);
        assert!(f.is_none(), "{:?}", f.map(|f| (f.ty, f.err, f.max)));
        assert!(best.unwrap() > MAX_Z_RMS);
    }

    #[test]
    fn a_diode_card_gives_back_is_and_n() {
        // IS 1e-12, N 1.5, RS 0.5, sweep 0..6 V in 20 mV steps, reverse breakdown at 20 V
        let (is, n, rs) = (1e-12, 1.5, 0.5);
        let fwd: Vec<(f64, f64)> = (1..=300).map(|k| k as f64 * 0.02).map(|v| (v, diode_i(v, is, n, rs))).collect();
        let rev: Vec<(f64, f64)> = (1..=100).map(|k| k as f64 * 0.4).map(|v| (v, if v < 20.0 { 1e-12 } else { 1e-3 * ((v - 20.0) / 0.05).exp().min(1e3) })).collect();
        let f = fit_diode(&fwd, &rev).expect("fit");
        near(f.p["n"], 1.5, 0.03, "N");
        near(f.p["is"], 1e-12, 0.35, "IS");
        near(f.p["rs"], 0.5, 0.1, "RS");
        assert!(f.err < 0.05, "{}", f.err);
        let bv = f.p["bv"];
        assert!((19.0..=21.0).contains(&bv), "BV {bv}");
    }

    #[test]
    fn a_varistor_curve_gives_back_v1ma_and_alpha() {
        // 470 V at 1 mA, alpha 30, sampled every 5 V either way
        let curve: Vec<(f64, f64)> = (1..=120).map(|k| k as f64 * 5.0).map(|v| (v, 1e-3 * (v / 470.0_f64).powf(30.0))).collect();
        let f = fit_mov(&curve, &curve).expect("fit");
        assert_eq!(f.ty, "mov");
        near(f.p["v1ma"], 470.0, 0.01, "V1mA");
        near(f.p["alpha"], 30.0, 0.05, "alpha");
        assert!(f.err < 0.01, "{}", f.err);
        // a TVS knee (alpha 300) is beyond the engine's 2..100 range: clamped to 100, a few percent off in voltage, and a
        // sweep step much coarser than the knee still gives the fit
        let steep: Vec<(f64, f64)> = (1..=200).map(|k| k as f64 * 0.3).map(|v| (v, 1e-3 * (v / 20.1_f64).powf(300.0))).collect();
        let f = fit_mov(&steep, &steep).expect("fit");
        assert_eq!(f.p["alpha"], 100.0);
        assert!(f.err < MAX_V_ERR, "{}", f.err);
        // a very steep one is wrong by more than the limit
        let steeper: Vec<(f64, f64)> = (1..=200).map(|k| k as f64 * 0.3).map(|v| (v, 1e-3 * (v / 20.1_f64).powf(2000.0))).collect();
        assert!(fit_mov(&steeper, &steeper).map_or(true, |f| f.err < 0.5));
        // a part that does not reach 1 mA on a side is no varistor
        assert!(fit_mov(&curve, &[(1.0, 1e-9), (100.0, 1e-9)]).is_none());
    }

    /// A clamp current drive read the way `clamp_fit` receives it: source currents 0.1 mA to 50 mA both signs, the
    /// clamp voltage V = v1 (I/1mA)^(1/alpha), the 1 GOhm shunt removed from the current.
    fn clamp_points(v1: f64, alpha: f64) -> Vec<(f64, f64)> {
        let mut pts = vec![];
        for &c in CLAMP_CURRENTS.iter() {
            for s in [1.0_f64, -1.0] {
                let v = s * v1 * (c / 1e-3).powf(1.0 / alpha);
                let i_src = s * c + v / CLAMP_SHUNT;
                pts.push((v, clamp_part_current(i_src, v)));
            }
        }
        pts
    }

    /// The planted test for the current-driven clamp bench: a varistor curve (430 V, alpha 38) comes back as a mov fit
    /// within MAX_V_ERR; before the fix the +-1 V voltage probe never reached fit_mov for the SIOV / VDRH / MLV models
    /// (they hang or overflow in the log), and `clamp_fit` did not exist.
    #[test]
    fn a_current_driven_varistor_curve_gives_back_v1ma_and_alpha() {
        let pts = clamp_points(430.0, 38.0);
        let f = clamp_fit(&pts).expect("clamp fit");
        assert_eq!(f.ty, "mov");
        near(f.p["v1ma"], 430.0, 0.01, "V1mA");
        near(f.p["alpha"], 38.0, 0.05, "alpha");
        assert!(f.err <= MAX_V_ERR, "{}", f.err);
        assert!(f.pins == [0, 1]);
        // the shunt correction matters at 1 mA: the shunt takes 0.43 uA of a 430 V clamp
        assert!(clamp_part_current(1e-3, 430.0) < 1e-3);
        // a sharp TVS knee still fits within the limit (alpha clamps at 100)
        let steep = clamp_points(20.1, 300.0);
        let f = clamp_fit(&steep).expect("steep clamp fit");
        assert_eq!(f.p["alpha"], 100.0);
        assert!(f.err <= MAX_V_ERR, "{}", f.err);
    }

    /// The planted test that the current look is selective: a resistor, a forward diode and a capacitor are not clamps
    /// and go on to the voltage-driven bench unchanged.
    #[test]
    fn a_resistor_a_diode_and_a_capacitor_are_not_clamps() {
        // 10 kOhm: V = 10k * I; a power law through 1 mA cannot also pass 0.1 mA and 50 mA (its alpha would be 1, under 2)
        let resistor: Vec<(f64, f64)> = CLAMP_CURRENTS.iter().flat_map(|&c| [1.0_f64, -1.0].map(|s| { let i = s * c; let v = i * 10e3; (v, clamp_part_current(i, v)) })).collect();
        assert!(clamp_fit(&resistor).is_none());
        // a forward diode: 0.7 V at 1 mA; the other side is the shunt (1 MV at 1 mA); neither branch clamps above 1.5 V
        let diode: Vec<(f64, f64)> = CLAMP_CURRENTS.iter().flat_map(|&c| {
            let vf = 0.65 + 0.03 * (c / 1e-3).ln().max(0.0);
            let vr = -CLAMP_SHUNT * c;
            [(vf, clamp_part_current(c, vf)), (vr, clamp_part_current(-c, vr))]
        }).collect();
        assert!(clamp_fit(&diode).is_none());
        // a capacitor: 1 mA into 1 GOhm is 1 MV at 1 mA, far above the clamp band
        let cap: Vec<(f64, f64)> = CLAMP_CURRENTS.iter().flat_map(|&c| [1.0_f64, -1.0].map(|s| { let i = s * c; let v = i * CLAMP_SHUNT; (v, clamp_part_current(i, v)) })).collect();
        assert!(clamp_fit(&cap).is_none());
        // the quick look: below 1.5 V (a diode, a resistor) or above 1500 V (a capacitor, a high-value resistor) is not a clamp
        for v in [0.7, 1.0, 1501.0, 1e6] {
            assert!(!clamp_look_ok(v), "{v}");
        }
        for v in [1.6, 430.0, 1500.0, -430.0] {
            assert!(clamp_look_ok(v), "{v}");
        }
    }

    /// The planted test for the bench shape: the clamp is a shunted current drive (.op per current), not the 4 s +-1 V
    /// voltage sweep, and its currents cover the fit band both ways.
    #[test]
    fn the_clamp_bench_is_a_shunted_current_drive() {
        let (src, ana) = clamp_netlist(1e-3);
        assert!(src.contains("I1 0 a DC 1e-3"), "{src}");
        assert!(src.contains("RSHUNT a 0 1e9"), "{src}");
        assert_eq!(ana, ".op");
        assert_eq!(CLAMP_CURRENTS[0], 1e-4);
        assert_eq!(CLAMP_CURRENTS[6], 5e-2);
        assert_eq!(CLAMP_CURRENTS.len(), 7);
        assert_eq!(clamp_netlist(-1e-3).0.lines().count(), 2);
        // 1 GOhm shunt: at 1 mA and 1 kV it takes 1 uA, which `clamp_part_current` removes
        assert!((clamp_part_current(1e-3, 1e3) - (1e-3 - 1e-6)).abs() < 1e-15);
    }

    /// End to end through ngspice for the clamp bench's two promises: a varistor-like two-pin deck (the Siemens SIOV
    /// behavioural clamp: LOG10 of the current sense voltage, which the +-1 V voltage probe cannot bias) comes back as
    /// a `mov` fit within MAX_V_ERR; a plain resistor two-pin deck is not a clamp and is still fitted by the
    /// voltage-driven bench as `res`. Before the clamp bench the SIOV-style deck never reached fit_mov: its Ltpsa probe
    /// timed out (and the network fallback took the part, if anything).
    #[test]
    fn a_varistor_deck_fits_as_mov_and_a_resistor_still_goes_the_voltage_route() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-mov-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("mov.lib");
        // S07K230's SIOV parameters (C 115 pF, L 10 nH, B1..B4): V1mA 360.7 V, alpha 22.4
        std::fs::write(
            &file,
            "* varistor-like and resistor two-pin decks\n\
.SUBCKT MOVTEST 1 2\n\
R_SERIES 1 3 100u\n\
L_SERIES 3 4 10n\n\
V_I_SENSE 4 5 0V\n\
H_I_SENSE 6 0 V_I_SENSE 10k\n\
R_I_SENSE 6 0 1G\n\
E_VAR 5 2 VALUE={1*(PWR(10,2.6719118+0.0350621*(LOG10(LIMIT(V(6),1m,100G))-4)-0.0004946*EXP(-LOG10(LIMIT(V(6),1m,100G))+4)+0.0076797*EXP(LOG10(LIMIT(V(6),1m,100G))-4))-PWR(10,2.6719118+0.0350621*(LOG10(-LIMIT(V(6),-100G,-1m))-4)-0.0004946*EXP(-LOG10(-LIMIT(V(6),-100G,-1m))+4)+0.0076797*EXP(LOG10(-LIMIT(V(6),-100G,-1m))-4))+LIMIT((V(6)*1k*V(7)),-V(7),V(7)))}\n\
C_PAR 4 2 115p\n\
E_SW 7 0 VALUE={PWR(10,(2.6719118+0.0350621*(-7)-0.0004946*EXP(+7)+0.0076797*EXP(-7)))}\n\
R_SW 7 0 1G\n\
.ENDS MOVTEST\n\
.SUBCKT RESTEST 1 2\n\
R1 1 2 10k\n\
.ENDS RESTEST\n",
        )
        .unwrap();
        let mut w = EquivWorker::new(vec![]);
        let job = |name: &str, line: usize| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line, native_only: false, mode: String::new() };
        let o = w.run(&job("MOVTEST", 2));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "mov"), "{}", o.reason);
        let p = &o.equiv.as_ref().unwrap()["p"];
        near(p["v1ma"].as_f64().unwrap(), 360.7, 0.05, "V1mA");
        near(p["alpha"].as_f64().unwrap(), 22.4, 0.1, "alpha");
        near(p["c"].as_f64().unwrap(), 115e-12, 0.2, "C");
        assert!(o.err <= MAX_V_ERR, "{}", o.err);
        assert!(o.how.contains("0.1 mA to 50 mA"), "{}", o.how);
        // a 10 kOhm two-pin deck is not a clamp: the look sees 10 V at 1 mA, the voltage bench fits res
        let o = w.run(&job("RESTEST", 13));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "res"), "{}", o.reason);
        near(o.equiv.as_ref().unwrap()["p"]["r"].as_f64().unwrap(), 10e3, 0.05, "R");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_dc_probe_tells_resistors_capacitors_and_diodes_apart() {
        let v: Vec<f64> = (0..=40).map(|k| -1.0 + k as f64 * 0.05).collect();
        let iv = |f: &dyn Fn(f64) -> f64| Iv { v: v.clone(), i: v.iter().map(|&x| f(x)).collect() };
        assert_eq!(classify_dc(&iv(&|x| x / 0.05)), Dc::Linear);
        assert_eq!(classify_dc(&iv(&|x| 1e-12 * x)), Dc::Open);
        assert_eq!(classify_dc(&iv(&|x| diode_i(x, 1e-12, 1.5, 0.5))), Dc::Nonlinear);
    }

    /// Every record of a finished run (`BSPICE_EQUIV_DIR=<model-equiv folder> cargo test -p bs-models --lib records_load -- --ignored`)
    /// builds in the live engine and solves a divider operating point without errors.
    #[test]
    #[ignore]
    fn records_load_in_the_engine() {
        let Some(dir) = std::env::var_os("BSPICE_EQUIV_DIR") else { return };
        let all = load_previous(Path::new(&dir));
        assert!(!all.is_empty(), "no records in {:?}", dir);
        let (mut n, mut bad) = (0, vec![]);
        for o in all.values().filter(|o| o.status == "fit") {
            let e = o.equiv.as_ref().unwrap();
            let part = json!({ "id": "U1", "type": "subckt", "pins": [[4, 0], [0, 4]], "p": { "model": "X", "modelId": "x", "pinout": "A:l B:r", "equiv": { "type": e["type"], "p": e["p"], "pins": e.get("pins").cloned().unwrap_or(json!([0, 1])), "approx": true, "how": o.how } } });
            let doc = json!({ "bsc": 1, "name": "t", "parts": [
                { "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": { "v": 1 } },
                { "id": "R1", "type": "res", "pins": [[0, 0], [4, 0]], "p": { "r": 1000 } },
                part,
                { "id": "G", "type": "gnd", "pins": [[0, 4]] }], "wires": [], "labels": [] });
            n += 1;
            let r = bs_engine::load(&doc.to_string()).map_err(|d| format!("{:?}", d.first().map(|d| d.message.clone()))).and_then(|c| bs_engine::analysis::op(&c).map(|_| ()).map_err(|d| format!("{:?}", d.first().map(|d| d.message.clone()))));
            if let Err(m) = r {
                bad.push(format!("{} ({}): {m}", o.mpn, o.family));
            }
        }
        eprintln!("{n} records, {} failed", bad.len());
        for b in bad.iter().take(30) {
            eprintln!("  {b}");
        }
        assert!(bad.is_empty(), "{} of {n} records do not load", bad.len());
    }

    /// A kept over-limit truth table (its delay misses the 20 % limit but the table is right) stores its flag, its
    /// functional class and its limit; a resumed run reads all three back, so the live-view class stays functional.
    #[test]
    fn an_over_limit_table_record_stores_its_flag_class_and_limit() {
        let o = EquivOut {
            id: "x".into(),
            mpn: "X".into(),
            kind: "logic".into(),
            status: "fit".into(),
            family: "gate".into(),
            equiv: Some(json!({ "type": "gate", "variant": "lut2x1", "p": { "tt": "4" }, "pins": [0, 1, 2] })),
            err: 0.45,
            max: 0.45,
            limit: 0.2,
            over_limit: true,
            class: Some("functional".into()),
            how: "a table over its delay limit".into(),
            ..Default::default()
        };
        let r = o.record();
        assert_eq!((r["over_limit"].as_bool(), r["class"].as_str(), r["limit"].as_f64()), (Some(true), Some("functional"), Some(0.2)));
        // a within-limit record writes neither flag: the stored catalogue keeps its shape
        let w = EquivOut { over_limit: false, class: None, ..o.clone() };
        let r = w.record();
        assert!(r.get("over_limit").is_none() && r.get("class").is_none(), "{r}");
        assert_eq!(r["limit"], json!(0.2));
        // round trip through the shards a run writes and a resumed run reads
        let dir = std::env::temp_dir().join(format!("bs-equiv-over-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut m: BTreeMap<String, EquivOut> = Default::default();
        m.insert("x".into(), o);
        write_outputs(&dir, &m).unwrap();
        let back = load_previous(&dir);
        let b = &back["x"];
        assert_eq!((b.over_limit, b.class.as_deref(), b.limit, b.err), (true, Some("functional"), 0.2, 0.45));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The live view runs the equivalent; Simulate (the accurate path) still runs the vendor subcircuit.
    #[test]
    fn simulate_keeps_the_vendor_model_when_a_part_has_an_equivalent() {
        let dir = std::env::temp_dir().join(format!("bs-equiv-acc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("v.lib"), "* vendor
.subckt MYCAP port1 port2
R1 port1 1 0.02
L1 1 2 1.5n
C1 2 port2 1u
.ends
").unwrap();
        let json = r#"{"bsc":1,"name":"eq","parts":[
          {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},
          {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
          {"id":"U1","type":"subckt","pins":[[4,0],[0,4]],"p":{"model":"MYCAP","lib":"v.lib","modelId":"abc","pinout":"port1:l port2:r",
            "equiv":{"type":"cap","p":{"c":1e-6,"esr":0.02,"esl":1.5e-9},"approx":true,"how":"capacitor 1 uF, ESR 20 mOhm, ESL 1.5 nH"}}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#;
        let c = bs_engine::load(json).unwrap();
        // live view: a capacitor with a notice that it is an approximation, not the accurate-only warning
        assert!(c.diags.iter().any(|d| d.code == "W_LIVE_GENERIC" && d.message.contains("approximation: capacitor 1 uF")), "{:#?}", c.diags);
        assert!(!c.diags.iter().any(|d| d.code == bs_engine::codes::E_MODEL), "{:#?}", c.diags);
        let op = bs_engine::analysis::op(&c).unwrap();
        assert!(op.node_v.iter().all(|v| v.is_finite()));
        // Simulate: the deck instantiates the vendor subcircuit and no stand-in capacitor
        assert!(crate::accurate::needs_accurate(&c));
        let (deck, _) = crate::accurate::accurate_deck(&c, &dir, &[".op"]).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(deck.contains("XU1 ") && deck.contains(" MYCAP
") && deck.contains(".subckt MYCAP"), "{deck}");
        assert!(!deck.contains("CU1 "), "{deck}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 0.8.1: a saturating vendor inductor (the Vishay IHLP form, `flux = L0 a 2 tanh(x / 2 / a)`) gets its `lisat` curve from the
    /// current ramp; L(i) = L0 sech^2(i / 2a), so at i = a the ratio is 0.786 and at i = 2a 0.42. A flat inductor gets none.
    #[test]
    fn a_saturating_inductor_gets_its_lisat_curve() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-sat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sat.sub");
        std::fs::write(
            &file,
            "* Vishay style\n.subckt IHLPTEST_4.7uH 1 2\nL1 1 2 flux=4.7u*10*2*tanh(x/2/10)\n+ Rser = 37m\n+ Rpar = 6.17k\n+ Cpar = 8.6p\n+ Ipk = 5.5\n.ends IHLPTEST_4.7uH\n.subckt FLATIND 1 2\nL1 1 2 4.7u\nR1 1 2 6k\n.ends FLATIND\n",
        )
        .unwrap();
        let mut w = EquivWorker::new(vec![]);
        let job = |name: &str, line: usize| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line, native_only: false, mode: String::new() };
        let o = w.run(&job("IHLPTEST_4.7uH", 2));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "ind"), "{}", o.reason);
        let p = &o.equiv.as_ref().unwrap()["p"];
        near(p["l"].as_f64().unwrap(), 4.7e-6, 0.05, "L");
        let pts: Vec<(f64, f64)> = p["lisat"].as_array().unwrap_or_else(|| panic!("no lisat: {o:?}")).iter().map(|q| (q[0].as_f64().unwrap(), q[1].as_f64().unwrap())).collect();
        let at = |i: f64| {
            let k = pts.iter().position(|q| q.0 >= i).unwrap_or(pts.len() - 1).max(1);
            let ((x0, y0), (x1, y1)) = (pts[k - 1], pts[k]);
            y0 + (y1 - y0) * (i - x0) / (x1 - x0)
        };
        let sech2 = |u: f64| 1.0 / u.cosh().powi(2);
        for i in [5.0, 10.0, 20.0] {
            let want = sech2(i / 20.0);
            assert!((at(i) - want).abs() < 0.04, "L({i} A) / L0 = {} against {want}", at(i));
        }
        assert!(o.how.contains("saturation"), "{}", o.how);
        let o = w.run(&job("FLATIND", 10));
        assert_eq!(o.status, "fit", "{}", o.reason);
        assert!(o.equiv.as_ref().unwrap()["p"].get("lisat").is_none(), "{o:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// End to end through ngspice: a vendor-style subcircuit file, two entries (an RLC capacitor and a diode macro).
    #[test]
    fn worker_fits_vendor_subcircuits_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.lib");
        std::fs::write(
            &file,
            "* test models\n.SUBCKT MYCAP port1 port2\nR1 port1 1 0.02\nL1 1 2 1.5n\nC1 2 port2 1u\n.ENDS MYCAP\n.SUBCKT MYDIODE 1 2\nD1 1 2 DM\n.MODEL DM D(IS=2e-13 N=1.3 RS=0.4 BV=30 CJO=5p)\n.ENDS MYDIODE\n.SUBCKT MYIND 1 2\nL1 1 2 10u\n.ENDS MYIND\n.SUBCKT MYDIODE2 1 2\nD1 2 1 DM2\n.MODEL DM2 D(IS=1e-14 N=1)\n.ENDS MYDIODE2\n.SUBCKT MYPOL 1 2\nC1 1 2 100u\nD1 1 2 DM3\n.MODEL DM3 D(IS=1e-9 N=1.5)\n.ENDS MYPOL\n",
        )
        .unwrap();
        let mut w = EquivWorker::new(vec![]);
        let job = |name: &str, line: usize| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line, native_only: false, mode: String::new() };
        let o = w.run(&job("MYCAP", 2));
        assert_eq!(o.status, "fit", "{}", o.reason);
        assert_eq!(o.family, "cap");
        let p = &o.equiv.as_ref().unwrap()["p"];
        near(p["c"].as_f64().unwrap(), 1e-6, 0.03, "C");
        near(p["esr"].as_f64().unwrap(), 0.02, 0.1, "ESR");
        near(p["esl"].as_f64().unwrap(), 1.5e-9, 0.1, "ESL");
        let o = w.run(&job("MYDIODE", 7));
        assert_eq!(o.status, "fit", "{}", o.reason);
        assert_eq!(o.family, "diode");
        let p = &o.equiv.as_ref().unwrap()["p"];
        near(p["n"].as_f64().unwrap(), 1.3, 0.05, "N");
        near(p["rs"].as_f64().unwrap(), 0.4, 0.2, "RS");
        let bv = p["bv"].as_f64().unwrap();
        assert!((27.0..=33.0).contains(&bv), "BV {bv}");
        assert!(p["cj0"].as_f64().unwrap() > 1e-12);
        // an ideal inductor is a short at DC: the source is probed through 1 mOhm, and the AC sweep gives L
        let o = w.run(&job("MYIND", 11));
        assert_eq!(o.status, "fit", "{}", o.reason);
        assert_eq!(o.family, "ind");
        near(o.equiv.as_ref().unwrap()["p"]["l"].as_f64().unwrap(), 10e-6, 0.03, "L");
        // a diode whose anode is the second pin: the equivalent's anode is subcircuit pin 1
        let o = w.run(&job("MYDIODE2", 14));
        assert_eq!(o.status, "fit", "{}", o.reason);
        assert_eq!(o.equiv.as_ref().unwrap()["pins"], json!([1, 0]));
        // a polarised capacitor with a leaky diode in parallel is a capacitor (the 100 uF would be lost in a diode fit)
        let o = w.run(&job("MYPOL", 18));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "cap"), "{}", o.reason);
        near(o.equiv.as_ref().unwrap()["p"]["c"].as_f64().unwrap(), 100e-6, 0.03, "C");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// HX4-13: a diode whose subcircuit has a pin its symbol marks N.C. (Diotec's BAT54, BAS21, BAS40, BAS70: `A N.C. K`)
    /// was taken for a multi-pin part and stored as a generic N-port that does not conduct in the live view. It is a
    /// two-terminal diode: the fit must equal the one of the same diode as a plain two-pin subcircuit, mapped to pins A and K.
    #[test]
    fn a_diode_with_an_nc_pin_is_fitted_as_a_two_terminal_diode() {
        assert!(nc_pin("N.C.") && nc_pin("nc") && nc_pin("NC2") && nc_pin("n/c") && !nc_pin("NCS") && !nc_pin("K") && !nc_pin("IN"));
        assert_eq!(signal_pins(&["A".into(), "N.C.".into(), "K".into()]), vec![0, 2]);
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-nc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("nc.lib");
        // the structure of Diotec's files: data-sheet parameters on the .subckt line, one diode from A to K, a pin N.C.
        let model = ".model DX D(Is={Ir/20} Bv={Vr*1.05} Ibv={Ir} N={.8*Vf/25m/(ln(Ifav)-ln(Ir/20))} Rs={Rs} Cjo={Cj} M=.33 Tt=5n)";
        std::fs::write(
            &file,
            format!("* test
.subckt NCDIODE A N.C. K params: Vr=30 Ir=2u Vf=1.0 Ifav=0.1 Rs=0.125 Cj=10p
D1 A K DX
{model}
.ends
.subckt TWODIODE A K params: Vr=30 Ir=2u Vf=1.0 Ifav=0.1 Rs=0.125 Cj=10p
D1 A K DX
{model}
.ends
"),
        )
        .unwrap();
        let mut w = EquivWorker::new(vec![]);
        let job = |name: &str, line: usize| EquivJob { id: name.into(), mpn: name.into(), kind: "schottky".into(), path: file.clone(), line, native_only: false, mode: String::new() };
        let nc = w.run(&job("NCDIODE", 2));
        assert_eq!((nc.status.as_str(), nc.family.as_str()), ("fit", "diode"), "{}", nc.reason);
        assert_eq!(nc.equiv.as_ref().unwrap()["pins"], json!([0, 2]), "anode A (pin 0), cathode K (pin 2)");
        let two = w.run(&job("TWODIODE", 6));
        assert_eq!(two.status, "fit", "{}", two.reason);
        let (a, b) = (&nc.equiv.as_ref().unwrap()["p"], &two.equiv.as_ref().unwrap()["p"]);
        for k in ["is", "n", "rs"] {
            near(a[k].as_f64().unwrap(), b[k].as_f64().unwrap(), 1e-6, k);
        }
        // and the fit follows ngspice's run of the subcircuit itself within the fit tolerance of the two-pin one
        assert!(nc.err <= two.err * 1.01 + 1e-12 && nc.max <= two.max * 1.01 + 1e-12, "{nc:?} / {two:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
