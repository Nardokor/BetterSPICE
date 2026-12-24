//! The supply pins of parts whose pin names do not say them: `data/supply-pins.tsv`, one row per catalogue id.
//!
//! Columns: id, part, verdict (`supply` runs only under power, `none` needs no supply, `unknown`), supply, negative,
//! ground, volts, driven, source. Pins are positions in the `.subckt` line, from 1; supply, negative and ground can hold
//! several. Ground 0: the part has no ground pin and its model uses node 0. Volts: one per supply pin, then one per
//! negative pin (`15,5,-15`). Driven: the signal inputs (`1,2`); one that must stay at a level carries it (`1,2,5=5`).

use crate::fit_error::FitError;
use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../../data/supply-pins.tsv");

/// Tolerances a thousand times below ngspice's own. With its GMIN of 1e-12 S the currents of some benches are those of GMIN: OPA660 with its
/// emitter at the negative supply reads 0.14 mV on its collector, and 13 mV with these.
pub const TIGHT: &str = ".options gmin=1e-15 reltol=1e-5 abstol=1e-14 vntol=1e-8";

/// The rails and driven inputs of a powered bench; pins count from 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rails {
    /// the supply pins and their voltages, positive ones first; never empty
    pub rails: Vec<(usize, f64)>,
    /// the pins at 0 V; none when the model uses node 0 itself
    pub grounds: Vec<usize>,
    /// signal inputs, driven to [`Rails::levels`]
    pub driven: Vec<usize>,
    /// inputs held at one voltage in every run
    pub held: Vec<(usize, f64)>,
    /// an amplifier's output
    pub output: Option<usize>,
    /// resistors of the application between two pins, without which the part has no operating point or no gain
    pub links: Vec<(usize, usize, f64)>,
    /// solve with the narrow tolerances of [`TIGHT`]
    pub tight: bool,
}

impl Rails {
    /// One supply and one ground pin.
    pub fn plain(supply: usize, ground: usize, vs: f64) -> Rails {
        Rails { rails: vec![(supply, vs)], grounds: vec![ground], ..Default::default() }
    }

    /// The lowest positive and the lowest negative rail.
    fn ends(&self) -> (Option<f64>, Option<f64>) {
        let v = |up: bool| self.rails.iter().map(|r| r.1).filter(|v| (*v > 0.0) == up).min_by(f64::total_cmp);
        (v(true), v(false))
    }

    /// The largest supply voltage.
    pub fn span(&self) -> f64 {
        self.rails.iter().map(|r| r.1.abs()).fold(0.0, f64::max)
    }

    /// The bias of the pins that are neither rail nor input: half of a single supply, 0 V between two.
    pub fn mid(&self) -> f64 {
        match self.ends() {
            (Some(p), None) => p / 2.0,
            (None, Some(n)) => n / 2.0,
            _ => 0.0,
        }
    }

    /// The low and high level of a driven input: the supply range; 0 and 5 V on a part with two supplies and a ground pin;
    /// 1 V around 0 V on one without (an amplifier, whose inputs do not reach its supplies).
    pub fn levels(&self) -> (f64, f64) {
        match self.ends() {
            (Some(p), None) => (0.0, p),
            (None, Some(n)) => (n, 0.0),
            (Some(p), Some(_)) if !self.grounds.is_empty() => (0.0, p.min(5.0)),
            _ => (-1.0, 1.0),
        }
    }

    /// The pin is a rail, a ground, a driven or a held one.
    pub fn takes(&self, k: usize) -> bool {
        self.rails.iter().chain(&self.held).any(|r| r.0 == k) || self.grounds.contains(&k) || self.driven.contains(&k)
    }
}

/// What the table says about a part.
#[derive(Clone, Debug, PartialEq)]
pub enum Need {
    Supply(Rails),
    None,
    Unknown,
}

