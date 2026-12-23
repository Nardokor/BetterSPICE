//! Two power MOSFETs in one package (`mos-pair`), by their pin names:
//!
//! * a **half bridge**: `VIN VSWH GND GATEH GATEL` with temperature pins and an optional `PHASE` lead (Infineon power
//!   stages). The upper MOSFET runs from VIN to the switch node, the lower one from the switch node to GND;
//! * a **dual**: `drain1 gate1 source1 drain2 gate2 source2`, each drain with an optional second lead `drain1a`.
//!
//! Each MOSFET is measured on the bench of the single ones ([`measure_mos`], [`fit_mos`]) while every pin of the other
//! is tied to this one's source, or to its drain where the two share it, so the other carries nothing and adds no
//! capacitance of its own. The live record is two `nmos` / `pmos` units. The limits are those of a single MOSFET, for
//! each of the two: the pair's error is the worse one.

use super::*;

/// Resistance between two leads of one terminal (ohms).
const LEAD_R: f64 = 1e-3;

/// One MOSFET of the package: its pins, and the pins that are further leads of a terminal (lead, terminal).
#[derive(Clone, Debug, PartialEq)]
struct Fet {
    d: usize,
    g: usize,
    s: usize,
}

/// The two MOSFETs of a pin list, the further leads (lead, pin it joins) and the temperature pins.
#[derive(Clone, Debug, PartialEq)]
struct Pair {
    fets: [Fet; 2],
    leads: Vec<(usize, usize)>,
    thermal: Vec<usize>,
}

fn thermal(name: &str) -> bool {
    let u = name.trim().to_ascii_uppercase();
    role(name) == Role::Thermal || ["TJ", "TCASE", "TTOP", "TBOT"].iter().any(|t| u.strip_prefix(t).is_some_and(|r| matches!(r, "H" | "L" | "1" | "2")))
}

fn pair_of(names: &[String]) -> Option<Pair> {
    let up: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let one = |set: &[&str]| -> Option<usize> {
        let hits: Vec<usize> = (0..up.len()).filter(|&i| set.contains(&up[i].as_str())).collect();
        (hits.len() == 1).then(|| hits[0])
    };
    let mut leads = vec![];
    let bridge = || -> Option<[Fet; 2]> {
        let (vin, sw, gnd) = (one(&["VIN", "VIN1"])?, one(&["VSWH", "VSW", "SW"])?, one(&["GND", "PGND"])?);
        let (gh, gl) = (one(&["GATEH", "GH", "HG"])?, one(&["GATEL", "GL", "LG"])?);
        Some([Fet { d: vin, g: gh, s: sw }, Fet { d: sw, g: gl, s: gnd }])
    };
    let dual = || -> Option<[Fet; 2]> {
        let f = |k: &str| Some(Fet { d: one(&[&format!("DRAIN{k}"), &format!("D{k}")])?, g: one(&[&format!("GATE{k}"), &format!("G{k}")])?, s: one(&[&format!("SOURCE{k}"), &format!("S{k}")])? });
        Some([f("1")?, f("2")?])
    };
    let fets = match bridge() {
        Some(f) => {
            if let Some(ph) = one(&["PHASE"]) {
                leads.push((ph, f[0].s));
            }
            f
        }
        None => {
            let f = dual()?;
            for (k, x) in f.iter().enumerate() {
                if let Some(l) = one(&[&format!("DRAIN{}A", k + 1), &format!("D{}A", k + 1)]) {
                    leads.push((l, x.d));
                }
            }
            f
        }
    };
    let th: Vec<usize> = (0..up.len()).filter(|&i| thermal(&names[i])).collect();
    // every pin has a part to play: a driver or a controller with these pins has more
    let known = 2 * 3 - usize::from(fets[0].s == fets[1].d) + leads.len() + th.len();
    (known == names.len()).then_some(Pair { fets, leads, thermal: th })
}

