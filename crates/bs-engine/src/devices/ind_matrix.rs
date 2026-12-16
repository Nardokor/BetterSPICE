//! `ind_matrix`: coupled inductors with a full inductance matrix.
//!
//! One magnetic core (`xfmr_wdg`) carries every winding on the same flux: its coupling factors are
//! `k_ij = c_i c_j` (the instantaneous current of a winding sits on one core, its leakage in series). A vendor `K`
//! set whose coupling matrix is not of that form (three or more windings with unequal pairwise `k`, or several
//! coupled groups that share windings) needs the inductance matrix itself:
//!
//! ```text
//!   v(a_k) - v(b_k) = r_k i_k + d/dt sum_j L_kj i_j          k = 0 .. n-1
//! ```
//!
//! Parameters: `l` = the n x n inductance matrix (H), a list of n rows of n numbers (symmetric, finite, positive
//! diagonal); `n` = the winding count (default: the number of rows of `l`); `r` = optional series resistance per
//! winding (ohm, default [`R_MIN`]). Pins: winding k is pins `2k` (a, current in) and `2k+1` (b).
//!
//! Each winding carries at least [`R_MIN`] in series so that a winding the circuit shorts stays well posed at DC
//! (the same role as `xfmr_wdg`'s 1 uOhm floor; a nano-ohm is below every model's own winding resistance and below
//! the 1 mOhm floor of the transmission-line references). The flux linkage of winding k is one integration state,
//! `lambda_k = sum_j L_kj i_j`, so no matrix is inverted anywhere: DC, AC (`G + jwC` from `load` with
//! `C[br_k, br_j] = -L_kj`), transient and the small-signal analyses all use the matrix as given.
//!
//! [`matrix_is_positive_definite`] is the check the catalogue run makes before it builds a record from a vendor
//! `K` set: a physical inductance matrix is positive definite (all Cholesky pivots above zero). The engine itself
//! does not refuse an indefinite matrix, because a vendor model can carry one and ngspice still runs it; the
//! record says which case it is.

use crate::circuit::Part;
use crate::device::Device;
use crate::diag::{codes, Diag};
use crate::engine::{LoadCtx, Setup, States};
use crate::params::parse_value;
use serde_json::Value;

pub const KIND: &str = "ind_matrix";
/// Smallest series resistance of a winding (ohm): keeps a shorted winding well posed at DC.
pub const R_MIN: f64 = 1e-9;
/// Most windings: a 256 x 256 matrix is already 65 536 numbers in one record.
pub const MAX_WINDINGS: usize = 256;

/// A winding's terminals in the part's pin list: `(a, b)`.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if !s.trim().is_empty() => parse_value(s),
        _ => None,
    }
}

