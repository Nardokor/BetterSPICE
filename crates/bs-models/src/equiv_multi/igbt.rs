//! IGBTs of the multi-pin family (`bspice models equiv --family multi`). They map onto the engine's `igbt` part (an n-MOSFET with
//! `vth` and `kp` in series with a collector diode whose drop is set by `vce_sat`, `devices/semi.rs`).
//!
//! The three pins are found by measurement (many IGBT libraries number them 71 72 74 or 1 2 3): the order for which the part
//! conducts with the gate high and blocks with the gate low is the collector, gate, emitter order. Then two DC sweeps in ngspice:
//! Ic(Vge) at Vce = 10 V and Ic(Vce) at Vge = 15 V (the gate may draw some DC current: macros with a gate-drive network do). `vth`, `kp` and `vce_sat` are fitted (Nelder-Mead on log-current error) to
//! both curves through the engine's own equations (level-1 channel, diode drop); the record keeps the RMS of the log error as `err`.
//! Capacitances are not measured (the live block's Cgs and Cgd stay zero), and the record says so.

use crate::fit_error::FitError;
use super::*;

/// Largest RMS error of ln(Ic) over both curves for a fit to be kept (0.5 = currents off by a factor 1.65 on average).
pub const MAX_IGBT_RMS: f64 = 0.5;
const IS_D: f64 = 1e-12;
const LAMBDA: f64 = 0.001;

/// Collector current the engine's `igbt` carries at `vge`, `vce`.
pub fn igbt_ic(vge: f64, vce: f64, vth: f64, kp: f64, n: f64) -> f64 {
    if vce <= 0.0 || vge <= vth {
        return 0.0;
    }
    let ic = |vds: f64| mos1_id(vge, vds, vth, kp, LAMBDA);
    let g = |vds: f64| {
        let i = ic(vds);
        vds + if i > 0.0 { n * VT * (i / IS_D + 1.0).ln() } else { 0.0 } - vce
    };
    let (mut lo, mut hi) = (0.0, vce);
    for _ in 0..60 {
        let m = 0.5 * (lo + hi);
        if g(m) > 0.0 {
            hi = m;
        } else {
            lo = m;
        }
    }
    ic(0.5 * (lo + hi))
}

/// `vce_sat` of the engine for a diode ideality `n` (its inverse: n = vce_sat * 0.6 / (VT ln(1/IS))).
pub fn vce_sat_of(n: f64) -> f64 {
    n * VT * (1.0 / IS_D).ln() / 0.6
}

#[derive(Clone, Debug)]
pub struct IgbtData {
    /// (Vge, Ic) at Vce = 10 V
    pub transfer: Vec<(f64, f64)>,
    /// (Vce, Ic) at Vge = 15 V
    pub output: Vec<(f64, f64)>,
}

#[derive(Clone, Debug)]
pub struct IgbtFit {
    pub vth: f64,
    pub kp: f64,
    pub vce_sat: f64,
    pub rms: f64,
    pub worst: f64,
}

fn residuals(d: &IgbtData, vth: f64, kp: f64, n: f64) -> Vec<f64> {
    let imax = d.transfer.iter().chain(&d.output).map(|p| p.1).fold(0.0f64, f64::max);
    let eps = 1e-3 * imax;
    let mut r = vec![];
    for &(vg, i) in &d.transfer {
        if i > 0.0 {
            r.push(((igbt_ic(vg, 10.0, vth, kp, n) + eps).ln() - (i + eps).ln()).clamp(-6.0, 6.0));
        }
    }
    for &(vc, i) in &d.output {
        if vc > 0.0 {
            r.push(((igbt_ic(15.0, vc, vth, kp, n) + eps).ln() - (i + eps).ln()).clamp(-6.0, 6.0));
        }
    }
    r
}