/// Bench node of every pin while MOSFET `k` is measured: its own pins on `d`, `g` and `0`, the temperature pins on `t`,
/// each pin of the other on the terminal it shares, else on this one's source.
fn nodes_for(p: &Pair, k: usize, n: usize) -> Vec<String> {
    let (me, other) = (&p.fets[k], &p.fets[1 - k]);
    let mut v = vec!["0".to_string(); n];
    // the other's gate sits at its source, so it is off whatever this one's drain does
    if other.s == me.d {
        // the lower one's drain is the switch node: the upper MOSFET sits at that node with all its pins
        for i in [other.d, other.g, other.s] {
            v[i] = "d".into();
        }
    }
    v[me.d] = "d".into();
    v[me.g] = "g".into();
    v[me.s] = "0".into();
    for &(l, of) in &p.leads {
        v[l] = v[of].clone();
    }
    for &i in &p.thermal {
        v[i] = "t".into();
    }
    v
}

pub struct MosPairFamily;

impl Family for MosPairFamily {
    fn name(&self) -> &'static str {
        "mos-pair"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        job.mode == "multi" && pair_of(pins).is_some()
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some(p) = pair_of(pins) else { return Ok(None) };
        let mut recs: Vec<EquivOut> = vec![];
        for (k, f) in p.fets.iter().enumerate() {
            rig.nodes = nodes_for(&p, k, pins.len());
            let data = match measure_mos(rig, !p.thermal.is_empty()) {
                Ok(d) => d,
                Err(e) if e.fatal || rig.dead => return Err(e),
                Err(e) => {
                    *why = Some(format!("mos-pair: MOSFET {}: {}", k + 1, e.message.chars().take(160).collect::<String>()));
                    return Ok(None);
                }
            };
            let Some(fit) = fit_mos(&data.curves) else {
                *why = Some(format!("mos-pair: no fit could be started from the curves of MOSFET {}", k + 1));
                return Ok(None);
            };
            recs.push(mos_record_any(job, &data, &fit, [f.d, f.g, f.s]));
        }
        let mut units: Vec<Value> = recs.iter().filter_map(|r| r.equiv.clone()).collect();
        units.extend(p.leads.iter().map(|&(l, of)| json!({ "type": "res", "p": { "r": LEAD_R }, "pins": [l, of] })));
        let how = format!("two MOSFETs. {}: {}. {}: {}", names_of(pins, &p.fets[0]), recs[0].how, names_of(pins, &p.fets[1]), recs[1].how);
        let over = recs.iter().any(|r| r.over_limit);
        let worst = if recs[0].err >= recs[1].err { recs[0].clone() } else { recs[1].clone() };
        Ok(Some(EquivOut { family: "mos-pair".into(), equiv: Some(json!({ "type": "multi", "p": {}, "units": units })), max: recs[0].max.max(recs[1].max), over_limit: over, how, ..worst }))
    }
}

fn names_of(pins: &[String], f: &Fet) -> String {
    format!("{} to {}", pins[f.d], pins[f.s])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn the_pins_of_a_half_bridge_and_a_dual() {
        let n = names("VIN VSWH GND GATEH GATEL PHASE TJH TJL TCASEH TCASEL");
        let p = pair_of(&n).unwrap();
        assert_eq!(p.fets, [Fet { d: 0, g: 3, s: 1 }, Fet { d: 1, g: 4, s: 2 }]);
        assert_eq!((p.leads.clone(), p.thermal.clone()), (vec![(5, 1)], vec![6, 7, 8, 9]));
        // the upper one: the lower one rests at the switch node (this source); the lower one: the upper one rides on its drain
        assert_eq!(nodes_for(&p, 0, 10).join(" "), "d 0 0 g 0 0 t t t t");
        assert_eq!(nodes_for(&p, 1, 10).join(" "), "d d 0 d g d t t t t");
        let p = pair_of(&names("drain1 gate1 source1 drain1a drain2 gate2 source2 drain2a")).unwrap();
        assert_eq!(p.leads, vec![(3, 0), (7, 4)]);
        assert_eq!(nodes_for(&p, 1, 8).join(" "), "0 0 0 0 d g 0 d");
        assert!(pair_of(&names("VIN VSW GND GATEH GATEL TJH TJL TBOTH TBOTL TTOPH TTOPL")).is_some());
        // a driver or controller is no pair, nor is one MOSFET
        assert!(pair_of(&names("VIN VSW GND GATEH GATEL BOOT")).is_none());
        assert!(pair_of(&names("D G S")).is_none());
    }
}
