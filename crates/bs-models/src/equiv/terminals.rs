//! Parts that have two terminals although their pin list has one, or more than two:
//!
//! * **one pin** (a pull-up, a terminated ECL load, a leak to ground, an inductor core): the second terminal is the
//!   circuit ground inside the model. The part is measured from its pin to ground and the live record is a `multi`
//!   whose last unit pin is the circuit ground. A pin that sits at its own voltage behind a resistance (a pull-up to
//!   VCC, a load to -2 V) is that voltage source and that resistor.
//! * **a diode with temperature pins** (`ANODE KATODE TCASE TREF`, `ANODE KATODE TCASE TJ`: SiC diodes with a thermal
//!   model): measured between anode and cathode with every temperature pin held at 25 degrees, as the MOSFET bench
//!   does. The live diode runs at that temperature.
//!
//! The benches and limits are those of the two-terminal parts (`equiv.rs`).

use crate::fit_error::FitError;
use super::*;
use crate::equiv_multi::Family;
use crate::equiv_multi::PinRig;

/// Temperature every thermal pin is held at (degrees, one volt each).
const T_PIN: f64 = 25.0;
/// Resistance between the temperature source and a pin: a model that drives the pin itself (`VREF TREF 0 25`) then has
/// no loop of voltage sources.
const T_PIN_R: f64 = 1.0;
/// Largest deviation of the current from a straight line, relative to the largest current of the sweep, for a pin to be
/// a voltage source behind a resistor.
const MAX_LINE_ERR: f64 = 0.01;

/// The part's own voltage and resistance at its pin (V, Ohm, worst deviation), from the I-V curve at the pin. None when
/// the curve is not a straight line that crosses zero current away from 0 V.
fn source_of(iv: &Iv) -> Option<(f64, f64, f64)> {
    let n = iv.v.len() as f64;
    if n < 3.0 {
        return None;
    }
    let (mv, mi) = (iv.v.iter().sum::<f64>() / n, iv.i.iter().sum::<f64>() / n);
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (&v, &i) in iv.v.iter().zip(&iv.i) {
        sxy += (v - mv) * (i - mi);
        sxx += (v - mv) * (v - mv);
    }
    let g = sxy / sxx.max(1e-300);
    let imax = iv.i.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    if !(g > 1e-12) || imax < 1e-9 {
        return None;
    }
    let v0 = mv - mi / g;
    let worst = iv.v.iter().zip(&iv.i).map(|(&v, &i)| (i - g * (v - v0)).abs()).fold(0.0_f64, f64::max) / imax;
    (worst <= MAX_LINE_ERR && v0.abs() > 1e-3).then_some((v0, 1.0 / g, worst))
}

/// Measure a one-pin part from its pin to the circuit ground.
pub(super) fn measure_one_pin(job: &EquivJob, rig: &mut Rig) -> Result<EquivOut, NgFail> {
    // the pin's own voltage first: a varistor or a diode is no straight line, a passive part has none
    let t = rig.timeout;
    rig.timeout = Duration::from_secs(4);
    let iv = rig.dc(-6.0, 6.0, 0.25);
    rig.timeout = t;
    if let Ok(Some((v0, r, worst))) = iv.map(|iv| source_of(&iv)) {
        let z = rig.ac()?;
        let flat = z.z.iter().map(|z| (z.abs() / r - 1.0).abs()).fold(0.0_f64, f64::max);
        if flat > MAX_Z_RMS {
            return Ok(EquivOut::rejected(job, "z-no-match", format!("the pin sits at {} V behind {} Ohm, but its impedance changes with frequency", fmt_num(sig(v0)), fmt_num(sig(r)))));
        }
        let mut o = EquivOut::fitted(
            job,
            Fit { ty: "res", p: BTreeMap::new(), err: flat.max(worst), max: flat.max(worst), band: (AC_F1, AC_F2), pins: vec![0, 1], how: format!("{}V behind {}Ohm at the pin, within {} from -6 V to 6 V and over the AC sweep", eng(v0), eng(r), within(flat.max(worst))) },
        );
        o.family = "source".into();
        o.equiv = Some(json!({ "type": "multi", "p": {}, "nodes": 1, "units": [
            { "type": "vdc", "p": { "v": sig(v0) }, "pins": [1, 2] },
            { "type": "res", "p": { "r": sig(r) }, "pins": [0, 1] }
        ] }));
        return Ok(o);
    }
    Ok(to_ground(measure(job, rig)?))
}

/// A two-terminal record as the record of a one-pin part: unit pin 0 is the pin and unit pin 1 the circuit ground (the
/// index after the box's one pin).
fn to_ground(mut o: EquivOut) -> EquivOut {
    if let Some(e) = o.equiv.take() {
        let pins = e.get("pins").cloned().unwrap_or_else(|| json!([0, 1]));
        o.equiv = Some(json!({ "type": "multi", "p": {}, "units": [{ "type": e["type"], "p": e["p"], "pins": pins }] }));
        o.how += ", from the pin to the circuit ground";
    }
    o
}

/// A temperature pin of a thermal model, by its name.
fn thermal_pin(name: &str) -> bool {
    let u = name.trim().to_ascii_uppercase();
    crate::equiv_multi::role(name) == crate::equiv_multi::Role::Thermal || matches!(u.as_str(), "TREF" | "TJ" | "TVJ" | "TSINK" | "TAMBIENT" | "THS")
}

