//! Datasheet figures that set model parameters (BetterSPICE 0.6.1): a part gives what its datasheet states and the model
//! parameters that are not given are solved from it. A part that gives none of the figures is untouched (nothing in
//! `Pr::new` changes for it), and a parameter the part gives itself always wins over a solved one (but KP or RD against a typed `rdson`).
//!
//! * `led`: `vf` (V) at `if_test` (A, 20 mA) sets IS (with N and RS, given or the colour defaults) so the diode passes that
//!   point; an `iv` curve ([[V, I]] in SI units, at least two points above 0 A) sets IS and N by a least-squares line
//!   through ln I against V - I RS (N is kept when it is given).
//! * `diode` (every variant but `tvs_bi`): `vf` at `if_test` (10 mA) sets IS like the LED; `ir` (the reverse leakage) sets the
//!   recombination current ISR. The model freezes that term at -3 N Vt in reverse, so the leakage is flat for any reverse
//!   voltage above a few Vt: Ir = IS + ISR (1 - exp(-3 N / NR)) g, g = ((1 + 3 N Vt / VJ)^2 + 0.005)^(M/2) (ngspice dioload.c).
//!   NR is 30 unless given: a small NR would put ISR exp(Vf / (NR Vt)) into the forward current (about 26 Ir at 0.7 V with 30,
//!   against a few thousand with the default 2). ISR given wins.
//! * `nmos`, `pmos`: `rdson` (ohm) at `vgs_rds` (V, 10) sets KP so the channel plus RD and RS gives that resistance at a
//!   small drain voltage; with KP given (a placed part carries its preset's) RD takes what the channel leaves of Rds(on),
//!   or KP is solved when the channel alone is more; `rdson2` at `vgs_rds2` (V, 4.5) as well sets VTO when it is not given.

use super::{Pr, KOQ, REFTEMP};
use crate::circuit::Part;
use crate::math::CrMath as _;

/// The model temperature's thermal voltage kT/q (tnom, else 27 C).
fn vt_of(pr: &Pr) -> f64 {
    KOQ * pr.get(&["tnom", "tref"]).map(|t| t + super::CTOK).unwrap_or(REFTEMP)
}

pub(super) fn solve(p: &Part, pr: &mut Pr) {
    match p.kind.as_str() {
        "led" => led(p, pr),
        "diode" if p.variant.as_deref() != Some("tvs_bi") => diode(p, pr),
        "nmos" | "pmos" => {
            let v = super::is_vdmos(p);
            if v {
                vdmos_pre(p, pr);
            }
            mosfet(p, pr);
            if v {
                vdmos_fit(p, pr);
            }
        }
        _ => {}
    }
}

fn led(p: &Part, pr: &mut Pr) {
    if pr.get(&["is", "js"]).is_some() {
        return;
    }
    // colour defaults of DiodeModel::from_part
    let d = match p.str("color").unwrap_or("red").to_ascii_lowercase().as_str() {
        "orange" | "yellow" | "amber" => (1.9, 2.0),
        "green" => (2.0, 2.0),
        "blue" | "white" | "uv" | "violet" | "pink" => (2.6, 2.0),
        "ir" | "infrared" => (1.6, 1.0),
        _ => (1.9, 2.0),
    };
    let rs = pr.or(&["rs"], d.1);
    let vt = vt_of(pr);
    let pts: Vec<(f64, f64)> = crate::devices::curve::points(p, "iv").into_iter().filter(|q| q.1 > 0.0).map(|q| (q.0 - q.1 * rs, q.1.cr_ln())).collect();
    if pts.len() >= 2 {
        let nn = pts.len() as f64;
        let (mx, my) = (pts.iter().map(|q| q.0).sum::<f64>() / nn, pts.iter().map(|q| q.1).sum::<f64>() / nn);
        if let Some(n) = pr.get(&["n"]) {
            // N given: only IS, the mean offset of ln I from the ideal slope
            let a = pts.iter().map(|q| q.1 - q.0 / (n * vt)).sum::<f64>() / nn;
            pr.kv.push(("is".into(), a.cr_exp()));
            return;
        }
        let sxx: f64 = pts.iter().map(|q| (q.0 - mx) * (q.0 - mx)).sum();
        let sxy: f64 = pts.iter().map(|q| (q.0 - mx) * (q.1 - my)).sum();
        if sxx > 0.0 && sxy > 0.0 {
            let b = sxy / sxx;
            pr.kv.push(("n".into(), 1.0 / (b * vt)));
            pr.kv.push(("is".into(), (my - b * mx).cr_exp()));
            return;
        }
    }
    if let Some(vf) = pr.get(&["vf"]) {
        let it = pr.or(&["if_test"], 0.02);
        let n = pr.or(&["n"], d.0);
        let vj = vf - it * rs;
        if vf > 0.0 && it > 0.0 && vj > 0.0 && n > 0.0 {
            pr.kv.push(("is".into(), it / ((vj / (n * vt)).cr_exp() - 1.0)));
        }
    }
}