fn cost(d: &IgbtData, x: &[f64; 3]) -> f64 {
    let r = residuals(d, x[0], x[1].exp(), x[2].exp());
    if r.is_empty() {
        return f64::MAX;
    }
    r.iter().map(|v| v * v).sum::<f64>() / r.len() as f64
}

/// Fit `vth`, `kp`, `vce_sat` (Nelder-Mead on [vth, ln kp, ln n]).
pub fn fit_igbt(d: &IgbtData) -> Option<IgbtFit> {
    let imax = d.transfer.iter().chain(&d.output).map(|p| p.1).fold(0.0f64, f64::max);
    if !(imax > 1e-6) || !imax.is_finite() {
        return None;
    }
    // start: threshold where the transfer curve passes 1 % of its value at 15 V, kp from the current at 15 V
    let i15 = d.transfer.iter().find(|p| p.0 >= 15.0).map_or(imax, |p| p.1).max(1e-9);
    let vth0 = x_at_level(&d.transfer, 0.01 * i15).unwrap_or(4.0).clamp(0.5, 10.0);
    let kp0 = (2.0 * i15 / (15.0 - vth0).powi(2)).max(1e-6);
    let mut best: Option<([f64; 3], f64)> = None;
    for n0 in [0.8f64, 2.0, 4.0] {
        let mut s = vec![[vth0, kp0.ln(), n0.ln()], [vth0 + 1.0, kp0.ln(), n0.ln()], [vth0, kp0.ln() + 0.7, n0.ln()], [vth0, kp0.ln(), n0.ln() + 0.5]];
        let mut f: Vec<f64> = s.iter().map(|x| cost(d, x)).collect();
        for _ in 0..220 {
            let mut idx: Vec<usize> = (0..4).collect();
            idx.sort_by(|&a, &b| f[a].partial_cmp(&f[b]).unwrap_or(std::cmp::Ordering::Equal));
            s = idx.iter().map(|&k| s[k]).collect();
            f = idx.iter().map(|&k| f[k]).collect();
            let c: Vec<f64> = (0..3).map(|j| (s[0][j] + s[1][j] + s[2][j]) / 3.0).collect();
            let pt = |t: f64| [c[0] + t * (s[3][0] - c[0]), c[1] + t * (s[3][1] - c[1]), c[2] + t * (s[3][2] - c[2])];
            let xr = pt(-1.0);
            let fr = cost(d, &xr);
            if fr < f[0] {
                let xe = pt(-2.0);
                let fe = cost(d, &xe);
                if fe < fr {
                    s[3] = xe;
                    f[3] = fe;
                } else {
                    s[3] = xr;
                    f[3] = fr;
                }
            } else if fr < f[2] {
                s[3] = xr;
                f[3] = fr;
            } else {
                let xc = pt(if fr < f[3] { -0.5 } else { 0.5 });
                let fc = cost(d, &xc);
                if fc < f[3].min(fr) {
                    s[3] = xc;
                    f[3] = fc;
                } else {
                    for k in 1..4 {
                        for j in 0..3 {
                            s[k][j] = s[0][j] + 0.5 * (s[k][j] - s[0][j]);
                        }
                        f[k] = cost(d, &s[k]);
                    }
                }
            }
        }
        let k = (0..4).min_by(|&a, &b| f[a].partial_cmp(&f[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
        if best.as_ref().is_none_or(|b| f[k] < b.1) {
            best = Some((s[k], f[k]));
        }
    }
    let (x, c) = best?;
    let r = residuals(d, x[0], x[1].exp(), x[2].exp());
    let worst = r.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    Some(IgbtFit { vth: x[0], kp: x[1].exp(), vce_sat: vce_sat_of(x[2].exp()), rms: c.sqrt(), worst })
}

fn guess_order(names: &[String]) -> Vec<[usize; 3]> {
    let mut v = vec![];
    for a in 0..3 {
        for b in 0..3 {
            for c in 0..3 {
                if a != b && b != c && a != c {
                    v.push([a, b, c]);
                }
            }
        }
    }
    let up: Vec<String> = names.iter().map(|n| n.to_ascii_uppercase()).collect();
    let score = |o: &[usize; 3]| {
        let hit = |k: usize, c: &[&str]| c.contains(&up[k].as_str()) as i32;
        hit(o[0], &["C", "COL", "COLLECTOR", "ANO", "A", "1"]) + hit(o[1], &["G", "GATE", "2"]) + hit(o[2], &["E", "EMITTER", "KAT", "K", "3"])
    };
    v.sort_by_key(|o| -score(o));
    v
}

/// Signal pins of an IGBT: exactly three pins, none a supply or ground.
pub fn igbt_pins(names: &[String]) -> bool {
    names.len() == 3 && names.iter().all(|n| !matches!(role(n), Role::Ground | Role::Supply) && !is_nc_name(n))
}

fn nodes_for(rig: &mut PinRig, o: [usize; 3]) {
    rig.nodes = vec!["0".into(); 3];
    rig.nodes[o[0]] = "c".into();
    rig.nodes[o[1]] = "g".into();
    rig.nodes[o[2]] = "0".into();
}

/// Find the collector / gate / emitter order and measure the two sweeps. Ok(Err(why)) when no order conducts like an IGBT.
pub fn measure_igbt(rig: &mut PinRig, names: &[String]) -> Result<Result<([usize; 3], IgbtData), String>, NgFail> {
    if rig.gentle {
        return measure_ramped(rig, names);
    }
    let mut best: Option<([usize; 3], f64)> = None;
    let mut last = String::new();
    for o in guess_order(names) {
        nodes_for(rig, o);
        let run = |rig: &mut PinRig, vg: f64| -> Result<(f64, f64), NgFail> {
            let p = rig.run("igbt pins", &["VC c 0 DC 5".into(), format!("VG g 0 DC {vg}")], ".op")?;
            let i = |n: &str| p.get(n).and_then(|v| v.first().copied()).unwrap_or(0.0);
            Ok((-i("i(vc)"), i("i(vg)").abs()))
        };
        let (on, ig) = match run(rig, 15.0) {
            Ok(x) => x,
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(e) => {
                last = e.message.chars().take(140).collect();
                continue;
            }
        };
        let off = match run(rig, 0.0) {
            Ok(x) => x.0,
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => continue,
        };
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
            eprintln!("igbt order {o:?}: on {on:e} off {off:e} ig {ig:e}");
        }
        last = format!("best order: on {on:.3e} A, off {off:.3e} A, gate {ig:.1e} A");
        if on > 1e-3 && ig < 5e-3 && ig < 0.05 * on && on > 100.0 * off.abs().max(1e-9) {
            let score = on / off.abs().max(1e-9);
            if best.as_ref().is_none_or(|b| score > b.1) {
                best = Some((o, score));
            }
        }
    }
    let Some((o, _)) = best else { return Ok(Err(format!("igbt-pins: no order of the three pins conducts with the gate at 15 V and blocks at 0 V ({last})"))) };
    nodes_for(rig, o);
    let tr = rig.run("igbt transfer", &["VC c 0 DC 10".into(), "VG g 0 DC 0".into()], ".dc VG 0 20 0.25")?;
    let ou = rig.run("igbt output", &["VC c 0 DC 0".into(), "VG g 0 DC 15".into()], ".dc VC 0 10 0.05")?;
    let col = |p: &Plot| -> Result<Vec<(f64, f64)>, NgFail> {
        let i = p.get("i(vc)").ok_or_else(|| nofail("no collector current in the sweep"))?;
        Ok(p.x.iter().copied().zip(i.iter().map(|v| -v)).collect())
    };
    let data = IgbtData { transfer: col(&tr)?, output: col(&ou)? };
    // BSPICE_COMB_DUMP: the sweeps at a few points, for the live-view proof (id is written by the caller's tag: names only here)
    if let Some(d) = std::env::var_os("BSPICE_COMB_DUMP") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d) {
            for vg in [6.0, 8.0, 10.0, 12.0, 15.0, 18.0] {
                if let Some(pt) = data.transfer.iter().find(|p| (p.0 - vg).abs() < 1e-6) {
                    let _ = writeln!(f, "IGBT	{}	{vg}	10	{:e}", names.join(","), pt.1);
                }
            }
            for vc in [0.5, 1.0, 1.5, 2.0, 3.0, 5.0] {
                if let Some(pt) = data.output.iter().find(|p| (p.0 - vc).abs() < 1e-6) {
                    let _ = writeln!(f, "IGBT	{}	15	{vc}	{:e}", names.join(","), pt.1);
                }
            }
        }
    }
    Ok(Ok((o, data)))
}

