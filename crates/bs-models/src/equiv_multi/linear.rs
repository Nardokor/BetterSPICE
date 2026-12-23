//! Linear regulators: the vendor's own network, proven in a regulator circuit.
//!
//! For a part whose vendor model stops or hangs ngspice when two of its pins are swept, or whose block fit is over its
//! limit. Such a sweep forces a regulator far outside its use. Here it regulates: the supply comes up, a load comes and
//! goes, the supply steps by 1 V and falls to zero, which passes through dropout. The vendor model runs in ngspice, the
//! network in the live engine, and their output voltage and supply current are compared over the whole run.
//!
//! Which way the enable works, whether the output is negative, and the order of three unnamed pins are found by trying:
//! the engine runs the network in each of these circuits and the first that regulates is the one compared.

use crate::fit_error::FitError;
use super::network::{pct, Network};
use super::switcher::{live_tran, network_of, proven, vendor_first, vendor_tran, Bench, Traces};
use super::proof::Circuit;
use super::*;
use std::time::Instant;

/// Largest difference of the output (relative to it) and of the supply current (relative to its largest value) at any time
/// of the run.
pub const LIMITS: (f64, f64) = (0.02, 0.05);
/// Load and load step (A).
const LOAD: (f64, f64) = (0.01, 0.04);
/// Points of the run, in units of its time scale: load on, load off, supply step, supply falls, end.
const T: [f64; 5] = [2.0, 2.5, 3.0, 3.5, 4.5];
/// Time steps, in parts of the time scale. A finer one follows when a run is over a limit: a current spike of a few
/// microseconds at power-up differs by 74 % between two ngspice runs of TPS72301 at 2 us and at 0.1 us, and LM317L switches
/// 60 mA off within 1 ns when its supply falls through 1 V.
const STEPS: [f64; 3] = [500.0, 10000.0, 50000.0];

/// What a pin gets in the regulator circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinRole {
    Gnd,
    In,
    Out,
    Adj,
    En,
    /// a second supply (control or boost supply)
    Bias,
    /// noise, soft start or bypass capacitor
    Cap,
    Comp,
    Pg,
    /// the gate of an outside N-channel MOSFET, the base of an outside PNP
    Gate,
    Base,
    /// both ends of an outside sense resistor that is left out
    Sense,
    /// the middle of the part's own output divider
    Mid,
    Open,
}

/// Pins of models that only number them, read from the model's own elements (the header has no names).
const NUMBERED: &[(&str, &str)] = &[
    ("LT1175", "IN CS OUT ADJ GND EN CS"),
    ("LT1431", "OUT COMP OUT OUT GND GND MID MID"),
    ("LT1573", "ADJ CAP OFF GND BASE IN OUT COMP"),
    ("LT1575", "OFF IN GND ADJ COMP GATE SNS SNS"),
    ("LT1580", "ADJ GND OUT OUT IN BIAS"),
    ("LT1581", "ADJ GND OUT OUT IN BIAS"),
    ("LT3015", "EN IN GND OUT ADJ"),
    ("LTC3026", "IN OPEN GND GND BIAS EN PG ADJ OUT"),
];

fn role_of(name: &str) -> PinRole {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    match n.trim_end_matches(|c: char| c.is_ascii_digit()) {
        "GND" | "GROUND" | "AGND" | "PGND" | "VSS" | "EP" | "PAD" | "TAB" | "DAP" => PinRole::Gnd,
        "IN" | "VIN" | "INPUT" | "VI" | "VCC" | "VDD" | "CS" => PinRole::In,
        "OUT" | "VOUT" | "OUTPUT" | "VO" | "OUTS" | "SENSE" => PinRole::Out,
        "ADJ" | "FB" | "VADJ" | "VFB" | "SET" => PinRole::Adj,
        "EN" | "ENABLE" | "SHDN" | "SHUTDOWN" | "CE" | "ONOFF" | "OFF" | "INH" | "INHIBIT" => PinRole::En,
        "BIAS" | "CONTROL" | "VCONTROL" | "VCTRL" | "CNTL" | "BST" => PinRole::Bias,
        "NR" | "NRSS" | "SS" | "BYP" | "BYPASS" | "CAP" | "REFBYP" | "NC" => PinRole::Cap,
        "COMP" => PinRole::Comp,
        "PG" | "PGOOD" | "PWRGD" | "FLAG" | "ERR" | "ERROR" => PinRole::Pg,
        "GATE" => PinRole::Gate,
        "BASE" => PinRole::Base,
        "SNS" => PinRole::Sense,
        "MID" => PinRole::Mid,
        _ => PinRole::Open,
    }
}