fn diode(_p: &Part, pr: &mut Pr) {
    let vt = vt_of(pr);
    let (n, rs) = (pr.or(&["n"], 1.0), pr.or(&["rs"], 0.0));
    if pr.get(&["is", "js"]).is_none() {
        if let Some(vf) = pr.get(&["vf"]) {
            let it = pr.or(&["if_test"], 0.01);
            let vj = vf - it * rs;
            if vf > 0.0 && it > 0.0 && vj > 0.0 && n > 0.0 {
                pr.kv.push(("is".into(), it / ((vj / (n * vt)).cr_exp() - 1.0)));
            }
        }
    }
    // the datasheet capacitance `cjv` at the reverse voltage `vr_cj` (0 V): C(V) = CJO / (1 + V / VJ)^M, so CJO = cjv (1 + vr / VJ)^M
    if let Some(c) = pr.get(&["cjv"]).filter(|x| *x > 0.0) {
        if pr.get(&["cjo", "cj0", "cj"]).is_none() {
            let vr = pr.or(&["vr_cj"], 0.0).abs();
            let (vj, m) = (pr.or(&["vj", "pb"], 1.0), pr.or(&["m", "mj"], 0.5));
            let cjo = c * (1.0 + vr / vj).cr_powf(m);
            if cjo.is_finite() && cjo > 0.0 {
                pr.kv.push(("cjo".into(), cjo));
            }
        }
    }
    if let Some(ir) = pr.get(&["ir"]).filter(|x| *x > 0.0) {
        if pr.get(&["isr"]).is_some() {
            return;
        }
        let nr = pr.or(&["nr"], 30.0);
        let is = pr.get(&["is", "js"]).unwrap_or(1e-14);
        let vj = pr.or(&["vj", "pb"], 1.0);
        let m = pr.or(&["m", "mj"], 0.5);
        let gen = ((1.0 + 3.0 * n * vt / vj).cr_powi(2) + 0.005).cr_powf(m / 2.0);
        let isr = (ir - is) / ((1.0 - (-3.0 * n / nr).cr_exp()) * gen);
        if isr > 0.0 && isr.is_finite() {
            pr.kv.push(("isr".into(), isr));
            if pr.get(&["nr"]).is_none() {
                pr.kv.push(("nr".into(), nr));
            }
        }
    }
}