/// Gate voltages of the collector ramps that stand in for a gate ramp ngspice cannot finish.
const RAMP_GATES: [f64; 11] = [2.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 12.0, 15.0, 18.0, 20.0];

/// The bench of [`measure_igbt`] for a model ngspice cannot start at 15 V on the gate: slow ramps from the unpowered
/// state, 1 V/ms on the collector at Vge 15 V, then 2 V/ms on the gate from 20 V down at Vce 10 V. At that rate 10 nF
/// carry 20 uA, so the currents are the static ones; they are read at the points of the static sweeps. Where the gate ramp
/// does not finish, one collector ramp per gate voltage gives the transfer curve, with the weight of the full one.
fn measure_ramped(rig: &mut PinRig, names: &[String]) -> Result<Result<([usize; 3], IgbtData), String>, NgFail> {
    let grid = |n: usize, top: f64| (0..=n).map(move |k| top * k as f64 / n as f64);
    let collector = "VC c 0 PWL(0 0 0.2m 0 10.2m 10)".to_string();
    let mut last = String::from("no order was tried");
    for o in guess_order(names) {
        nodes_for(rig, o);
        let both = rig.run("igbt ramps", &[collector.clone(), "VG g 0 PWL(0 0 0.1m 15 10.2m 15 10.4m 20 20.4m 0)".into()], ".tran 20u 20.4m 0 20u uic");
        let (transfer, output, gate) = match both {
            Ok(p) => {
                let down: Vec<(f64, f64)> = ramp(&p, "v(g)", 10.4e-3, 20.4e-3)?.into_iter().rev().collect();
                let ig = ramp_gate(&p, 10.0e-3);
                (at_points(&down, grid(80, 20.0)), at_points(&ramp(&p, "v(c)", 0.2e-3, 10.2e-3)?, grid(200, 10.0)), ig)
            }
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(e) => {
                last = e.message.chars().take(140).collect();
                let mut one = |rig: &mut PinRig, vg: f64| -> Result<Plot, NgFail> { rig.run("igbt collector ramp", &[collector.clone(), format!("VG g 0 PWL(0 0 0.1m {vg})")], ".tran 20u 10.2m 0 20u uic") };
                let p = match one(rig, 15.0) {
                    Ok(p) => p,
                    Err(e) if e.fatal || rig.dead => return Err(e),
                    Err(_) => continue,
                };
                let output = at_points(&ramp(&p, "v(c)", 0.2e-3, 10.2e-3)?, grid(200, 10.0));
                let mut transfer = vec![];
                for vg in RAMP_GATES {
                    let p = if vg == 15.0 { None } else { Some(one(rig, vg)?) };
                    let i = match &p {
                        Some(p) => ramp(p, "v(c)", 0.2e-3, 10.2e-3)?.last().map_or(0.0, |q| q.1),
                        None => output.last().map_or(0.0, |q| q.1),
                    };
                    transfer.extend(std::iter::repeat_n((vg, i), 81 / RAMP_GATES.len()));
                }
                (transfer, output, ramp_gate(&p, 10.0e-3))
            }
        };
        let near = |x: f64| transfer.iter().min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs())).map_or(0.0, |q| q.1);
        let (on, off) = (near(15.0), near(0.0));
        last = format!("best order: on {on:.3e} A, off {off:.3e} A, gate {gate:.1e} A");
        if on > 1e-3 && gate < 5e-3 && gate < 0.05 * on && on > 100.0 * off.abs().max(1e-9) {
            return Ok(Ok((o, IgbtData { transfer, output })));
        }
    }
    Ok(Err(format!("igbt-pins: no order of the three pins conducts with the gate at 15 V and blocks at 0 V ({last})")))
}