/// One circuit to try: the role of each pin, a negative supply, the enable at the supply or at ground.
#[derive(Clone, Debug)]
pub struct Plan {
    roles: Vec<PinRole>,
    neg: bool,
    en_high: bool,
    /// supply voltage (V), its sign included
    supply: f64,
}

/// True when the regulator circuit is the bench of the part: its pins are those of a linear regulator. A numbered
/// reference may be a shunt, and a gate pin without a feedback or compensation pin is a load switch or an ideal diode.
pub fn fits(kind: &str, mpn: &str, pins: &[String]) -> bool {
    let guessed = pins.iter().all(|p| role_of(p) == PinRole::Open) && !NUMBERED.iter().any(|(p, _)| mpn.to_ascii_uppercase().starts_with(p));
    !(kind == "reference" && guessed) && plans_of(kind, mpn, pins).iter().any(|p| !p.has(PinRole::Gate) || p.has(PinRole::Adj) || p.has(PinRole::Comp))
}

/// The circuits worth trying for a part, none when it has no input and output.
pub fn plans_of(kind: &str, mpn: &str, pins: &[String]) -> Vec<Plan> {
    if !matches!(kind, "regulator" | "reference") {
        return vec![];
    }
    let numbered = pins.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()));
    let up = mpn.to_ascii_uppercase();
    let maps: Vec<Vec<PinRole>> = if let Some((_, names)) = NUMBERED.iter().find(|(p, n)| numbered && up.starts_with(p) && n.split(' ').count() == pins.len()) {
        // a fixed output (LT1575-3.3) senses the output on its feedback pin
        let fixed = up.split_once('-').is_some_and(|(_, v)| v.starts_with(|c: char| c.is_ascii_digit()));
        vec![names.split(' ').map(role_of).map(|r| if fixed && r == PinRole::Adj { PinRole::Out } else { r }).collect()]
    } else if pins.len() == 3 && pins.iter().all(|p| role_of(p) == PinRole::Open) {
        use PinRole::{Adj, Gnd, In, Out};
        [Adj, Gnd].iter().flat_map(|c| [[*c, Out, In], [In, *c, Out], [In, Out, *c], [*c, In, Out], [Out, *c, In], [Out, In, *c]]).map(|m| m.to_vec()).collect()
    } else {
        vec![pins.iter().map(|p| role_of(p)).collect()]
    };
    let mut out = vec![];
    for roles in maps {
        let has = |r: PinRole| roles.contains(&r);
        // the output of a part with an outside transistor is that transistor's
        if !(has(PinRole::In) || has(PinRole::Mid)) || !(has(PinRole::Out) || has(PinRole::Gate)) || !(has(PinRole::Gnd) || has(PinRole::Adj)) {
            continue;
        }
        for neg in [false, true] {
            for en_high in if has(PinRole::En) { vec![true, false] } else { vec![true] } {
                // 5 V for an adjustable part, then 12 V for one with a high reference (LT1175: 3.8 V, so 6.1 V out). A
                // fixed output needs a supply above it: 8 V, then 16 V for 9 V to 12 V, 30 V for 15 V to 24 V (LM7924)
                for v in if has(PinRole::Gate) { vec![12.0] } else if has(PinRole::Adj) { vec![5.0, 12.0] } else { vec![8.0, 16.0, 30.0] } {
                    out.push(Plan { roles: roles.clone(), neg, en_high, supply: if neg { -v } else { v } });
                }
            }
        }
    }
    out.sort_by(|a, b| a.supply.abs().total_cmp(&b.supply.abs()));
    out
}

