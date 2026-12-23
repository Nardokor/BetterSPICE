//! AC switches with a gate (`thyristor`): the ACS and ACST series, pins `A G K`. They map onto the engine's `triac`.
//!
//! Every bench is a slow transient from the unpowered state, for each polarity of the main terminals:
//!
//! * the gate current rises to 100 mA at +/-12 V behind 20 Ohm, once per gate polarity. The current at which the part
//!   turns on is the trigger current of that quadrant, and a quadrant that never turns on is left out of `quadrants`;
//! * a gate pulse turns the part on and the main current goes up to 1.4 A and down to zero: the on-state voltage as a
//!   threshold and a resistance, and the holding current;
//! * the main voltage rises to 2 kV behind 20 kOhm with the gate open: the breakover voltage.
//!
//! The engine's part has a holding current per direction, and one trigger current, one breakover voltage and one on-state
//! line for both. The error is the largest distance of any measured figure from that one value.

use super::*;

/// Largest distance of a measured figure from the one the live part has for it.
const MAX_THYRISTOR_ERR: f64 = 0.25;
/// End of the gate current ramp, amperes.
const GATE_TOP: f64 = 0.1;

/// The pins (main terminal 1, main terminal 2, gate) of an AC switch of the ACS and ACST series.
fn ac_switch(mpn: &str, pins: &[String]) -> Option<[usize; 3]> {
    let at = |n: &str| pins.iter().position(|p| p.trim().eq_ignore_ascii_case(n));
    let m = mpn.trim().to_ascii_uppercase();
    let series = m.strip_prefix("ACST").or_else(|| m.strip_prefix("ACS")).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    (series && pins.len() == 3).then_some(())?;
    Some([at("K")?, at("A")?, at("G")?])
}

/// What the benches read. Index 0 is a positive main voltage, 1 a negative one.
#[derive(Clone, Debug, Default)]
struct Figures {
    /// (quadrant 1 to 4, trigger current, gate voltage there)
    fired: Vec<(u8, f64, f64)>,
    /// (main current, main voltage) while on, both as magnitudes
    on: Vec<(f64, f64)>,
    hold: Vec<f64>,
    breakover: Vec<f64>,
}

fn magnitudes(p: &Plot, name: &str) -> Result<Vec<f64>, NgFail> {
    Ok(p.get(name).ok_or_else(|| nofail("a thyristor bench has no trace for a pin"))?.iter().map(|x| x.abs()).collect())
}

/// The current at which the part goes off while the source lowers it by `slope` (A/s) from `t0` on: the start of the first
/// stretch of 1 ms in which it falls by more than half and by more than three times what the source takes away.
fn drop_out(t: &[f64], i: &[f64], t0: f64, slope: f64) -> Option<f64> {
    let mut j = t.iter().position(|&x| x > t0)?;
    for n in j..t.len().min(i.len()) {
        while t[n] - t[j] > 1e-3 {
            j += 1;
        }
        if i[j] - i[n] > (0.5 * i[j]).max(3e-3 * slope) {
            // steps of the fall itself, back to the last one that follows the source
            let start = (j + 1..=n).find(|&m| i[m - 1] - i[m] > 3.0 * slope * (t[m] - t[m - 1])).unwrap_or(j + 1);
            return Some(i[start - 1]);
        }
    }
    None
}