fn mosfet(p: &Part, pr: &mut Pr) {
    let Some(r1) = pr.get(&["rdson"]).filter(|r| *r > 0.0) else { return };
    let vdmos = super::is_vdmos(p);
    let (rd, rs) = (pr.or(&["rd"], 0.0), pr.or(&["rs"], 0.0));
    let pmos = p.kind == "pmos";
    let (v1, v2) = (pr.or(&["vgs_rds"], 10.0).abs(), pr.or(&["vgs_rds2"], 4.5).abs());
    let (c1, c2) = ((r1 - rd - rs).max(1e-9), pr.get(&["rdson2"]).map(|r| (r - rd - rs).max(1e-9)));
    // the threshold: given, else solved from the two figures, else the model default
    let mut vto = pr.get(&["vto", "vt0", "vth0"]).map(f64::abs);
    if vto.is_none() {
        if let Some(c2) = c2 {
            if c2 > c1 && v1 > v2 {
                let v = (c1 * v1 - c2 * v2) / (c1 - c2);
                if v > 0.0 && v < v2 {
                    vto = Some(v);
                    pr.kv.push(("vto".into(), if pmos { -v } else { v }));
                }
            }
        }
    }
    let vth = vto.unwrap_or(if vdmos { 3.0 } else { 2.0 });
    let vgst = v1 - vth;
    if vgst <= 0.0 {
        return;
    }
    // the multiplier: `mult` (or `m` on levels 1 to 3; on the VDMOS `m` is the body diode's grading coefficient, which the
    // power presets carry: 0.5 halved the solved Rds(on))
    let m = if vdmos { pr.or(&["mult"], 1.0) } else { pr.or(&["mult", "m"], 1.0) };
    // small-signal triode conductance beta vgst / (1 + theta vgst) (theta: VDMOS and level 3), beta = kp m W / L (levels 1 to 3)
    let theta = if vdmos || pr.or(&["level"], 1.0) == 3.0 { pr.or(&["theta"], 0.0) } else { 0.0 };
    let wl = if vdmos { 1.0 } else { pr.or(&["w"], 1e-4) / pr.or(&["l"], 1e-4) };
    // the datasheet Rds(on) wins over a `kp` the part carries (every placed power MOSFET carries its preset's kp, which
    // made a typed Rds(on) do nothing: beta W1-19). A given kp keeps the channel (its transconductance, the gate-charge
    // plateau) and RD takes the rest of Rds(on), the drift region a power MOSFET's Rds(on) mostly is; only when that
    // channel alone exceeds Rds(on) is kp solved from it instead
    if let Some(kp0) = pr.get(&["kp"]).filter(|k| *k > 0.0) {
        let rd_new = r1 - rs - (1.0 + theta * vgst) / (kp0 * vgst * m * wl);
        if rd_new >= 0.0 && rd_new.is_finite() {
            pr.kv.retain(|(n, _)| n != "rd");
            pr.kv.push(("rd".into(), rd_new));
            return;
        }
    }
    let kp = (1.0 + theta * vgst) / (c1 * vgst * m * wl);
    if kp.is_finite() && kp > 0.0 {
        pr.kv.retain(|(n, _)| n != "kp");
        pr.kv.push(("kp".into(), kp));
    }
}

// ---------------------------------------------------------------- VDMOS: Rds(on) and gate charge from datasheet curves (0.7.0)
//
// * `rds_t` (points [Tj degC, Rds(on)], any unit: only the ratio to the value at the model temperature matters): the
//   datasheet chart of Rds(on) against junction temperature. The VDMOS model moves Rds(on) with three things, the channel
//   (mobility exponent MU and the threshold coefficient TCVTH), the source resistance (TRS1 / TRS2) and the drain resistance
//   RD (TRD1 / TRD2, or TEXP0). The curve is carried by RD, the drift region that dominates a power MOSFET: TRD1 and TRD2 are
//   the least-squares solution of
//       R_channel(T) + R_source(T) + RD (1 + TRD1 dT + TRD2 dT^2) = R(tnom) ratio(T)     at every point of the curve,
//   a linear problem in the two coefficients (R_channel and R_source evaluated with the model's own temperature laws at the
//   gate voltage `vgs_rds`, 10 V). When the part gives `rdson` and no RD, half of the datasheet Rds(on) goes into RD (before
//   KP is solved from the rest). A part that gives RD, TRD1, TRD2 or TEXP0 itself keeps them: given parameters win.
//
// * `qg` (points [Qg C, Vgs V]) with the test conditions `qg_vds` (V, 48) and `qg_id` (A, 0): the gate-charge chart. The
//   figures read off it are the slope before the plateau (Cgs + Cgdmin), the plateau charge Qgd and the slope after it. The
//   model's gate charge at a drain-source voltage Vds is Cgs Vgs + F(Vgd), F the integral of the gate-drain capacitance
//   from Vgd = -Vds, which has a closed form (atan / tanh); CGDMAX and A are solved so the plateau charge and the final
//   point are met, CGS and CGDMIN from the first slope (`crss`, the reverse transfer capacitance, is CGDMIN when given).

use crate::devices::curve::{points, Curve};