/// The gate current of a ramp run at time `t`, amperes.
fn ramp_gate(p: &Plot, t: f64) -> f64 {
    let k = p.x.iter().position(|&x| x >= t).unwrap_or(0);
    p.get("i(vg)").and_then(|i| i.get(k).copied()).unwrap_or(0.0).abs()
}

/// (voltage of the ramped node, collector current) between two times of a ramp run.
fn ramp(p: &Plot, node: &str, t0: f64, t1: f64) -> Result<Vec<(f64, f64)>, NgFail> {
    let (Some(v), Some(i)) = (p.get(node), p.get("i(vc)")) else { return Err(nofail("no collector current in the ramp")) };
    Ok((0..p.x.len().min(v.len()).min(i.len())).filter(|&k| p.x[k] >= 0.999 * t0 && p.x[k] <= 1.001 * t1).map(|k| (v[k], -i[k])).collect())
}

/// A rising curve at the given voltages, read between its two neighbours.
fn at_points(c: &[(f64, f64)], at: impl Iterator<Item = f64>) -> Vec<(f64, f64)> {
    let mut k = 0;
    let mut out = vec![];
    for x in at {
        while k + 2 < c.len() && c[k + 1].0 < x {
            k += 1;
        }
        let (Some(a), Some(b)) = (c.get(k), c.get(k + 1)) else { break };
        let f = if b.0 > a.0 { ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 0.0 };
        out.push((x, current_between(a.1, b.1, f)));
    }
    out
}