fn measure(rig: &mut PinRig, [k, a, g]: [usize; 3]) -> Result<Figures, NgFail> {
    let mut f = Figures::default();
    rig.nodes = vec!["0".into(); 3];
    rig.nodes[a] = "a".into();
    rig.nodes[g] = "g".into();
    rig.nodes[k] = "0".into();
    for (s, quads) in [(1.0, [(1u8, 1.0), (2, -1.0)]), (-1.0, [(4, 1.0), (3, -1.0)])] {
        let mut gate = None;
        for (q, sg) in quads {
            let src = [format!("VA s 0 PWL(0 0 1m {})", 12.0 * s), "RA s a 20".into(), format!("IG 0 g PWL(0 0 2m 0 12m {})", GATE_TOP * sg)];
            let p = rig.run("thyristor trigger", &src, ".tran 20u 12m 0 20u uic")?;
            let (i, vg) = (magnitudes(&p, "i(va)")?, magnitudes(&p, "v(g)")?);
            if let Some(n) = (0..p.x.len().min(i.len())).find(|&n| i[n] > 0.3) {
                let ig = GATE_TOP * (p.x[n] - 2e-3) / 10e-3;
                if ig <= 0.0 {
                    return Err(nofail("the thyristor conducts at 12 V without a gate current"));
                }
                f.fired.push((q, ig, vg.get(n).copied().unwrap_or(0.0)));
                gate = Some((sg, ig));
            }
        }
        let Some((sg, ig)) = gate else { continue };
        let ig = sg * (4.0 * ig).min(GATE_TOP);
        let src = [
            // 0.5 mA per ms at the end: a model that turns off with a delay still reads its static holding current
            format!("VA s 0 PWL(0 0 1m {} 10m {0} 30m {} 45m {} 275m {})", 12.0 * s, 30.0 * s, 3.0 * s, 0.7 * s),
            "RA s a 20".into(),
            format!("IG 0 g PWL(0 0 2m 0 2.1m {ig} 5m {ig} 5.1m 0)"),
        ];
        let p = rig.run("thyristor on-state", &src, ".tran 200u 275m 0 200u uic")?;
        let (i, v) = (magnitudes(&p, "i(va)")?, magnitudes(&p, "v(a)")?);
        let n = p.x.len().min(i.len()).min(v.len());
        f.on.extend((0..n).filter(|&n| p.x[n] > 30e-3 && p.x[n] < 45e-3 && i[n] > 0.15).map(|n| (i[n], v[n])));
        f.hold.extend(drop_out(&p.x[..n], &i, 45e-3, (3.0 - 0.7) / 230e-3 / 20.0));
        let src = [format!("VA s 0 PWL(0 0 40m {})", 2000.0 * s), "RA s a 20k".into(), "RG g 0 1meg".into()];
        let p = rig.run("thyristor breakover", &src, ".tran 50u 40m 0 50u uic")?;
        f.breakover.push(magnitudes(&p, "v(a)")?.into_iter().fold(0.0, f64::max));
    }
    Ok(f)
}

/// The middle of a set of figures (geometric) and the largest distance of one of them from it.
fn middle(x: impl Iterator<Item = f64> + Clone) -> (f64, f64) {
    let (lo, hi) = x.fold((f64::MAX, 0.0f64), |(a, b), v| (a.min(v), b.max(v)));
    let m = (lo * hi).sqrt();
    (m, if m > 0.0 { hi / m - 1.0 } else { 1.0 })
}

/// Threshold and resistance of the on-state, and the largest relative distance of a point from the line.
fn line(on: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = on.len() as f64;
    let (si, sv) = on.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (sii, siv) = on.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0 * p.0, a.1 + p.0 * p.1));
    let r = (n * siv - si * sv) / (n * sii - si * si);
    let v0 = (sv - r * si) / n;
    (r > 0.0 && v0 > 0.0).then(|| (v0, r, on.iter().map(|&(i, v)| ((v0 + r * i) / v - 1.0).abs()).fold(0.0, f64::max)))
}