fn bisect(mut lo: f64, mut hi: f64, f: &dyn Fn(f64) -> f64, increasing: bool) -> f64 {
    // geometric bisection of f(x) = 0 on [lo, hi] (both positive)
    for _ in 0..100 {
        let mid = (lo * hi).sqrt();
        let up = f(mid) > 0.0;
        if up == increasing {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    (lo * hi).sqrt()
}

/// Rds(on) of the model at `dt` kelvin from tnom, per `rds_t`: (channel, source, drain-at-dt=0) for the temperature laws.
struct RdsLaw {
    kp: f64,
    m: f64,
    vgs: f64,
    ty: f64,
    vth0: f64,
    tcvth: f64,
    mu: f64,
    theta: f64,
    rs: f64,
    trs1: f64,
    trs2: f64,
    tnomk: f64,
}
impl RdsLaw {
    fn channel(&self, dt: f64) -> Option<f64> {
        let ratio = (self.tnomk + dt) / self.tnomk;
        let tvth = self.vth0 + self.tcvth * dt;
        let vgst = self.vgs - self.ty * tvth;
        if vgst <= 0.0 {
            return None;
        }
        Some((1.0 + self.theta * vgst) / (self.kp * self.m * ratio.cr_powf(self.mu) * vgst))
    }
    fn source(&self, dt: f64) -> f64 {
        self.rs / self.m * (1.0 + self.trs1 * dt + self.trs2 * dt * dt)
    }
}

/// Before KP is solved: RD takes half of the datasheet Rds(on) when a temperature curve is given and RD is not.
pub(super) fn vdmos_pre(p: &Part, pr: &mut Pr) {
    if p.p.get("rds_t").is_none() || pr.get(&["rd"]).is_some() || pr.get(&["texp0", "trd1", "trd2"]).is_some() {
        return;
    }
    if let Some(r1) = pr.get(&["rdson"]).filter(|r| *r > 0.0) {
        let rs = pr.or(&["rs"], 0.0);
        if Curve::read(p, "rds_t").is_some() && r1 > rs {
            pr.kv.push(("rd".into(), 0.5 * (r1 - rs)));
        }
    }
}

/// After KP is solved: TRD1 and TRD2 from the `rds_t` curve, CGS, CGDMIN, CGDMAX and A from the `qg` curve.
pub(super) fn vdmos_fit(p: &Part, pr: &mut Pr) {
    rds_t_fit(p, pr);
    qg_fit(p, pr);
}

fn rds_t_fit(p: &Part, pr: &mut Pr) {
    let Some(cv) = Curve::read(p, "rds_t") else { return };
    if pr.get(&["texp0", "trd1", "trd2"]).is_some() {
        return;
    }
    let ty = if p.kind == "pmos" { -1.0 } else { 1.0 };
    // VDMOS: `m` is the body diode's grading coefficient, the multiplier is `mult` (vdmos.rs)
    let m = pr.or(&["mult"], 1.0);
    let rd = pr.or(&["rd"], 0.0) / m;
    if rd <= 0.0 {
        return;
    }
    let tnom = pr.get(&["tnom", "tref"]).unwrap_or(27.0);
    let law = RdsLaw {
        kp: pr.or(&["kp"], 15.0 + 5.0 * ty),
        m,
        vgs: pr.or(&["vgs_rds"], 10.0).abs(),
        ty,
        vth0: pr.get(&["vto", "vt0", "vth0"]).unwrap_or(3.0 * ty),
        tcvth: pr.or(&["tcvth", "vtotc"], 0.0),
        mu: pr.or(&["mu", "bex"], -1.5),
        theta: pr.or(&["theta"], 0.0),
        rs: pr.or(&["rs"], 0.0),
        trs1: pr.or(&["trs1"], 0.0),
        trs2: pr.or(&["trs2"], 0.0),
        tnomk: tnom + super::CTOK,
    };
    let Some(ch0) = law.channel(0.0) else { return };
    let r0 = ch0 + law.source(0.0) + rd;
    let c0 = cv.at(tnom);
    if !(c0 > 0.0) {
        return;
    }
    let (mut s2, mut s3, mut s4, mut b1, mut b2) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut n = 0;
    for (t, c) in points(p, "rds_t") {
        let dt = t - tnom;
        if dt.abs() < 1e-9 || !(c > 0.0) {
            continue;
        }
        let Some(ch) = law.channel(dt) else { continue };
        // what RD (a dT + b dT^2) has to be, in units of RD
        let y = (r0 * c / c0 - ch - law.source(dt) - rd) / rd;
        let (d2, d3) = (dt * dt, dt * dt * dt);
        s2 += d2;
        s3 += d3;
        s4 += d2 * d2;
        b1 += dt * y;
        b2 += d2 * y;
        n += 1;
    }
    if n == 0 {
        return;
    }
    let det = s2 * s4 - s3 * s3;
    let (a, b) = if n >= 2 && det > 1e-12 * s2 * s4 { ((b1 * s4 - b2 * s3) / det, (s2 * b2 - s3 * b1) / det) } else { (b1 / s2, 0.0) };
    if a.is_finite() && b.is_finite() {
        pr.kv.push(("trd1".into(), a));
        pr.kv.push(("trd2".into(), b));
    }
}

/// Integral of the gate-drain capacitance from Vgd = -vds to `v`: Cgd(v) = s atan(a v) + y below 0, s tanh(a v) + y above
/// (devsup.c DevCapVDMOS), s = (cgdmax - cgdmin) / (1 + pi / 2), y = cgdmax - s.
pub(super) fn cgd_charge(v: f64, vds: f64, cmin: f64, cmax: f64, a: f64) -> f64 {
    let s = (cmax - cmin) / (1.0 + std::f64::consts::FRAC_PI_2);
    let y = cmax - s;
    let g = |u: f64| u * (a * u).cr_atan() - (1.0 + a * a * u * u).cr_ln() / (2.0 * a);
    let neg = |v: f64| y * (v + vds) + s * (g(v) - g(-vds));
    if v <= 0.0 {
        neg(v)
    } else {
        let x = a * v;
        let lncosh = x + (1.0 + (-2.0 * x).cr_exp()).cr_ln() - std::f64::consts::LN_2;
        neg(0.0) + y * v + s * lncosh / a
    }
}

fn qg_fit(p: &Part, pr: &mut Pr) {
    let pts = points(p, "qg");
    if pts.len() < 3 || pr.get(&["cgs", "cgdmax", "a"]).is_some() {
        return;
    }
    let (q0, v0) = pts[0];
    // the first segment is the input capacitance at the test drain voltage
    let (dq1, dv1) = (pts[1].0 - q0, pts[1].1 - v0);
    if !(dv1 > 0.0 && dq1 > 0.0) {
        return;
    }
    let c1 = dq1 / dv1;
    // the plateau: the segments whose capacitance is far above the first one (or flat), in one run
    let cap = |k: usize| {
        let (dq, dv) = (pts[k + 1].0 - pts[k].0, pts[k + 1].1 - pts[k].1);
        if dv <= 1e-12 { f64::INFINITY } else { dq / dv }
    };
    let plateau: Vec<usize> = (1..pts.len() - 1).filter(|&k| cap(k) > 4.0 * c1).collect();
    let (Some(&ia), Some(&il)) = (plateau.first(), plateau.last()) else { return };
    if il + 1 >= pts.len() - 1 || plateau.len() != il - ia + 1 {
        // no segment after the plateau, or two separate runs
        return;
    }
    let ib = il + 1;
    let (qp, vp) = (pts[ib].0 - pts[ia].0, 0.5 * (pts[ia].1 + pts[ib].1));
    let (q_end, v_end) = pts[pts.len() - 1];
    // the segments before the plateau give the first slope better than the first segment alone
    let c1 = if ia > 1 { (pts[ia].0 - q0) / (pts[ia].1 - v0) } else { c1 };
    let vds = pr.or(&["qg_vds"], 48.0).abs();
    let vds_on = pr.or(&["qg_id"], 0.0).abs() * pr.or(&["rdson"], 0.0);
    let given_min = pr.get(&["cgdmin"]).is_some();
    let cmin = pr.get(&["cgdmin", "crss"]).unwrap_or(2e-11);
    if !(cmin > 0.0 && cmin < 0.9 * c1) {
        return;
    }
    let cgs = c1 - cmin;
    // plateau charge: the drain falls from vds to vds_on at vgs = vp
    let qp_of = |cmax: f64, a: f64| cgd_charge(vp - vds_on, vds, cmin, cmax, a) - cgd_charge(vp - vds, vds, cmin, cmax, a);
    let a_of = |cmax: f64| -> f64 { bisect(1e-4, 1e4, &|a| qp_of(cmax, a) - qp, false) };
    let end_of = |cmax: f64| cgs * v_end + cgd_charge(v_end - vds_on, vds, cmin, cmax, a_of(cmax)) - q_end;
    let cmax = bisect(cmin * 1.0001, 1e3 * c1, &end_of, true);
    let a = a_of(cmax);
    if cmax.is_finite() && a.is_finite() && cgs > 0.0 {
        for (k, v) in [("cgs", cgs), ("cgdmin", cmin), ("cgdmax", cmax), ("a", a)] {
            if k == "cgdmin" && given_min {
                continue;
            }
            pr.kv.push((k.into(), v));
        }
    }
}