/// The parameter `l` as an n x n row-major matrix: finite, symmetric, positive diagonal.
pub fn matrix_of(p: &Part) -> Result<(usize, Vec<f64>), String> {
    let v = p.p.get("l").filter(|v| !v.is_null()).ok_or("the inductance matrix l is missing")?;
    let rows: Vec<&Vec<Value>> = match v {
        Value::Array(a) => a.iter().map(|r| r.as_array().ok_or("l must be a list of rows of numbers")).collect::<Result<_, _>>()?,
        _ => return Err("l must be a list of rows of numbers".into()),
    };
    let n = rows.len();
    if n == 0 {
        return Err("l is empty".into());
    }
    if n > MAX_WINDINGS {
        return Err(format!("l has {n} windings; at most {MAX_WINDINGS} are supported"));
    }
    let mut m = vec![0.0; n * n];
    for (i, row) in rows.iter().enumerate() {
        if row.len() != n {
            return Err(format!("row {} of l has {} values for {n} windings", i + 1, row.len()));
        }
        for (j, v) in row.iter().enumerate() {
            let x = number(v).ok_or_else(|| format!("l[{},{}] is not a number", i + 1, j + 1))?;
            if !x.is_finite() {
                return Err(format!("l[{},{}] is not finite", i + 1, j + 1));
            }
            m[i * n + j] = x;
        }
    }
    if let Some(nd) = p.p.get("n").filter(|v| !v.is_null()) {
        let k = number(nd).ok_or("n is not a number")?;
        if (k - n as f64).abs() > 1e-9 {
            return Err(format!("n = {k} but l has {n} rows"));
        }
    }
    for i in 0..n {
        if !(m[i * n + i] > 0.0) {
            return Err(format!("l[{},{}] = {} must be above 0", i + 1, i + 1, m[i * n + i]));
        }
        for j in i + 1..n {
            let (a, b) = (m[i * n + j], m[j * n + i]);
            if (a - b).abs() > 1e-9 * (a.abs() + b.abs()) + 1e-18 {
                return Err(format!("l is not symmetric: l[{},{}] = {a} but l[{},{}] = {b}", i + 1, j + 1, j + 1, i + 1));
            }
            // an off-diagonal entry cannot exceed the geometric mean of its two self inductances
            if a.abs() > (m[i * n + i] * m[j * n + j]).sqrt() * (1.0 + 1e-9) {
                return Err(format!("l[{},{}] = {a} is larger than sqrt(l[{},{}] l[{},{}])", i + 1, j + 1, i + 1, i + 1, j + 1, j + 1));
            }
        }
    }
    Ok((n, m))
}

/// Cholesky test of an n x n symmetric matrix given row-major: true when every pivot is above zero.
/// Returns the smallest pivot (for a message) and whether the matrix is positive definite.
pub fn cholesky(m: &[f64], n: usize) -> (f64, bool) {
    let mut a = m.to_vec();
    let mut min_pivot = f64::INFINITY;
    for i in 0..n {
        for j in 0..=i {
            let mut s = a[i * n + j];
            for t in 0..j {
                s -= a[i * n + t] * a[j * n + t];
            }
            if i == j {
                if !(s > 0.0) || !s.is_finite() {
                    return (s, false);
                }
                min_pivot = min_pivot.min(s);
                a[i * n + i] = s.sqrt();
            } else {
                a[i * n + j] = s / a[j * n + j];
            }
        }
    }
    (min_pivot, true)
}

/// True when the inductance matrix is positive definite (a physical coupled-inductor matrix).
pub fn matrix_is_positive_definite(m: &[f64], n: usize) -> bool {
    cholesky(m, n).1
}

/// Pin names of a winding-matrix part: `w0a, w0b, w1a, w1b, ...`.
pub fn pin_names(p: &Part) -> Vec<String> {
    let n = match matrix_of(p) {
        Ok((n, _)) => n,
        Err(_) => p.pins.len() / 2,
    };
    (0..n).flat_map(|k| [format!("w{k}a"), format!("w{k}b")]).collect()
}

#[derive(Clone, Debug, Default)]
struct Model {
    n: usize,
    /// row-major n x n inductance matrix (H)
    l: Vec<f64>,
    /// series resistance per winding (ohm)
    r: f64,
}

impl Model {
    fn from_part(p: &Part) -> Result<Model, String> {
        let (n, l) = matrix_of(p)?;
        let r = match p.p.get("r").filter(|v| !v.is_null()) {
            None => R_MIN,
            Some(v) => number(v).filter(|x| x.is_finite() && *x >= 0.0).ok_or("r must be a number of 0 or more")?,
        };
        Ok(Model { n, l, r: r.max(R_MIN) })
    }
}

pub struct IndMatrix {
    m: Model,
    nets: Vec<usize>,
    a: Vec<usize>,
    b: Vec<usize>,
    br: Vec<usize>,
    st: Vec<usize>,
    /// `[a, br], [b, br], [br, a], [br, b]` per winding
    kcl: Vec<[usize; 4]>,
    /// `(br_k, br_j)` for every pair, row-major
    h: Vec<usize>,
}