/// One row, or what is wrong with it.
fn row(line: &str) -> Result<(&str, Need), FitError> {
    let c: Vec<&str> = line.split('\t').map(str::trim).collect();
    if c.len() != 9 || c[8].is_empty() {
        return Err(format!("{} columns, or no source", c.len()).into());
    }
    let pin = |s: &str| s.parse::<usize>().ok().and_then(|p| p.checked_sub(1)).ok_or_else(|| format!("no pin position: {s}"));
    let volt = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("no voltage: {s}"));
    let need = match c[2] {
        "none" => Need::None,
        "unknown" => Need::Unknown,
        "supply" => {
            let list = |s: &str| -> Vec<String> { s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty() && x != "-").collect() };
            let mut r = Rails::default();
            let volts = list(c[6]);
            let pins: Vec<(String, bool)> = list(c[3]).into_iter().map(|p| (p, true)).chain(list(c[4]).into_iter().map(|p| (p, false))).collect();
            if pins.is_empty() || pins.len() != volts.len() {
                return Err(format!("{} supply pins, {} voltages", pins.len(), volts.len()).into());
            }
            for ((p, up), v) in pins.iter().zip(&volts) {
                let v = volt(v)?;
                if v == 0.0 || (v > 0.0) != *up {
                    return Err(format!("supply pin {p} at {v} V").into());
                }
                r.rails.push((pin(p)?, v));
            }
            for g in list(c[5]).iter().filter(|g| *g != "0") {
                r.grounds.push(pin(g)?);
            }
            for d in list(c[7]) {
                match d.split_once('=') {
                    Some((p, v)) => r.held.push((pin(p)?, volt(v)?)),
                    None => r.driven.push(pin(&d)?),
                }
            }
            let mut all: Vec<usize> = r.rails.iter().chain(&r.held).map(|x| x.0).chain(r.grounds.iter().copied()).chain(r.driven.iter().copied()).collect();
            let n = all.len();
            all.sort_unstable();
            all.dedup();
            if all.len() != n {
                return Err("a pin used twice".into());
            }
            Need::Supply(r)
        }
        v => return Err(format!("verdict {v}").into()),
    };
    Ok((c[0], need))
}

/// The table's row for a catalogue id.
pub fn need(id: &str) -> Option<&'static Need> {
    static T: OnceLock<HashMap<&'static str, Need>> = OnceLock::new();
    T.get_or_init(|| TABLE.lines().skip(1).filter(|l| !l.trim().is_empty()).filter_map(|l| row(l).ok()).collect()).get(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shipped row reads, no id is there twice, and no source names a file path.
    #[test]
    fn every_row_of_the_supply_table_reads() {
        let mut ids = std::collections::HashSet::new();
        for (k, l) in TABLE.lines().enumerate().skip(1).filter(|(_, l)| !l.trim().is_empty()) {
            let (id, _) = row(l).unwrap_or_else(|e| panic!("line {}: {e}", k + 1));
            assert!(ids.insert(id.to_string()), "line {}: {id} twice", k + 1);
            let source = l.rsplit('\t').next().unwrap();
            assert!(!source.contains('/') && !source.contains('\\'), "line {}: {source}", k + 1);
        }
    }

    #[test]
    fn a_row_gives_rails_driven_and_held_pins() {
        let (id, n) = row("ab\tX\tsupply\t3,7\t4\t5,8\t15,5,-9\t1,2,6=5\tcomment above the .subckt line").unwrap();
        let r = Rails { rails: vec![(2, 15.0), (6, 5.0), (3, -9.0)], grounds: vec![4, 7], driven: vec![0, 1], held: vec![(5, 5.0)], output: None, links: vec![], tight: false };
        assert_eq!((id, &n), ("ab", &Need::Supply(r.clone())));
        assert_eq!((r.span(), r.mid(), r.levels()), (15.0, 0.0, (0.0, 5.0)));
        assert!(r.takes(5) && r.takes(7) && !r.takes(8));
        // an amplifier without a ground pin, a single supply, an ECL part with its VCC pins on ground
        assert_eq!(Rails { grounds: vec![], ..r }.levels(), (-1.0, 1.0));
        assert_eq!((Rails::plain(0, 1, 3.3).mid(), Rails::plain(0, 1, 3.3).levels()), (1.65, (0.0, 3.3)));
        let Need::Supply(ecl) = row("ab\tX\tsupply\t-\t2\t3,4\t-5.2\t1\tpin names").unwrap().1 else { panic!() };
        assert_eq!((ecl.rails.clone(), ecl.levels()), (vec![(1, -5.2)], (-5.2, 0.0)));
        assert_eq!(row("ab\tX\tnone\t-\t-\t-\t-\t-\tMOSFETs only").unwrap().1, Need::None);
        for bad in ["ab\tX\tsupply\t3\t4\t5\t5\t-\ts", "ab\tX\tsupply\t3\t-\t3\t5\t-\ts", "ab\tX\tsupply\t0\t-\t3\t5\t-\ts", "ab\tX\tsupply\t3\t-\t0\t-5\t-\ts", "ab\tX\tmaybe\t-\t-\t-\t-\t-\ts", "ab\tX\tnone\t-"] {
            assert!(row(bad).is_err(), "{bad}");
        }
    }

}