fn record(job: &EquivJob, pins: [usize; 3], f: &Figures) -> Option<EquivOut> {
    let (igt, e_igt) = middle(f.fired.iter().map(|q| q.1));
    let (vbo, e_vbo) = middle(f.breakover.iter().copied());
    let (v0, r, e_on) = line(&f.on)?;
    let vgt = f.fired.iter().map(|q| q.2).fold(0.0, f64::max);
    let [ih, ih_neg] = f.hold[..] else { return None };
    if !(igt > 0.0 && vbo > 0.0 && vgt > 0.0) {
        return None;
    }
    let mut quads: Vec<u8> = f.fired.iter().map(|q| q.0).collect();
    quads.sort_unstable();
    let quads: String = quads.iter().map(u8::to_string).collect();
    // the engine's on-state is 0.7 vtm + 0.3 vtm / itm * i
    let vtm = v0 / 0.7;
    let err = e_igt.max(e_vbo).max(e_on);
    let how = format!(
        "AC switch: triggers at {} mA in quadrants {quads}, holds down to {} mA and {} mA, on-state {} V and {} ohm, breakover {} V. Measured on the vendor model.",
        sig(igt * 1e3),
        sig(ih * 1e3),
        sig(ih_neg * 1e3),
        sig(v0),
        sig(r),
        sig(vbo)
    );
    Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "thyristor".into(),
        equiv: Some(json!({ "type": "triac", "p": { "igt": sig(igt), "ih": sig(ih), "ih_neg": sig(ih_neg), "vtm": sig(vtm), "itm": sig(0.3 * vtm / r), "vgt": sig(vgt), "vdrm": sig(vbo), "quadrants": quads }, "pins": pins })),
        err: sig(err),
        max: sig(err),
        limit: MAX_THYRISTOR_ERR,
        over_limit: err > MAX_THYRISTOR_ERR,
        how,
        ..Default::default()
    })
}

pub struct ThyristorFamily;

impl Family for ThyristorFamily {
    fn name(&self) -> &'static str {
        "thyristor"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        job.mode == "multi" && ac_switch(&job.mpn, pins).is_some()
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some(p) = ac_switch(&job.mpn, pins) else { return Ok(None) };
        match measure(rig, p) {
            Ok(f) => {
                let o = record(job, p, &f);
                if o.is_none() {
                    *why = Some(format!("thyristor: not every figure was found: quadrants {:?}, holding {:?}", f.fired.iter().map(|q| q.0).collect::<Vec<_>>(), f.hold));
                }
                Ok(o)
            }
            Err(e) if e.fatal || rig.dead => Err(e),
            Err(e) => {
                *why = Some(format!("thyristor: {}", e.message.chars().take(160).collect::<String>()));
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pins_of_an_ac_switch() {
        let p = ["A", "G", "K"].map(String::from);
        assert_eq!(ac_switch("ACST410-8", &p), Some([2, 0, 1]));
        // a triode and an amplifier have these pins or that prefix
        assert_eq!(ac_switch("12AX7", &p), None);
        assert_eq!(ac_switch("ACSL-6210", &p), None);
    }

    /// The part follows the source down to 5 mA and then goes off, at once or over 0.6 ms; a part that never goes off has no
    /// holding current.
    #[test]
    fn the_holding_current_is_where_the_part_leaves_the_source() {
        let t: Vec<f64> = (0..5000).map(|k| 45e-3 + 50e-6 * k as f64).collect();
        let line = |t: f64| 0.12 - 0.5 * (t - 45e-3);
        for tau in [1e-9, 0.2e-3] {
            let off = 45e-3 + (0.12 - 5e-3) / 0.5;
            let i: Vec<f64> = t.iter().map(|&t| if t <= off { line(t) } else { 5e-3 * (-(t - off) / tau).exp() }).collect();
            let ih = drop_out(&t, &i, 45e-3, 0.5).expect("goes off");
            assert!((ih - 5e-3).abs() < 0.1e-3, "tau {tau}: {ih}");
        }
        let i: Vec<f64> = t.iter().map(|&t| line(t).max(0.0)).collect();
        assert_eq!(drop_out(&t, &i, 45e-3, 0.5), None);
    }

    #[test]
    fn a_figure_that_differs_by_polarity_is_the_error() {
        let (m, e) = middle([10e-3, 10e-3, 14.4e-3].into_iter());
        assert!((m - 12e-3).abs() < 1e-9 && (e - 0.2).abs() < 1e-9);
        let on: Vec<(f64, f64)> = [0.2, 0.8, 1.4].iter().map(|&i| (i, 0.88 + 0.33 * i)).collect();
        let (v0, r, e) = line(&on).unwrap();
        assert!((v0 - 0.88).abs() < 1e-9 && (r - 0.33).abs() < 1e-9 && e < 1e-9);
    }
}