impl IndMatrix {
    pub fn new(p: &Part) -> Result<IndMatrix, Diag> {
        let m = Model::from_part(p).map_err(|e| Diag::error(codes::E_PARAM, format!("{} (ind_matrix): {e}.", p.id), format!("Fix the inductance matrix of {}: l is a list of n rows of n numbers (H), symmetric, positive diagonal.", p.id)).with_parts([p.id.clone()]).with_at(p.pins.first().copied()))?;
        if p.nets.len() != 2 * m.n {
            return Err(Diag::error(codes::E_MODEL, format!("{} has {} pins, but its inductance matrix needs {}.", p.id, p.nets.len(), 2 * m.n), format!("Change the windings of {} back, or re-place it from the library.", p.id)).with_parts([p.id.clone()]).with_at(p.pins.first().copied()));
        }
        let n = m.n;
        Ok(IndMatrix {
            m,
            nets: p.nets.clone(),
            a: (0..n).map(|k| p.nets[2 * k]).collect(),
            b: (0..n).map(|k| p.nets[2 * k + 1]).collect(),
            br: vec![0; n],
            st: vec![0; n],
            kcl: vec![[0; 4]; n],
            h: vec![0; n * n],
        })
    }
}

impl Device for IndMatrix {
    fn setup(&mut self, s: &mut Setup) {
        let n = self.m.n;
        for k in 0..n {
            let br = s.branch("winding");
            self.br[k] = br;
            self.st[k] = s.state_flux();
            self.kcl[k] = [s.entry(self.a[k], br), s.entry(self.b[k], br), s.entry(br, self.a[k]), s.entry(br, self.b[k])];
        }
        for k in 0..n {
            for j in 0..n {
                self.h[k * n + j] = s.entry(self.br[k], self.br[j]);
            }
        }
    }