/// The reason an IGBT fit is over its limit (None when it is within it).
pub fn igbt_fit_problem(f: &IgbtFit) -> Option<String> {
    (f.rms > MAX_IGBT_RMS).then(|| format!("igbt-no-fit: the best engine IGBT is off by {:.2} (RMS of ln Ic) over the transfer and output curves (limit {MAX_IGBT_RMS})", f.rms))
}

pub fn igbt_record(job: &EquivJob, order: [usize; 3], f: &IgbtFit, d: &IgbtData) -> Result<EquivOut, FitError> {
    match igbt_fit_problem(f) {
        Some(m) => Err(m.into()),
        None => Ok(igbt_record_any(job, order, f, d)),
    }
}

/// The record for a measured and fitted IGBT even when it misses its limit: `limit` is set and `over_limit` says so,
/// so the automatic run can keep the best candidate and `models equiv` can refuse it as before.
pub fn igbt_record_any(job: &EquivJob, order: [usize; 3], f: &IgbtFit, d: &IgbtData) -> EquivOut {
    let mut p: BTreeMap<String, f64> = BTreeMap::new();
    p.insert("vth".into(), sig(f.vth));
    p.insert("kp".into(), sig(f.kp));
    p.insert("vce_sat".into(), sig(f.vce_sat));
    let ic_at = |pts: &[(f64, f64)], x: f64| pts.iter().min_by(|a, b| (a.0 - x).abs().partial_cmp(&(b.0 - x).abs()).unwrap()).map_or(0.0, |p| p.1);
    let how = format!(
        "IGBT: threshold {:.2} V, KP {} A/V², Vce(sat) parameter {:.2} V (engine `igbt`: n-channel MOSFET in series with a collector diode). Fitted to the vendor model's Ic(Vge) at Vce 10 V and Ic(Vce) at Vge 15 V, ln(Ic) within {:.2} RMS (worst {:.2}). Vendor Ic {}A at 15 V / 10 V. Gate capacitances are not measured (zero in the live block), no tail current, no thermal behaviour",
        f.vth,
        eng(f.kp).trim(),
        f.vce_sat,
        f.rms,
        f.worst,
        eng(ic_at(&d.transfer, 15.0))
    );
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "igbt".into(),
        equiv: Some(json!({ "type": "igbt", "p": p, "pins": order })),
        err: sig(f.rms),
        max: sig(f.worst),
        band: (0.0, 0.0),
        limit: MAX_IGBT_RMS,
        over_limit: f.rms > MAX_IGBT_RMS,
        how,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fit_returns_its_own_parameters() {
        let (vth, kp, n) = (5.0, 2.0, 1.4);
        let transfer: Vec<(f64, f64)> = (0..=80).map(|k| k as f64 * 0.25).map(|v| (v, igbt_ic(v, 10.0, vth, kp, n))).collect();
        let output: Vec<(f64, f64)> = (0..=200).map(|k| k as f64 * 0.05).map(|v| (v, igbt_ic(15.0, v, vth, kp, n))).collect();
        let f = fit_igbt(&IgbtData { transfer, output }).expect("fit");
        assert!(f.rms < 0.05, "{f:?}");
        assert!((f.vth - 5.0).abs() < 0.3, "{f:?}");
        assert!((f.vce_sat / vce_sat_of(1.4) - 1.0).abs() < 0.2, "{f:?}");
    }

    #[test]
    fn collector_current_falls_to_zero_below_threshold_and_rises_with_vce() {
        assert_eq!(igbt_ic(3.0, 5.0, 5.0, 1.0, 1.0), 0.0);
        assert!(igbt_ic(10.0, 2.0, 5.0, 1.0, 1.0) > igbt_ic(10.0, 1.0, 5.0, 1.0, 1.0));
    }

    #[test]
    fn the_ramped_bench_reads_the_same_curves_as_the_static_one() {
        let lib = "* t\n.subckt QX C G E\nM1 d G E E NX W=1 L=1\nD1 C d DX\nCG G E 2n\nCC C G 100p\nRL C E 1g\n.model NX NMOS(level=1 vto=5 kp=8)\n.model DX D(is=1e-12 n=1.2)\n.ends\n.end\n";
        let mut l = crate::parse::Library::new();
        l.load_text(std::path::Path::new("mem/q.lib"), lib);
        let i = l.find_subckt("QX", None).unwrap();
        let deck = crate::deck::closure(&l, crate::parse::DefRef::Subckt(i));
        let mut data = vec![];
        for gentle in [false, true] {
            let mut rig = PinRig { deck: &deck, mode: crate::ng::Mode::Native, model: "QX".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(25), dead: false, params: vec![], gentle };
            data.push(measure_igbt(&mut rig, &["C", "G", "E"].map(String::from)).unwrap().unwrap());
        }
        assert_eq!(data[0].0, data[1].0);
        // in the measure of the fit: ln of the current over a floor of 0.1 % of the largest
        let eps = 1e-3 * data[0].1.transfer.iter().map(|p| p.1).fold(0.0, f64::max);
        for (a, b) in [(&data[0].1.transfer, &data[1].1.transfer), (&data[0].1.output, &data[1].1.output)] {
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(b) {
                assert!((x.0 - y.0).abs() < 1e-6 && ((x.1 + eps) / (y.1 + eps)).ln().abs() < 0.02, "{x:?} {y:?}");
            }
        }
    }

    #[test]
    fn three_plain_pins_are_an_igbt() {
        assert!(igbt_pins(&["71".into(), "72".into(), "74".into()]));
        assert!(!igbt_pins(&["C".into(), "G".into(), "VCC".into()]));
    }
}