impl Plan {
    fn has(&self, r: PinRole) -> bool {
        self.roles.contains(&r)
    }
    fn nets(&self) -> Vec<String> {
        self.roles
            .iter()
            .enumerate()
            .map(|(k, r)| match r {
                PinRole::Gnd => "0".into(),
                PinRole::In => "VIN".into(),
                PinRole::Out => "OUT".into(),
                PinRole::Adj => "ADJ".into(),
                PinRole::En if self.en_high => "VIN".into(),
                PinRole::En => "0".into(),
                PinRole::Bias => "BIAS".into(),
                PinRole::Cap => format!("CAP{k}"),
                PinRole::Comp => "COMP".into(),
                PinRole::Pg => "PG".into(),
                PinRole::Gate => "GATE".into(),
                PinRole::Base => "BASE".into(),
                PinRole::Sense => "PWR".into(),
                PinRole::Mid => "MID".into(),
                PinRole::Open => format!("X{k}"),
            })
            .collect()
    }
    /// The circuit with time scale `u`.
    fn bench(&self, u: f64) -> Bench {
        let mut b = Bench::new();
        let (s, v) = (if self.neg { -1.0 } else { 1.0 }, self.supply);
        b.pwl("IN", "VIN", &[(0.0, 0.0), (0.1 * u, v), (T[2] * u, v), (T[2] * u + 1e-5, v + s), (T[3] * u, v + s), (T[4] * u, 0.0)]);
        if self.has(PinRole::Bias) {
            b.pwl("B", "BIAS", &[(0.0, 0.0), (0.1 * u, v), (T[3] * u, v), (T[4] * u, 0.0)]);
        }
        if self.has(PinRole::Gate) || self.has(PinRole::Sense) {
            // the pass transistor's own supply
            b.pwl("P", "PWR", &[(0.0, 0.0), (0.1 * u, 7.0), (T[2] * u, 7.0), (T[2] * u + 1e-5, 8.0), (T[3] * u, 8.0), (T[4] * u, 0.0)]);
        }
        if self.has(PinRole::Gate) {
            b.spice.push("MPASS PWR GATE OUT OUT NPASS_BENCH".into());
            b.spice.push(".model NPASS_BENCH NMOS(LEVEL=1 VTO=2 KP=10 LAMBDA=0.01)".into());
            b.part("MPASS", "nmos", &["PWR", "GATE", "OUT"], json!({"vto": 2.0, "kp": 10.0, "lambda": 0.01}));
            b.c("GS", "GATE", "OUT", 2e-9, 0.0);
            b.c("GD", "GATE", "PWR", 0.5e-9, 0.0);
        }
        if self.has(PinRole::Base) {
            b.spice.push("QPASS OUT PB VIN PPASS_BENCH".into());
            b.spice.push(".model PPASS_BENCH PNP(IS=1e-12 BF=50 CJE=1n CJC=0.5n)".into());
            b.part("QPASS", "pnp", &["OUT", "PB", "VIN"], json!({"is": 1e-12, "bf": 50.0, "cje": 1e-9, "cjc": 0.5e-9}));
            b.r("B", "PB", "BASE", 24.0);
            b.r("BE", "VIN", "PB", 50.0);
        }
        if !self.has(PinRole::In) {
            // a shunt regulator holds the output behind a resistor
            b.r("S", "VIN", "OUT", 40.0);
        }
        b.r("ESR", "OUT", "VC", 0.05);
        b.c("OUT", "VC", "0", 10e-6, 0.0);
        b.r("LOAD", "OUT", "0", 330.0);
        if self.has(PinRole::Adj) {
            b.r("TOP", "OUT", "ADJ", 240.0);
            b.r("BOT", "ADJ", "0", 390.0);
        }
        b.pwl("LD", "LD", &[(0.0, 0.0), (T[0] * u, 0.0), (T[0] * u + 1e-6, s * LOAD.1), (T[1] * u, s * LOAD.1), (T[1] * u + 1e-6, 0.0)]);
        b.sink("LD", "OUT", "LD", 1.0);
        if self.has(PinRole::Comp) {
            b.r("CMP", "COMP", "CR", 7.5e3);
            b.c("CMP", "CR", if self.has(PinRole::Mid) { "OUT" } else { "0" }, 1e-9, 0.0);
        }
        if self.has(PinRole::Pg) {
            b.r("PG", "PG", "OUT", 100e3);
        }
        if self.has(PinRole::Mid) {
            b.r("MID", "MID", "0", 1e9);
        }
        for n in self.nets() {
            if n.starts_with("CAP") {
                b.c(&n, &n, "0", 10e-9, 0.0);
            } else if n.starts_with('X') {
                b.r(&n, &n, "0", 1e6);
            }
        }
        b
    }
}