    fn load(&mut self, cx: &mut LoadCtx) {
        let n = self.m.n;
        for k in 0..n {
            let br = self.br[k];
            let i = cx.x[br];
            let row = &self.m.l[k * n..(k + 1) * n];
            let mut q = 0.0;
            for j in 0..n {
                q += row[j] * cx.x[self.br[j]];
            }
            let (cq, ag0) = cx.integrate(self.st[k], q);
            let h = &self.kcl[k];
            cx.m[h[0]] += 1.0;
            cx.m[h[1]] -= 1.0;
            cx.m[h[2]] += 1.0;
            cx.m[h[3]] -= 1.0;
            // v(a_k) - v(b_k) - r i_k - d/dt sum_j L_kj i_j = 0, with the flux state q_k = sum_j L_kj i_j:
            // the matrix takes -ag0 L_kj (and -r on the diagonal), the right-hand side cq - ag0 q (the history)
            for j in 0..n {
                cx.m[self.h[k * n + j]] -= ag0 * row[j];
            }
            cx.m[self.h[k * n + k]] -= self.m.r;
            cx.rhs[br] += cq - ag0 * q;
            let _ = i;
        }
    }

    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for k in 0..self.m.n {
            let i = x[self.br[k]];
            out[2 * k] = i;
            out[2 * k + 1] = -i;
        }
    }

    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let Ok(m) = Model::from_part(p) else { return Ok(false) };
        if m.n != self.m.n || m.n * 2 != p.nets.len() {
            return Ok(false);
        }
        self.m = m;
        self.nets = p.nets.clone();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::CrMath as _;
    use serde_json::json;

    fn part(l: Value) -> Part {
        let n = l.as_array().map(|a| a.len()).unwrap_or(0);
        Part { id: "U1".into(), kind: KIND.into(), variant: None, pins: (0..2 * n).map(|k| [k as i32, 0]).collect(), nets: (1..=2 * n).collect(), p: json!({ "l": l }).as_object().cloned().unwrap() }
    }

    /// U1 with one winding per matrix row: winding 0 between A and ground, every other winding from its `a` pin to a
    /// grounded `b` pin; winding 1's `a` pin is grounded when `shorted` (else open). V1 (1 V AC) drives winding 0
    /// through a 10 ohm resistor: A is its `a` pin, the driven node is at +1 V DC.
    fn circuit(l: Value, shorted: bool, dc: f64) -> String {
        let n = l.as_array().map(|a| a.len()).unwrap_or(0);
        // U1 pin k sits at (4 + 4k, 4): winding k is pins 2k (a) and 2k+1 (b)
        let u1_pins: Vec<[i32; 2]> = (0..2 * n).map(|k| [4 + 4 * k as i32, 4]).collect();
        let mut parts = vec![
            json!({"id": "V1", "type": "vdc", "pins": [[0, 4], [0, 0]], "p": {"v": dc, "ac_mag": 1.0}}),
            json!({"id": "R1", "type": "res", "pins": [[0, 4], [4, 4]], "p": {"r": 10.0}}),
            json!({"id": "U1", "type": KIND, "pins": u1_pins, "p": {"l": l}}),
            json!({"id": "G1", "type": "gnd", "pins": [[0, 0]]}),
        ];
        for k in 0..n {
            let b = [4 + 4 * (2 * k as i32 + 1), 4];
            parts.push(json!({"id": format!("G{}", k + 2), "type": "gnd", "pins": [b]}));
        }
        if shorted {
            // winding 1's `a` pin to ground as well
            parts.push(json!({"id": "GS", "type": "gnd", "pins": [[12, 4]]}));
        }
        json!({"bsc": 1, "name": "ind_matrix test", "wires": [], "labels": [{"name": "A", "at": [4, 4]}], "parts": parts}).to_string()
    }

    #[test]
    fn matrix_checks_catch_non_symmetric_and_invalid_matrices() {
        assert_eq!(matrix_of(&part(json!([[1e-3, 0.5e-3], [0.5e-3, 1e-3]]))).unwrap().0, 2);
        let bad = part(json!([[1e-3, 0.5e-3], [0.4e-3, 1e-3]]));
        assert!(matrix_of(&bad).unwrap_err().contains("not symmetric"), "{}", matrix_of(&bad).unwrap_err());
        assert!(matrix_of(&part(json!([[1e-3, 2e-3], [2e-3, 1e-3]]))).unwrap_err().contains("larger than"));
        assert!(matrix_of(&part(json!([[0.0, 0.0], [0.0, 1e-3]]))).unwrap_err().contains("above 0"));
        // an indefinite 3-winding matrix is accepted by the parser (each off-diagonal within its geometric mean)
        // and reported by the Cholesky check: the engine still runs it, as ngspice runs the vendor K set
        let m = [1.0, 0.9, 0.9, 0.9, 1.0, -0.9, 0.9, -0.9, 1.0];
        assert!(!matrix_is_positive_definite(&m, 3));
        let pd = [1.0, 0.5, 0.2, 0.5, 1.0, 0.3, 0.2, 0.3, 1.0];
        assert!(matrix_is_positive_definite(&pd, 3));
    }

    fn mag_db_at(ac: &crate::AcResult, net: &str, f: f64) -> f64 {
        let s = ac.series.iter().find(|s| s.name.eq_ignore_ascii_case(&format!("V({net})"))).unwrap_or_else(|| panic!("no V({net}) in {:?}", ac.series.iter().map(|s| &s.name).collect::<Vec<_>>()));
        let k = ac.f.iter().position(|x| (x - f).abs() <= f * 1e-6 + 1e-9).unwrap();
        s.mag_db[k]
    }

    /// L1 = 10 mH, L2 = 40 mH, M = 16 mH (k = 0.8): with winding 1 shorted the driving-point inductance of winding 0
    /// is L1 (1 - k^2) = 3.6 mH; open, it is L1 = 10 mH. At 442.1 Hz, w L = 10 ohm, so |V(A)| = wL / sqrt(10^2 + (wL)^2)
    /// through the 10 ohm series resistor: 0.7071 shorted and 0.9398 open.
    #[test]
    fn two_windings_obey_the_inductance_matrix_at_dc_and_ac() {
        let l = json!([[10e-3, 16e-3], [16e-3, 40e-3]]);
        let f = 10.0 / (2.0 * std::f64::consts::PI * 3.6e-3);
        let c = crate::load(&circuit(l.clone(), true, 0.0)).unwrap();
        let ac = crate::analysis::ac(&c, "V1", f, f, 1).unwrap();
        let v = 10f64.cr_powf(mag_db_at(&ac, "A", f) / 20.0);
        assert!((v - 0.70711).abs() < 0.005, "shorted secondary: |V(A)| = {v} at {f} Hz");
        let c = crate::load(&circuit(l, false, 0.0)).unwrap();
        let ac = crate::analysis::ac(&c, "V1", f, f, 1).unwrap();
        let v = 10f64.cr_powf(mag_db_at(&ac, "A", f) / 20.0);
        // open secondary: Zin = jw L1 = j 27.78 ohm; |V(A)| = 27.78 / sqrt(10^2 + 27.78^2) = 0.9409
        assert!((v - 0.9409).abs() < 0.005, "open secondary: |V(A)| = {v} at {f} Hz");
    }

    #[test]
    fn dc_current_flows_through_the_winding_floor_and_the_matrix_is_finite() {
        // winding 0 driven at 1 V DC through 10 ohm; winding 1 open. The 1 nOhm floor carries 0.1 A: pin 0 current
        // +0.1 A into the part, pin 1 -0.1 A, and the operating point is finite (nothing is singular).
        let c = crate::load(&circuit(json!([[10e-3, 16e-3], [16e-3, 40e-3]]), false, 1.0)).unwrap();
        let op = crate::analysis::op(&c).unwrap();
        let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
        let i0 = op.pin_i[k][0];
        assert!((i0 - 0.1).abs() < 1e-5, "pin 0 current at DC = {i0}");
        assert!((op.pin_i[k][1] + 0.1).abs() < 1e-5, "pin 1 current at DC = {}", op.pin_i[k][1]);
        assert!((op.pin_i[k][2]).abs() < 1e-12 && (op.pin_i[k][3]).abs() < 1e-12, "open winding current {:?}", &op.pin_i[k][2..4]);
        assert!(op.node_v.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn three_windings_with_unequal_coupling_run_in_the_engine() {
        let l = json!([[1e-3, 0.8e-3, 0.5e-3], [0.8e-3, 1e-3, 0.6e-3], [0.5e-3, 0.6e-3, 1e-3]]);
        let m = matrix_of(&part(l.clone())).unwrap();
        assert!(matrix_is_positive_definite(&m.1, m.0));
        let c = crate::load(&circuit(l, false, 0.0)).unwrap();
        let op = crate::analysis::op(&c).unwrap();
        assert!(op.node_v.iter().all(|x| x.is_finite()));
        let ac = crate::analysis::ac(&c, "V1", 1e3, 1e7, 2).unwrap();
        assert!(ac.series.iter().all(|s| s.mag_db.iter().all(|x| x.is_finite())));
    }

    #[test]
    fn a_diagonal_matrix_behaves_as_independent_inductors() {
        // winding 0 alone is L = 1 mH: at w L = 10 ohm |V(A)| = 10 / sqrt(100 + 100) = 0.7071 whatever the other
        // windings hold; the flux linkage q_k = sum_j L_kj i_j is what the branch integrates, so the AC and transient
        // paths cross the whole matrix (the two-winding test above crosses the off-diagonal).
        let c = crate::load(&circuit(json!([[1e-3, 0.0, 0.0], [0.0, 2e-3, 0.0], [0.0, 0.0, 3e-3]]), false, 0.0)).unwrap();
        let f = 10.0 / (2.0 * std::f64::consts::PI * 1e-3);
        let ac = crate::analysis::ac(&c, "V1", f, f, 1).unwrap();
        let v = 10f64.cr_powf(mag_db_at(&ac, "A", f) / 20.0);
        assert!((v - 0.70711).abs() < 0.005, "|V(A)| = {v}");
    }
}