/// Anode, cathode and the temperature pins of a diode with a thermal model; None for any other pin list.
fn diode_pins(names: &[String]) -> Option<(usize, usize, Vec<usize>)> {
    let up: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let one = |set: &[&str]| -> Option<usize> {
        let hits: Vec<usize> = (0..up.len()).filter(|&i| set.contains(&up[i].as_str())).collect();
        (hits.len() == 1).then(|| hits[0])
    };
    let a = one(&["ANODE", "ANO", "A", "AN"])?;
    let k = one(&["CATHODE", "KATODE", "KATHODE", "KAT", "K", "CAT"])?;
    let th: Vec<usize> = (0..up.len()).filter(|&i| i != a && i != k).collect();
    (!th.is_empty() && th.iter().all(|&i| thermal_pin(&names[i]))).then_some((a, k, th))
}

/// Sweep segments of a diode bench (start, stop, step), the next one while the part carries less than 1 A. A thermal SiC
/// model takes about 0.1 s for a point, so a segment stays near 100 points.
const DIODE_FORWARD: [(f64, f64, f64); 2] = [(0.0, 2.0, 0.02), (2.0, 6.0, 0.05)];
const DIODE_REVERSE: [(f64, f64, f64); 3] = [(0.0, -60.0, -1.0), (-60.0, -600.0, -10.0), (-600.0, -1500.0, -20.0)];

/// A diode the pin names already announce: the I-V curve, the diode fit and the zero-bias capacitance of the two-terminal
/// bench, without its looks for a clamp and a passive part (they allow a model 4 s, and a thermal SiC model takes longer
/// for one operating point). Ok(Err(reason)) when it conducts the wrong way or misses the diode limit.
fn measure_diode(job: &EquivJob, rig: &mut Rig) -> Result<Result<EquivOut, FitError>, NgFail> {
    let c = zero_bias_c(rig);
    let mut iv = Iv::default();
    for branch in [&DIODE_FORWARD[..], &DIODE_REVERSE[..]] {
        for (k, &(a, b, step)) in branch.iter().enumerate() {
            let part = match rig.dc(a, b, step) {
                Ok(p) => p,
                // no solution at hundreds of volts: the curve ends there
                Err(f) if k > 0 && !f.fatal => break,
                Err(f) => return Err(f),
            };
            let imax = part.i.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            iv.v.extend(part.v);
            iv.i.extend(part.i);
            if imax >= 1.0 {
                break;
            }
        }
    }
    let (pos, neg) = branches(&iv);
    let Some(mut f) = fit_diode(&pos, &neg) else {
        return Ok(Err("too few points between 10 uA and 1 A to fit IS, N and RS".into()));
    };
    if let Some(c) = c {
        f.p.insert("cj0".into(), sig(c));
        f.how += &format!(", CJ0 {}F at zero bias", eng(c));
    }
    if f.err > MAX_I_ERR {
        return Ok(Err(format!("the best diode is off by {:.0} % in current between 1 mA and 100 mA", f.err * 100.0).into()));
    }
    Ok(Ok(EquivOut::fitted(job, f)))
}

/// Diodes with temperature pins (`thermal-diode`).
pub struct ThermalDiodeFamily;

impl Family for ThermalDiodeFamily {
    fn name(&self) -> &'static str {
        "thermal-diode"
    }

    fn applies(&self, _job: &EquivJob, pins: &[String]) -> bool {
        diode_pins(pins).is_some()
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some((a, k, th)) = diode_pins(pins) else { return Ok(None) };
        let xnodes = (0..pins.len()).map(|i| if i == a { "a".to_string() } else if i == k { "0".to_string() } else { format!("th{i}") }).collect();
        let mut extra = vec![format!("Vtamb tamb 0 {T_PIN}")];
        extra.extend(th.iter().map(|i| format!("Rth{i} th{i} tamb {T_PIN_R}")));
        let mut two = Rig { deck: rig.deck, mode: rig.mode, model: rig.model.clone(), timeout: rig.timeout, dead: rig.dead, series: false, no_clamp: false, xnodes, extra };
        let r = measure_diode(job, &mut two);
        rig.dead |= two.dead;
        let o = match r {
            Ok(Ok(o)) => o,
            Ok(Err(m)) => {
                *why = Some(format!("thermal-diode: {m}"));
                return Ok(None);
            }
            Err(f) if f.fatal || rig.dead => return Err(f),
            Err(f) => {
                *why = Some(format!("thermal-diode: {}", f.message.chars().take(200).collect::<String>()));
                return Ok(None);
            }
        };
        let mut o = with_signal_pins(o, &[a, k], pins.len());
        o.how += &format!(", temperature pins at {T_PIN} C");
        Ok(Some(o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn a_straight_line_away_from_zero_is_a_source() {
        let line = |v0: f64, r: f64| Iv { v: (-6..=6).map(f64::from).collect(), i: (-6..=6).map(|v| (f64::from(v) - v0) / r).collect() };
        let (v, r, e) = source_of(&line(5.0, 100.0)).unwrap();
        assert!((v - 5.0).abs() < 1e-9 && (r - 100.0).abs() < 1e-6 && e < 1e-9);
        assert!(source_of(&line(0.0, 100.0)).is_none(), "a plain resistor is a passive part");
        let mut bent = line(5.0, 100.0);
        bent.i[2] *= 1.2;
        assert!(source_of(&bent).is_none());
        assert!(source_of(&Iv { v: vec![-1.0, 0.0, 1.0], i: vec![0.0; 3] }).is_none(), "an open pin");
    }

    #[test]
    fn diode_pins_need_an_anode_a_cathode_and_temperature_pins_only() {
        assert_eq!(diode_pins(&names("ANODE KATODE TCASE TREF")), Some((0, 1, vec![2, 3])));
        assert_eq!(diode_pins(&names("anode cathode Tj")), Some((0, 1, vec![2])));
        assert_eq!(diode_pins(&names("A K")), None, "a plain two-pin diode is the two-terminal bench's");
        assert_eq!(diode_pins(&names("A G K")), None);
        assert_eq!(diode_pins(&names("A K OUT")), None);
    }
}