const SIGNALS: [&str; 2] = ["V(OUT)", "I(VIN)"];

/// `y` at the time `x`, between the points of a run.
pub(super) fn at(t: &[f64], y: &[f64], x: f64) -> f64 {
    let k = t.partition_point(|a| *a < x).clamp(1, t.len().max(2) - 1);
    if t.len() < 2 {
        return f64::NAN;
    }
    let (a, b) = (t[k - 1], t[k]);
    if b <= a {
        return y[k];
    }
    y[k - 1] + (y[k] - y[k - 1]) * ((x - a) / (b - a)).clamp(0.0, 1.0)
}

/// Outputs before the load, under load and at the higher supply, when the run regulates; else what it did.
fn regulates(w: &Traces, plan: &Plan, u: f64) -> Result<[f64; 3], String> {
    let (t, v) = (&w.0, &w.1[0]);
    let y = |x: f64| at(t, v, x * u);
    let (v0, v1, v2, v3) = (y(0.9 * T[0]), y(T[0]), y(T[1]), y(T[3]));
    let s = plan.supply;
    let ok = v1 * s.signum() > 0.5 && v1.abs() < 0.92 * s.abs() && (v1 - v0).abs() < 0.01 * v1.abs() && (v2 - v1).abs() < 0.05 * v1.abs() && (v3 - v1).abs() < 0.03 * v1.abs();
    if ok {
        Ok([v1, v2, v3])
    } else {
        Err(format!("{} V, {} V with the load, {} V with 1 V more supply", sig(v1), sig(v2), sig(v3)))
    }
}

/// Largest differences of the output (relative to `vset`) and of the supply current (relative to its largest value), and
/// the time of the current's.
fn differences(a: &Traces, b: &Traces, stop: f64, vset: f64) -> (f64, f64, f64) {
    let imax = a.1[1].iter().fold(0.0f64, |m, x| m.max(x.abs())).max(1e-9);
    let (mut dv, mut di, mut when) = (0.0f64, 0.0f64, 0.0f64);
    for k in 1..20000 {
        let t = stop * k as f64 / 20000.0;
        // a value that is not a number is a difference without bound
        let far = |k: usize, scale: f64| Some((at(&a.0, &a.1[k], t) - at(&b.0, &b.1[k], t)).abs() / scale).filter(|x| !x.is_nan()).unwrap_or(f64::INFINITY);
        dv = dv.max(far(0, vset.abs()));
        let d = far(1, imax);
        if d > di {
            (di, when) = (d, t);
        }
    }
    (dv, di, when)
}

/// The vendor's network in a regulator circuit, against the vendor model in the same circuit. `Ok(None)` with a reason: no
/// circuit regulates, or the runs differ by more than the limits.
pub fn try_linear(job: &EquivJob, raw: (&Deck, &str), conv: Option<(&Deck, &str)>, pins: &[String], timeout: Duration, dead: &mut bool, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let plans = plans_of(&job.kind, &job.mpn, pins);
    if plans.is_empty() {
        return Ok(None);
    }
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    let mut no = |m: String| {
        if dbg {
            eprintln!("linear[{}]: {m}", job.mpn);
        }
        *why = Some(if m.starts_with("over ") { format!("regulator circuit: {m}") } else { format!("{}: {m}", Circuit::Regulator.not_compared()) });
        Ok(None)
    };
    let (net, ..) = match network_of(raw, conv, &job.kind, pins.len()) {
        Ok(x) => x,
        Err(m) => return no(m.into()),
    };
    let t0 = Instant::now();
    let mut found: Option<(Plan, f64, Traces, [f64; 3])> = None;
    let mut last = String::new();
    // the short time scale first in every circuit, then longer ones for a slow start
    'scales: for u in [1e-3, 1e-2] {
        for p in &plans {
            let left = (timeout * 4).saturating_sub(t0.elapsed());
            if left.is_zero() {
                break 'scales;
            }
            match live(&net, p, u, STEPS[0], left) {
                Ok(w) => match regulates(&w, p, u) {
                    Ok(v) => {
                        found = Some((p.clone(), u, w, v));
                        break 'scales;
                    }
                    Err(m) => {
                        if dbg {
                            eprintln!("linear[{}]: {:?} neg {} en {}: {m}", job.mpn, p.roles, p.neg, p.en_high);
                        }
                        last = m;
                    }
                },
                Err(m) => {
                    if dbg {
                        eprintln!("linear[{}]: {:?} neg {} en {}: {m}", job.mpn, p.roles, p.neg, p.en_high);
                    }
                    last = m.into();
                }
            }
        }
    }
    let Some((plan, u, live_run, v)) = found else { return no(format!("it does not regulate in the live engine: {last}")) };
    let b = plan.bench(u);
    let mut live_run = live_run;
    let (mut err, mut worst, mut figures) = (f64::INFINITY, f64::INFINITY, String::new());
    for k in STEPS {
        if k != STEPS[0] {
            live_run = match live(&net, &plan, u, k, timeout * 2) {
                Ok(w) => w,
                Err(m) => return no(format!("over the limit: {figures}. With a fine time step: {m}")),
            };
        }
        let vendor = match vendor_first(raw, conv, dead, |d, m, mode| vendor_tran(&b, &plan.nets(), d, mode, m, T[4] * u, u / k, timeout * 2, &SIGNALS))? {
            Ok(w) => w,
            Err(m) => return no(m.into()),
        };
        let (dv, di, when) = differences(&vendor, &live_run, T[4] * u, v[0]);
        err = (dv / LIMITS.0).max(di / LIMITS.1);
        worst = dv.max(di);
        figures = format!("output {}, supply current {}", pct(dv), pct(di));
        if dbg {
            eprintln!("linear[{}]: {:?} neg {} en {} step {}: live {v:?}, vendor {:?}, {figures} at {} s", job.mpn, plan.roles, plan.neg, plan.en_high, sig(u / k), regulates(&vendor, &plan, u), sig(when));
        }
        if err <= 1.0 {
            break;
        }
    }
    if !(err <= 1.0) {
        return no(format!("over the limit: {figures}"));
    }
    let n = net.units.len();
    let detail = format!(
        "The vendor's own network, {n} elements and {} internal nodes, in a regulator circuit from {} V. The supply comes up, a load of {} A comes and goes, the supply steps by 1 V and falls to zero. Live output {} V, {} V with the load, {} V with 1 V more supply. Largest difference from the vendor model over the run: {figures}. Limits {} and {}.",
        net.nodes,
        sig(plan.supply),
        sig(LOAD.1),
        sig(v[0]),
        sig(v[1]),
        sig(v[2]),
        pct(LIMITS.0),
        pct(LIMITS.1)
    );
    match proven(job, &net, &plan.bench(u).held(0.9 * T[0] * u).doc(&plan.nets(), &net), err, worst, "regulator circuit", &[format!("output {} V", sig(v[0])), format!("largest difference: {figures}")], detail) {
        Ok(o) => Ok(Some(o)),
        Err(m) => no(m.into()),
    }
}

fn live(net: &Network, p: &Plan, u: f64, step: f64, wall: Duration) -> Result<Traces, FitError> {
    live_tran(p.bench(u), &p.nets(), net, T[4] * u, u / step, wall, &SIGNALS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_circuits_tried_for_a_part() {
        let p = plans_of("regulator", "TPS72301", &pins("GND IN EN FB OUT"));
        assert_eq!(p.len(), 8, "positive and negative, enable at the supply and at ground, 5 V and 12 V");
        assert_eq!(p[0].nets(), pins("0 VIN VIN ADJ OUT"));
        assert_eq!((p[1].nets()[2].as_str(), p[2].supply, p[4].supply), ("0", -5.0, 12.0));
        // unnamed pins: a table entry, or every order of three
        assert_eq!(plans_of("regulator", "LT1580", &pins("1 2 3 4 5 6"))[0].nets(), pins("ADJ 0 OUT OUT VIN BIAS"));
        assert_eq!(plans_of("regulator", "LT1085", &pins("1 2 3")).len(), 60);
        assert_eq!(plans_of("regulator", "LT1575-3.3", &pins("1 2 3 4 5 6 7 8"))[0].nets(), pins("VIN VIN 0 OUT COMP GATE PWR PWR"));
        assert_eq!(plans_of("regulator", "LT1575", &pins("1 2 3 4 5 6 7 8"))[0].nets(), pins("VIN VIN 0 ADJ COMP GATE PWR PWR"));
        assert!(plans_of("regulator", "X", &pins("1 2 3 4 5")).is_empty());
        assert!(plans_of("opamp", "TPS72301", &pins("GND IN EN FB OUT")).is_empty());
    }

    /// An adjustable regulator of a few elements, active-high enable, in PSpice's text.
    const LDO: &str = "* t\n.SUBCKT MYLDO IN OUT GND ADJ EN\nEREF REF GND VALUE={IF(V(EN,GND)>1,1.2,0)}\nEEA EA GND VALUE={LIMIT(500*V(REF,ADJ),0,20)}\nREA EA EAF 10k\nCEA EAF GND 1n\nGP IN OUT VALUE={LIMIT(V(EAF,GND)*0.1,0,0.3)*TANH(LIMIT(V(IN,OUT)/0.1,0,20))}\nRQ IN GND 50k\n.ENDS\n";

    #[test]
    fn a_regulator_runs_live_against_its_vendor_model() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-linear-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("l.lib");
        let run = |text: &str| {
            std::fs::write(&file, text).unwrap();
            let mut lib = crate::parse::Library::with_search(vec![]);
            lib.load_file(&file);
            let d = crate::deck::closure(&lib, lib.at_line(lib.file_index(&file).unwrap(), 2).unwrap());
            let (mut dead, mut why) = (false, None);
            let job = EquivJob { id: "L".into(), mpn: "MYLDO".into(), kind: "regulator".into(), path: file.clone(), line: 2, native_only: false, mode: "multi".into() };
            let r = try_linear(&job, (&d, "MYLDO"), None, &pins("IN OUT GND ADJ EN"), Duration::from_secs(30), &mut dead, &mut why).unwrap_or_else(|e| panic!("{}", e.message));
            (r, why)
        };
        let (o, why) = run(LDO);
        let o = o.unwrap_or_else(|| panic!("no live fit: {why:?}"));
        assert!(o.how.contains("in a regulator circuit") && o.how.contains("1.93") && o.err < 0.5, "{} {}", o.err, o.detail);
        // a part that does not regulate is not claimed
        let (o, why) = run(&LDO.replace("500*V(REF,ADJ)", "3"));
        std::fs::remove_dir_all(&dir).ok();
        assert!(o.is_none() && why.unwrap().contains("does not regulate"));
    }
}
