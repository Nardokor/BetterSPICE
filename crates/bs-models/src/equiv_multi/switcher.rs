//! Switching regulators with an internal switch: the vendor's own network, proven in a closed-loop converter.
//!
//! The network family compares a translated network with the vendor model by DC sweeps between pairs of pins. That is the
//! wrong question for a switching converter: a sweep forces a latch, a one-shot or a ramp generator into states it never
//! holds, ngspice needs minutes for it or gives up, and a pass says nothing about regulation. Here the part sits in the
//! circuit its pins ask for (a buck, or a boost when the buck does not regulate), and the same circuit runs twice: the
//! vendor model in ngspice and the network in the live engine. Compared are the output voltage, its ripple, the switching
//! frequency and the answer to a load step, each within [`LIMIT`].
//!
//! The engine runs first. It is quick, it finds the output the unknown reference sets, and a part that does not regulate
//! costs no ngspice run.

use crate::fit_error::FitError;
use super::network::{self, pct, spnum, Network};
use super::proof::Circuit;
use super::*;
use std::time::Instant;

/// Largest difference of a figure (relative).
pub const LIMIT: f64 = 0.05;
/// Time steps per switching period of the compared runs. The fine one follows when the first is over the limit. With 100
/// steps ngspice misses pulses of TPS54202 (224 kHz instead of 494 kHz), so no run is coarser than this.
const STEPS: [f64; 2] = if cfg!(debug_assertions) { [100.0, 100.0] } else { [200.0, 400.0] };
/// Switching periods before the load step (the last 40 % are measured) and after it. TPS54202 still moves after 60.
const PERIODS: (f64, f64) = (150.0, 30.0);
/// Output filters: inductor, capacitor and its series resistance. The second is for parts whose loop needs the resistance
/// (LM22670 switches irregularly with a ceramic capacitor); it is taken when the live run is not steady with the first.
const FILTERS: [(f64, f64, f64); 2] = [(10e-6, 44e-6, 4e-3), (22e-6, 120e-6, 40e-3)];
/// Spread of the switching periods, relative to their mean, up to which a run is steady.
const STEADY: f64 = 0.05;
/// An output that falls by more than this at the load step is no regulated one: the part is in its current limit
/// (LM22671, a 500 mA part, holds 0.35 V at 1 A), and the run with a quarter of the load follows.
const FALL: f64 = 0.2;
/// Wall time of the settling runs, the live run, the vendor runs, and a live run with less load, in bench timeouts.
pub const WALLS: [u32; 4] = [20, 12, 30, 12];
/// The load step: this factor of the first load current.
const LOAD_STEP: f64 = 1.5;

/// What a pin does in the converter circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Gnd,
    Vin,
    Sw,
    Boot,
    Fb,
    /// senses the output itself (a fixed part, or the output pin of a constant on-time part)
    Vout,
    En,
    EnLow,
    Comp,
    Ss,
    Rt,
    Ron,
    Vcc,
    Pg,
    Ilim,
    /// gates of outside switches
    Hg,
    Lg,
    /// a 5 V supply pin
    V5,
    /// output of the inner regulator
    Vreg,
    /// a 3.3 V inner regulator next to a 5 V one
    Vreg3,
    Csp,
    Csn,
    Ramp,
    Other,
}

/// Role of a pin from its name; the number of a repeated pin (`VIN1`, `PGND_2`) does not count.
pub(super) fn role_of(name: &str) -> Role {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    if n == "vreg3" {
        return Role::Vreg3;
    }
    match n.trim_end_matches(|c: char| c.is_ascii_digit()) {
        "vin" | "pvin" | "avin" | "pvdd" | "vddin" | "vccin" | "in" | "vbat" | "vsupply" | "vs" | "vinp" => Role::Vin,
        "gnd" | "pgnd" | "agnd" | "sgnd" | "rtn" | "ep" | "exp" | "pad" | "dap" | "etpad" | "epad" | "powerpad" | "vss" | "exposed" | "gndpad" | "thermalpad" | "pwpd" | "pwrpd" | "pwrpad" | "gsns" => Role::Gnd,
        "sw" | "ph" | "phase" | "lx" | "vsw" | "swout" | "ll" => Role::Sw,
        "hdrv" | "drvh" | "ugate" | "hg" | "ho" | "dh" => Role::Hg,
        "ldrv" | "drvl" | "lgate" | "lg" | "lo" | "dl" => Role::Lg,
        "csp" => Role::Csp,
        "csn" => Role::Csn,
        "ramp" => Role::Ramp,
        "boot" | "bst" | "vbst" | "cb" | "cboot" => Role::Boot,
        "fb" | "vfb" | "vsense" | "vsns" | "sense" | "sns" | "adj" | "vadj" | "vsen" | "feedback" => Role::Fb,
        "voutfb" | "voutf" | "vos" | "out" | "vout" | "vo" => Role::Vout,
        "shdn" | "shdnn" | "shdnbar" | "shdnb" | "sd" | "shutdown" | "shutdownn" | "nshdn" | "ceb" => Role::EnLow,
        "en" | "enable" | "uvlo" | "ce" | "onoff" | "run" | "enp" | "enuvlo" => Role::En,
        "comp" | "vc" | "vcomp" | "ccomp" => Role::Comp,
        "ss" | "sstrk" | "ssena" | "softstart" | "trk" | "track" | "sstr" | "sstrack" => Role::Ss,
        "rt" | "rtsync" | "rtclk" | "fsw" | "freq" | "rtosc" | "rf" | "fs" => Role::Rt,
        "ron" | "ronsd" | "ton" => Role::Ron,
        "v5in" | "vdrv" | "vccdr" => Role::V5,
        "vcc" | "vdd" | "avcc" => Role::Vcc,
        "vreg" | "intvcc" | "vccint" | "v5v" | "vreg5v" => Role::Vreg,
        "pg" | "pgood" | "pwrgd" | "pgd" | "powergood" | "pwrgood" => Role::Pg,
        "ilim" | "iadj" | "currentadj" | "fadj" | "trip" => Role::Ilim,
        _ => Role::Other,
    }
}

/// The converter a part is tried in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    Buck,
    Boost,
}

/// The pin plan of a switching regulator: supply, ground, one switch pin and a feedback or output pin.
#[derive(Clone, Debug)]
pub struct Plan {
    roles: Vec<Role>,
    /// pins of the second output of a controller with two; empty for one output
    second: Vec<bool>,
}

/// The plan of a part, when its pins are those of a switching regulator with an internal switch.
pub fn plan_of(kind: &str, pins: &[String]) -> Option<Plan> {
    if kind != "regulator" {
        return None;
    }
    let roles: Vec<Role> = pins.iter().map(|p| role_of(p)).collect();
    let has = |r: Role| roles.contains(&r);
    // two switch pins of different names are a buck-boost or a two-output part, which this circuit does not serve
    let mut sw: Vec<String> = pins.iter().zip(&roles).filter(|(_, r)| **r == Role::Sw).map(|(p, _)| p.to_ascii_uppercase()).collect();
    sw.iter_mut().for_each(|s| *s = s.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').to_string());
    sw.sort();
    sw.dedup();
    // two gates are a synchronous controller, one gate or an odd number is a circuit of another kind
    let gates = (roles.iter().filter(|r| **r == Role::Hg).count(), roles.iter().filter(|r| **r == Role::Lg).count());
    let one_gate = pins.iter().any(|p| ["GATE", "PGATE", "DR", "DRV"].contains(&p.to_ascii_uppercase().as_str()));
    let supplied = has(Role::Vin) || (gates == (1, 1) && (has(Role::V5) || has(Role::Vcc)));
    // a controller with two outputs numbers its pins by output (TPS51225, TPS51285)
    let end = |p: &String, c: char| p.ends_with(c);
    let two = gates == (2, 2) && ['1', '2'].iter().all(|c| [Role::Hg, Role::Lg, Role::Sw, Role::Fb].iter().all(|r| pins.iter().zip(&roles).any(|(p, x)| x == r && end(p, *c))));
    let ok = sw.len() == 1 && supplied && has(Role::Gnd) && (has(Role::Fb) || has(Role::Vout)) && (matches!(gates, (0, 0) | (1, 1)) || two) && !one_gate;
    if !ok {
        return None;
    }
    if !two {
        return Some(Plan { roles, second: vec![] });
    }
    let roles: Vec<Role> = pins.iter().zip(roles).map(|(p, r)| if ["CS1", "CS2"].contains(&p.to_ascii_uppercase().as_str()) { Role::Ilim } else { r }).collect();
    let own = [Role::Hg, Role::Lg, Role::Sw, Role::Boot, Role::Fb, Role::Vout, Role::Ilim, Role::Comp, Role::Ss, Role::Csp, Role::Csn, Role::Pg];
    let second = pins.iter().zip(&roles).map(|(p, r)| own.contains(r) && end(p, '2')).collect();
    Some(Plan { roles, second })
}

/// One run of the converter: what is around the part, for how long, from which start.
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub topology: Topology,
    /// supply (V)
    pub vin: f64,
    /// a shutdown pin runs the part when low
    pub low: bool,
    /// output the capacitor starts at (V) and the first load (A)
    pub vout: f64,
    /// the same for the second output
    pub vout2: f64,
    pub load: f64,
    /// which of [`FILTERS`]
    pub filter: usize,
    /// time of the load step (s; beyond `stop`: none), end and largest time step
    pub t_step: f64,
    pub stop: f64,
    pub tmax: f64,
}

/// The circuit around the part, written once and read by both simulators.
pub(super) struct Bench {
    pub spice: Vec<String>,
    pub parts: Vec<Value>,
    pub nets: Vec<String>,
}

impl Bench {
    pub fn new() -> Bench {
        Bench { spice: vec![], parts: vec![], nets: vec!["0".into()] }
    }
    fn at(&mut self, n: &str) -> Value {
        let k = match self.nets.iter().position(|x| x == n) {
            Some(k) => k,
            None => {
                self.nets.push(n.into());
                self.nets.len() - 1
            }
        };
        json!([k * 4, 0])
    }
    pub fn part(&mut self, id: &str, ty: &str, nodes: &[&str], p: Value) {
        let pins: Vec<Value> = nodes.iter().map(|n| self.at(n)).collect();
        self.parts.push(json!({"id": id, "type": ty, "pins": pins, "p": p}));
    }
    pub fn r(&mut self, id: &str, a: &str, b: &str, r: f64) {
        self.spice.push(format!("R{id} {a} {b} {}", spnum(r)));
        self.part(&format!("R{id}"), "res", &[a, b], json!({"r": r}));
    }
    pub fn c(&mut self, id: &str, a: &str, b: &str, c: f64, ic: f64) {
        self.spice.push(format!("C{id} {a} {b} {} IC={}", spnum(c), spnum(ic)));
        self.part(&format!("C{id}"), "cap", &[a, b], json!({"c": c, "ic": ic}));
    }
    pub fn l(&mut self, id: &str, a: &str, b: &str, l: f64, ic: f64) {
        self.spice.push(format!("L{id} {a} {b} {} IC={}", spnum(l), spnum(ic)));
        self.part(&format!("L{id}"), "ind", &[a, b], json!({"l": l, "ic": ic}));
    }
    pub fn v(&mut self, id: &str, a: &str, v: f64) {
        self.spice.push(format!("V{id} {a} 0 DC {}", spnum(v)));
        self.part(&format!("V{id}"), "vdc", &[a, "0"], json!({"v": v}));
    }
    /// The circuit file, with `net` as the part on `nets`.
    pub fn doc(mut self, nets: &[String], net: &Network) -> Value {
        let pins: Vec<Value> = nets.iter().map(|n| self.at(n)).collect();
        let pinout: Vec<String> = (0..net.npins).map(|k| format!("P{k}:l")).collect();
        self.parts.push(json!({"id": "U1", "type": "subckt", "pins": pins, "p": {"pinout": pinout.join(" "), "model": "NET", "equiv": network::equiv_value(net)}}));
        self.parts.push(json!({"id": "GND", "type": "gnd", "pins": [[0, 0]]}));
        let labels: Vec<Value> = self.nets.iter().enumerate().skip(1).map(|(k, n)| json!({"name": n, "at": [k * 4, 0]})).collect();
        json!({"bsc": 1, "name": "bench", "parts": self.parts, "wires": [], "labels": labels, "sim": {"dt": 1e-6, "speed": 1e-3}})
    }
    /// The same circuit with every source that changes held at its value at the time `t`, as a drawn circuit has it.
    pub fn held(mut self, t: f64) -> Bench {
        for p in self.parts.iter_mut().filter(|p| p["type"] == "vpwl") {
            let pts: Vec<(f64, f64)> = p["p"]["points"].as_array().into_iter().flatten().filter_map(|q| Some((q[0].as_f64()?, q[1].as_f64()?))).collect();
            let (x, y): (Vec<f64>, Vec<f64>) = pts.into_iter().unzip();
            p["type"] = json!("vdc");
            p["p"] = json!({"v": super::linear::at(&x, &y, t)});
        }
        self
    }
    /// A source through these points of time and voltage.
    pub fn pwl(&mut self, id: &str, a: &str, pts: &[(f64, f64)]) {
        self.spice.push(format!("V{id} {a} 0 PWL({})", pts.iter().map(|(t, v)| format!("{} {}", spnum(*t), spnum(*v))).collect::<Vec<_>>().join(" ")));
        self.part(&format!("V{id}"), "vpwl", &[a, "0"], json!({"points": pts.iter().map(|(t, v)| json!([t, v])).collect::<Vec<_>>()}));
    }
    /// A load that draws `gm` amperes per volt of the source on `ctl` from `out`.
    pub fn sink(&mut self, id: &str, out: &str, ctl: &str, gm: f64) {
        self.spice.push(format!("G{id} {out} 0 {ctl} 0 {}", spnum(gm)));
        self.part(&format!("G{id}"), "vccs", &[out, "0", ctl, "0"], json!({"gm": gm}));
    }
    /// A Schottky diode of a 3 A, 40 V class, with its capacitance: without one an open switch node has none at all.
    pub fn d(&mut self, id: &str, a: &str, k: &str) {
        if !self.spice.iter().any(|l| l.starts_with(".model DSCH_BENCH")) {
            self.spice.push(".model DSCH_BENCH D(IS=2e-5 N=1.05 RS=0.015 CJO=150p)".into());
        }
        self.spice.push(format!("D{id} {a} {k} DSCH_BENCH"));
        self.part(&format!("D{id}"), "diode", &[a, k], json!({"is": 2e-5, "n": 1.05, "rs": 0.015, "cjo": 150e-12}));
    }
}

/// The converters a part is tried in, with their supply: a buck from 12 V, from 5 V for the parts made for it (TPS54478
/// takes up to 6 V), and a boost from 5 V.
const TRIALS: [(Topology, f64); 3] = [(Topology::Buck, 12.0), (Topology::Buck, 5.0), (Topology::Boost, 5.0)];

impl Plan {
    /// The net of each pin of the part.
    fn nets(&self) -> Vec<String> {
        self.roles
            .iter()
            .enumerate()
            .map(|(k, r)| match r {
                Role::Gnd => "0".into(),
                Role::Vin => "VIN".into(),
                Role::Sw => "SW".into(),
                Role::Boot => "BOOT".into(),
                Role::Fb if self.fixed() => "VOUT".into(),
                Role::Fb => "FB".into(),
                Role::Vout => "VOUT".into(),
                Role::En | Role::EnLow => "EN".into(),
                Role::Comp => "COMP".into(),
                Role::Ss => "SS".into(),
                Role::Rt => "RT".into(),
                Role::Ron => "RON".into(),
                // a controller without an input pin is supplied here
                Role::Vcc if self.outside() && !self.roles.contains(&Role::Vin) => "V5".into(),
                Role::Vcc | Role::Vreg => "VCC".into(),
                Role::Vreg3 => "VCC3".into(),
                Role::V5 if self.outside() => "V5".into(),
                Role::V5 => "VCC".into(),
                Role::Hg => "HG".into(),
                Role::Lg => "LG".into(),
                Role::Csp | Role::Csn => "VOUT".into(),
                Role::Ramp => "RAMP".into(),
                Role::Pg => "PG".into(),
                Role::Ilim => "ILIM".into(),
                Role::Other => format!("X{k}"),
            })
            .enumerate()
            .map(|(k, n): (usize, String)| if self.second.get(k) == Some(&true) { n + "2" } else { n })
            .collect()
    }
    /// The end of the net and part names of each output.
    fn outputs(&self) -> &'static [&'static str] {
        if self.second.is_empty() {
            &[""]
        } else {
            &["", "2"]
        }
    }
    /// A controller with its two switches outside.
    fn outside(&self) -> bool {
        self.roles.contains(&Role::Hg)
    }
    /// A part whose only output pin senses the output itself.
    fn fixed(&self) -> bool {
        !self.roles.contains(&Role::Fb)
    }

    fn bench(&self, run: &Run) -> Bench {
        let mut b = Bench::new();
        let has = |r: Role| self.roles.contains(&r);
        let vin = run.vin;
        let (l, c, esr) = FILTERS[run.filter];
        b.v("IN", "VIN", vin);
        if self.outside() {
            b.spice.push(".model NSW_BENCH NMOS(LEVEL=1 VTO=1.5 KP=50 LAMBDA=0)".into());
            for o in self.outputs() {
                let (hg, lg, sw) = (format!("HG{o}"), format!("LG{o}"), format!("SW{o}"));
                for (id, d, g, s) in [("H", "VIN", hg.as_str(), sw.as_str()), ("L", sw.as_str(), lg.as_str(), "0")] {
                    b.spice.push(format!("M{id}{o} {d} {g} {s} {s} NSW_BENCH"));
                    b.part(&format!("M{id}{o}"), "nmos", &[d, g, s], json!({"vto": 1.5, "kp": 50.0, "lambda": 0.0}));
                    b.r(&format!("GS{id}{o}"), g, s, 100e3);
                    b.c(&format!("GS{id}{o}"), g, s, 1e-9, 0.0);
                    b.c(&format!("GD{id}{o}"), g, d, 100e-12, 0.0);
                }
            }
            if self.nets().iter().any(|n| n == "V5") {
                b.v("5", "V5", 5.0);
            }
        }
        match run.topology {
            Topology::Buck => {
                for o in self.outputs() {
                    let n = |x: &str| format!("{x}{o}");
                    b.r(&n("L"), &n("SW"), &n("LX"), 0.025);
                    b.l(&n("1"), &n("LX"), &n("VOUT"), l, run.load);
                    b.d(&n("FW"), "0", &n("SW"));
                    if !self.fixed() {
                        b.r(&n("TOP"), &n("VOUT"), &n("FB"), 100e3);
                        b.r(&n("BOT"), &n("FB"), "0", 100e3);
                    }
                }
            }
            Topology::Boost => {
                b.r("L", "VIN", "LX", 0.025);
                b.l("1", "LX", "SW", l, run.load * run.vout.max(vin) / vin);
                b.d("O", "SW", "VOUT");
                if !self.fixed() {
                    b.r("TOP", "VOUT", "FB", 860e3);
                    b.r("BOT", "FB", "0", 100e3);
                }
            }
        }
        // the load: a resistor, and a current that steps in through a source of its own
        let step = run.load * (LOAD_STEP - 1.0);
        b.pwl("LD", "LD", &[(0.0, 0.0), (run.t_step, 0.0), (run.t_step + 1e-6, step)]);
        for (o, v) in self.outputs().iter().zip([run.vout, run.vout2]) {
            let n = |x: &str| format!("{x}{o}");
            b.r(&n("ESR"), &n("VOUT"), &n("VC"), esr);
            b.c(&n("OUT"), &n("VC"), "0", c, v);
            b.r(&n("LOAD"), &n("VOUT"), "0", (v.max(0.5) / run.load).max(1e-3));
            b.sink(&n("LD"), &n("VOUT"), "LD", 1.0);
        }
        // enable through 10 k: a source straight on the pin keeps some models from starting
        if has(Role::En) || has(Role::EnLow) {
            b.v("EN", "END", if run.low { 0.0 } else { 5.0 });
            b.r("EN", "END", "EN", 10e3);
        }
        if has(Role::Rt) {
            b.r("RT", "RT", "0", 100e3);
        }
        if has(Role::Ron) {
            b.r("ON", "VIN", "RON", 200e3);
        }
        if self.nets().iter().any(|n| n == "VCC") {
            b.c("VCC", "VCC", "0", 1e-6, 0.0);
        }
        if has(Role::Vreg3) {
            b.c("VCC3", "VCC3", "0", 1e-6, 0.0);
        }
        // the parts on the pins each output has of its own
        for o in self.outputs() {
            let n = |x: &str| format!("{x}{o}");
            let has = |r: Role| self.roles.iter().enumerate().any(|(k, x)| *x == r && self.second.get(k).copied().unwrap_or(false) == (*o == "2"));
            if has(Role::Boot) {
                b.c(&n("BOOT"), &n("BOOT"), &n("SW"), 0.1e-6, 0.0);
            }
            if has(Role::Ss) {
                b.c(&n("SS"), &n("SS"), "0", 1e-9, 0.0);
            }
            if has(Role::Comp) {
                b.r(&n("CMP"), &n("COMP"), &n("COMPR"), 20e3);
                b.c(&n("CMP"), &n("COMPR"), "0", 10e-9, 0.0);
                b.c(&n("HF"), &n("COMP"), "0", 100e-12, 0.0);
            }
            if has(Role::Pg) {
                b.r(&n("PG"), &n("PG"), &n("VOUT"), 100e3);
            }
            if has(Role::Ilim) {
                // a controller sets its limit with a resistor and a current of about 10 uA
                b.r(&n("ILIM"), &n("ILIM"), "0", if self.outside() { 100e3 } else { 1e3 });
            }
        }
        if has(Role::Ramp) {
            b.c("RAMP", "RAMP", "0", 330e-12, 0.0);
        }
        for (k, n) in self.nets().iter().enumerate().filter(|(_, n)| n.starts_with('X')) {
            b.r(&format!("X{k}"), n, "0", 1e6);
        }
        b
    }
}

/// Time, output voltage and switch node of a run.
#[derive(Clone, Debug, Default)]
pub struct Wave {
    pub t: Vec<f64>,
    pub vout: Vec<f64>,
    pub sw: Vec<f64>,
}

/// What is read from a run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Figures {
    pub vout: f64,
    pub ripple: f64,
    pub freq: f64,
    /// largest departure of the output after the load step, from the value before it (V)
    pub dip: f64,
}

impl Wave {
    fn range(&self, t0: f64, t1: f64) -> std::ops::Range<usize> {
        let a = self.t.partition_point(|t| *t < t0);
        a..self.t.partition_point(|t| *t <= t1).max(a)
    }
    /// Time average of the output.
    fn mean(&self, t0: f64, t1: f64) -> f64 {
        let r = self.range(t0, t1);
        let (mut s, mut d) = (0.0, 0.0);
        for k in r.start + 1..r.end {
            let h = self.t[k] - self.t[k - 1];
            s += 0.5 * (self.vout[k] + self.vout[k - 1]) * h;
            d += h;
        }
        if d > 0.0 {
            s / d
        } else {
            f64::NAN
        }
    }
    /// Rising edges of the switch node, with hysteresis between 30 and 70 % of its swing.
    fn edges(&self, t0: f64, t1: f64) -> Vec<f64> {
        let r = self.range(t0, t1);
        let y = &self.sw[r.clone()];
        let (lo, hi) = y.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(*v), h.max(*v)));
        let (up, down) = (lo + 0.7 * (hi - lo), lo + 0.3 * (hi - lo));
        let mut out = vec![];
        let mut high = true;
        for k in r {
            if !high && self.sw[k] > up {
                high = true;
                out.push(self.t[k]);
            } else if high && self.sw[k] < down {
                high = false;
            }
        }
        out
    }
    /// Mean rate of the rising edges (Hz), 0 with fewer than 4.
    fn freq(&self, t0: f64, t1: f64) -> f64 {
        let e = self.edges(t0, t1);
        if e.len() < 4 {
            return 0.0;
        }
        (e.len() - 1) as f64 / (e[e.len() - 1] - e[0])
    }
    /// Spread of the periods between rising edges, relative to their mean.
    fn spread(&self, t0: f64, t1: f64) -> f64 {
        let e = self.edges(t0, t1);
        if e.len() < 4 {
            return f64::INFINITY;
        }
        let n = (e.len() - 1) as f64;
        let mean = (e[e.len() - 1] - e[0]) / n;
        (e.windows(2).map(|w| (w[1] - w[0] - mean).powi(2)).sum::<f64>() / n).sqrt() / mean
    }
    /// Peak to peak ripple: the median over eight parts of the window, so one odd pulse does not set it.
    fn ripple(&self, t0: f64, t1: f64) -> f64 {
        let mut v: Vec<f64> = (0..8)
            .map(|k| {
                let r = self.range(t0 + (t1 - t0) * k as f64 / 8.0, t0 + (t1 - t0) * (k + 1) as f64 / 8.0);
                let (lo, hi) = self.vout[r].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| (l.min(*v), h.max(*v)));
                hi - lo
            })
            .collect();
        v.sort_by(|a, b| a.total_cmp(b));
        0.5 * (v[3] + v[4])
    }
    /// The figures of a run with a load step at `t_step`.
    pub fn figures(&self, t_step: f64, stop: f64) -> Figures {
        let t0 = 0.6 * t_step;
        let vout = self.mean(t0, t_step);
        // the output after the step, averaged over single periods so the ripple does not count
        let f = self.freq(t0, t_step);
        let per = if f > 0.0 { 1.0 / f } else { (stop - t_step) / 40.0 };
        let mut dip: f64 = 0.0;
        let mut t = t_step;
        while t + per <= stop {
            let d = self.mean(t, t + per) - vout;
            if d.abs() > dip.abs() {
                dip = d;
            }
            t += 0.25 * per;
        }
        Figures { vout, ripple: self.ripple(t0, t_step), freq: f, dip }
    }
}

/// The differences of two runs, each relative: output, ripple, frequency, load step. A dip below 1 % of the output is
/// compared with that 1 %.
pub fn differences(vendor: &Figures, live: &Figures) -> [f64; 4] {
    let rel = |a: f64, b: f64, floor: f64| (b - a).abs() / a.abs().max(floor).max(1e-12);
    [rel(vendor.vout, live.vout, 0.0), rel(vendor.ripple, live.ripple, 0.0), rel(vendor.freq, live.freq, 0.0), rel(vendor.dip, live.dip, 0.01 * vendor.vout.abs())]
}

/// Time and the asked signals of a run, in the order asked.
pub(super) type Traces = (Vec<f64>, Vec<Vec<f64>>);

/// The engine transient of `net` with its pins on `nets` of the bench, stopped after `wall`. A signal is `V(net)` or `I(part)`.
pub(super) fn live_tran(b: Bench, nets: &[String], net: &Network, stop: f64, tmax: f64, wall: Duration, signals: &[&str]) -> Result<Traces, FitError> {
    let doc = b.doc(nets, net);
    let first = |d: Vec<bs_engine::Diag>| d.first().map(|x| x.message.clone()).unwrap_or_default();
    let c = bs_engine::load(&doc.to_string()).map_err(first)?;
    use bs_engine::analysis::{run_state, tran_with, SimOptions};
    let owner = run_state::new_owner();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let guard = std::thread::spawn(move || {
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(wall) {
            run_state::cancel_of(owner);
        }
    });
    let w = run_state::owned(owner, || tran_with(&c, stop, tmax, &SimOptions { reltol: 1e-3, ..Default::default() }));
    drop(tx);
    guard.join().map_err(|_| "the time guard of the live run stopped")?;
    let w = w.map_err(first)?;
    let ys: Result<Vec<Vec<f64>>, FitError> = signals.iter().map(|n| w.series.iter().find(|s| s.name.eq_ignore_ascii_case(n)).map(|s| s.values.clone()).ok_or_else(|| FitError::from(format!("no {n} in the live run")))).collect();
    Ok((w.t.clone(), ys?))
}

/// The vendor model on the same bench, in ngspice.
#[allow(clippy::too_many_arguments)]
pub(super) fn vendor_tran(b: &Bench, nets: &[String], deck: &Deck, mode: Mode, model: &str, stop: f64, tmax: f64, wall: Duration, signals: &[&str]) -> Result<Traces, NgFail> {
    let t0 = Instant::now();
    let mut last = nofail("the bench did not run");
    // Gear: the trapezoidal rule rings on the 1 ns gates of these models and the comparators then switch at random
    // (TPS54202: periods of 1.2 to 3.5 us instead of 2.03 us)
    for opts in [".options reltol=1e-3 abstol=1e-10 vntol=1e-5 itl4=100 method=gear", ".options reltol=1e-3 abstol=1e-10 vntol=1e-5 gmin=1e-10 rshunt=1e12 itl1=1000 itl2=500 itl4=100 method=gear"] {
        let mut l = vec![opts.to_string()];
        l.extend(b.spice.iter().cloned());
        l.push(format!("XDUT {} {model}", nets.join(" ")));
        l.push(format!(".save {}", signals.iter().map(|s| s.to_ascii_lowercase()).collect::<Vec<_>>().join(" ")));
        l.push(format!(".tran {} {} 0 {} uic", spnum(tmax), spnum(stop), spnum(tmax)));
        let a = assemble(deck, "bench", &l);
        match ng::run(&a.lines, mode, wall.saturating_sub(t0.elapsed()).max(Duration::from_secs(1))) {
            Ok(p) => {
                let ys: Option<Vec<Vec<f64>>> = signals.iter().map(|s| p.get(&s.to_ascii_lowercase()).map(|v| v.to_vec())).collect();
                return ys.map(|y| (p.x.clone(), y)).ok_or_else(|| nofail("a signal is missing in the bench run"));
            }
            Err(f) => {
                let stop = f.fatal || f.kind != "run";
                last = f;
                if stop {
                    break;
                }
            }
        }
    }
    Err(last)
}

/// The signals of a run: output and switch node of every output.
fn signals(plan: &Plan) -> Vec<String> {
    plan.outputs().iter().flat_map(|o| [format!("V(VOUT{o})"), format!("V(SW{o})")]).collect()
}

fn waves((t, y): Traces) -> Vec<Wave> {
    y.chunks(2).map(|c| Wave { t: t.clone(), vout: c[0].clone(), sw: c[1].clone() }).collect()
}

/// The engine transient of `net` in the converter, stopped after `wall`.
pub fn run_live(plan: &Plan, net: &Network, run: &Run, wall: Duration) -> Result<Vec<Wave>, FitError> {
    let sig = signals(plan);
    live_tran(plan.bench(run), &plan.nets(), net, run.stop, run.tmax, wall, &sig.iter().map(|x| x.as_str()).collect::<Vec<_>>()).map(waves)
}

/// The vendor model in the same converter, in ngspice.
pub fn run_vendor(plan: &Plan, deck: &Deck, mode: Mode, model: &str, run: &Run, wall: Duration) -> Result<Vec<Wave>, NgFail> {
    let sig = signals(plan);
    vendor_tran(&plan.bench(run), &plan.nets(), deck, mode, model, run.stop, run.tmax, wall, &sig.iter().map(|x| x.as_str()).collect::<Vec<_>>()).map(waves)
}

/// The network of a part: from the vendor's text, or from the converted deck when the text holds something only that
/// writes as elements (an LTspice A device). With the deck and the model name it came from.
pub(super) fn network_of<'a>(raw: (&'a Deck, &'a str), conv: Option<(&'a Deck, &'a str)>, kind: &str, npins: usize) -> Result<(Network, &'a Deck, &'a str, bool), FitError> {
    let mut why = vec![];
    for (d, m, lt) in [Some((raw.0, raw.1, true)), conv.map(|(d, m)| (d, m, false))].into_iter().flatten() {
        match network::translate_in(d, m, kind, lt) {
            Ok(n) if n.npins == npins => return Ok((n, d, m, lt)),
            Ok(n) => why.push(format!("{} pins in the deck, {npins} in the catalog", n.npins)),
            Err(e) => why.push(e),
        }
    }
    why.dedup();
    Err(why.join(". ").into())
}

/// `deck` with the default of the model's parameter `key` set to `val`, when the model has it. TI's transient models carry
/// `STEADY_STATE`: 1 starts them at their operating point, without the milliseconds of soft start.
fn with_default(deck: &Deck, model: &str, key: &str, val: &str) -> Deck {
    let mut d = deck.clone();
    let (mut inside, want) = (false, model.to_ascii_uppercase());
    for l in d.lines.iter_mut() {
        let u = l.to_ascii_uppercase();
        if u.starts_with(".SUBCKT") {
            inside = u.split_whitespace().nth(1) == Some(want.as_str());
        } else if !u.starts_with('+') {
            inside = false;
        }
        if !inside {
            continue;
        }
        let at = u.match_indices(&format!("{key}=")).map(|(i, _)| i).find(|i| *i == 0 || !(u.as_bytes()[*i - 1].is_ascii_alphanumeric() || u.as_bytes()[*i - 1] == b'_'));
        if let Some(i) = at {
            let s = i + key.len() + 1;
            let e = l[s..].find(char::is_whitespace).map_or(l.len(), |j| s + j);
            l.replace_range(s..e, val);
        }
    }
    d
}

/// The run both simulators do: as long as the live engine took to settle, at least the periods that are measured, then
/// the load step.
fn compared(first: &Run, freq: f64, steps: f64) -> Run {
    let per = 1.0 / freq;
    let t_step = (PERIODS.0 * per).max(if first.stop > 400e-6 { first.stop } else { 0.0 });
    Run { t_step, stop: t_step + PERIODS.1 * per, tmax: per / steps, ..*first }
}

fn read(w: &[Wave], run: &Run) -> Vec<Figures> {
    w.iter().map(|w| w.figures(run.t_step, run.stop)).collect()
}

const TOO_SLOW: &str = "the live engine is too slow for it";

/// The start of the compared runs: the output (both of them) the part settles at in the live engine, and its lowest
/// switching frequency. The first filter with steady switching counts, else the steadier one.
fn settle(plan: &Plan, net: &Network, topology: Topology, vin: f64, low: bool, share: f64, wall: Duration) -> Result<(Run, f64), FitError> {
    let t0 = Instant::now();
    let mut best: Option<(f64, Run, f64)> = None;
    let mut last = String::new();
    for filter in 0..FILTERS.len() {
        let (vout, load) = if topology == Topology::Buck { (1.2, 1.0 * share) } else { (10.0, 0.2 * share) };
        let mut run = Run { topology, vin, low, vout, vout2: vout, load, filter, t_step: 1.0, stop: 400e-6, tmax: 40e-9 };
        let mut dead = false;
        for n in 0..8 {
            // a part that needs a quarter of the time for its first 0.4 ms does not get through the rest
            let left = wall.saturating_sub(t0.elapsed()).min(if n == 0 { wall / 4 } else { wall });
            if left.is_zero() {
                break;
            }
            let t1 = Instant::now();
            let w = match run_live(plan, net, &run, left) {
                Ok(w) => w,
                Err(_) if t1.elapsed() >= left => {
                    dead = true;
                    break;
                }
                Err(m) if best.is_none() => return Err(m),
                Err(_) => break,
            };
            let end = run.stop;
            let (mut good, mut fits, mut moves, mut freq, mut spread) = (true, true, 0.0f64, f64::INFINITY, 0.0f64);
            let mut ends = [run.vout, run.vout2];
            let mut says = vec![];
            for (w, v) in w.iter().zip(ends.iter_mut()) {
                let (a, b, f) = (w.mean(0.6 * end, 0.8 * end), w.mean(0.8 * end, end), w.freq(0.6 * end, end));
                good &= b.is_finite() && b > 0.3 && f > 15e3 && if topology == Topology::Boost { b > 1.1 * vin } else { b < 0.95 * vin };
                let m = ((b - a) / b).abs();
                moves = if m.is_nan() { f64::INFINITY } else { moves.max(m) };
                // the load is a resistor for the output the run started from: at another output the part may be in its limit
                fits &= (b - *v).abs() < 0.1 * *v;
                freq = freq.min(f);
                spread = spread.max(w.spread(0.6 * end, end));
                says.push(format!("{} V, {} Hz, moving by {}", sig(b), sig(f), pct(m)));
                if b.is_finite() && b > 0.3 && b < 60.0 {
                    *v = b;
                }
            }
            last = says.join(" and ");
            dead = freq == 0.0;
            if good && moves < 5e-3 && fits {
                if best.as_ref().is_none_or(|x| spread < x.0) {
                    best = Some((spread, Run { vout: ends[0], vout2: ends[1], ..run }, freq));
                }
                break;
            }
            if moves >= 5e-3 {
                run.stop *= 2.0;
            } else if !good {
                break;
            }
            [run.vout, run.vout2] = ends;
        }
        if best.as_ref().is_some_and(|x| x.0 < STEADY) || (best.is_none() && dead) {
            break;
        }
    }
    match best {
        Some((_, run, freq)) => Ok((run, freq)),
        None if last.is_empty() => Err(TOO_SLOW.into()),
        None => Err(format!("it does not settle in the live engine with {} A ({last})", sig(if topology == Topology::Buck { share } else { 0.2 * share })).into()),
    }
}

/// The vendor's network in a converter, against the vendor model in the same converter. `raw` is the vendor's text, `conv`
/// the converted deck; the reference is the first of them that runs. `Ok(None)` with a
/// reason: the part is not one for this check, or it did not pass.
#[allow(clippy::too_many_arguments)]
pub fn try_switcher(job: &EquivJob, raw: (&Deck, &str), conv: Option<(&Deck, &str)>, pins: &[String], timeout: Duration, limit: f64, dead: &mut bool, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let Some(plan) = plan_of(&job.kind, pins) else { return Ok(None) };
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    let mut no = |m: String| {
        if dbg {
            eprintln!("switcher[{}]: {m}", job.mpn);
        }
        // a result over a limit, or no result
        *why = Some(if m.starts_with("over ") { m } else { format!("{}: {m}", Circuit::Converter.not_compared()) });
        Ok(None)
    };
    let (net, from, name, lt) = match network_of(raw, conv, &job.kind, pins.len()) {
        Ok(x) => x,
        Err(m) => return no(m.into()),
    };
    // both runs start at the operating point when the model offers it
    let steady = |d: &Deck, m: &str| with_default(d, m, "STEADY_STATE", "1");
    let raw_s = steady(raw.0, raw.1);
    let net_s = match network::translate_in(&steady(from, name), name, &job.kind, lt) {
        Ok(n) => n,
        Err(m) => return no(m),
    };
    // the first circuit as a file for the app and as a deck, to look at a part that does not start
    if let Some(dir) = std::env::var_os("BSPICE_EQUIV_BENCH_DUMP") {
        let run = Run { topology: Topology::Buck, vin: 12.0, low: false, vout: 1.2, vout2: 1.2, load: 1.0, filter: 0, t_step: 1.0, stop: 400e-6, tmax: 40e-9 };
        let b = plan.bench(&run);
        let file = std::path::Path::new(&dir).join(&job.id);
        crate::ng::dump_file(&file.with_extension("cir"), &format!("{}\nXDUT {} {name}\n", b.spice.join("\n"), plan.nets().join(" ")));
        crate::ng::dump_file(&file.with_extension("bsc"), &b.doc(&plan.nets(), &net_s).to_string());
    }
    let mut miss = vec![];
    let mut found = None;
    let t0 = Instant::now();
    // a shutdown pin is high for run on most parts (LM5005 SD, LM2841 SHDN), on the others low
    let ways: &[bool] = if plan.roles.contains(&Role::EnLow) { &[false, true] } else { &[false] };
    'trials: for ((t, vin), low) in TRIALS.iter().flat_map(|x| ways.iter().map(move |w| (*x, *w))) {
        if t == Topology::Boost && plan.outside() {
            continue;
        }
        for share in [1.0, 0.25] {
            let left = (timeout * WALLS[0]).saturating_sub(t0.elapsed()).min(timeout * WALLS[0] / 2);
            if left.is_zero() {
                break 'trials;
            }
            let (first, freq) = match settle(&plan, &net_s, t, vin, low, share, left) {
                Ok(x) => x,
                Err(m) => {
                    // a small part may only start with the small load (TPS62170 and LM43600 are 500 mA parts)
                    let slow = m == TOO_SLOW.into();
                    miss.push(format!("{t:?} from {vin} V: {m}"));
                    if slow {
                        break;
                    }
                    continue;
                }
            };
            let run = compared(&first, freq, STEPS[0]);
            let live = match run_live(&plan, &net_s, &run, timeout * WALLS[1]) {
                Ok(w) => read(&w, &run),
                Err(m) => return no(format!("the live converter stops: {m}")),
            };
            if live.iter().all(|f| f.dip > -FALL * f.vout) {
                found = Some((first, freq, live));
                break 'trials;
            }
            miss.push(format!("{t:?} from {vin} V: its output falls with the load of {} A", sig(first.load * LOAD_STEP)));
        }
    }
    let Some((first, freq, mut live)) = found else { return no(miss.join(". ")) };
    let conv_s = conv.map(|(d, m)| (steady(d, m), m));
    let t0 = Instant::now();
    let mut out: Option<(Run, Vec<Figures>, Vec<Figures>, f64, String)> = None;
    for steps in STEPS {
        let run = compared(&first, freq, steps);
        if dbg {
            eprintln!("switcher[{}]: settles at {freq:.0} Hz; compared run {run:?}", job.mpn);
        }
        if steps != STEPS[0] {
            live = match run_live(&plan, &net_s, &run, timeout * WALLS[1]) {
                Ok(w) => read(&w, &run),
                Err(m) => return no(format!("the live converter stops: {m}")),
            };
        }
        let vendor = match vendor_first((&raw_s, raw.1), conv_s.as_ref().map(|(d, m)| (d, *m)), dead, |d, m, mode| {
            let left = (timeout * WALLS[2]).saturating_sub(t0.elapsed()).max(Duration::from_secs(1));
            run_vendor(&plan, d, mode, m, &run, left)
        })? {
            Ok(w) => read(&w, &run),
            Err(m) => return no(m.into()),
        };
        // the larger difference of the outputs, figure by figure
        let mut d = [0.0f64; 4];
        for (v, l) in vendor.iter().zip(&live) {
            for (m, x) in d.iter_mut().zip(differences(v, l)) {
                *m = if x.is_nan() { f64::INFINITY } else { m.max(x) };
            }
        }
        let max = d.iter().copied().fold(0.0, f64::max);
        if dbg {
            eprintln!("switcher[{}]: {:.0} s vendor {vendor:?} live {live:?} differences {d:?}", job.mpn, t0.elapsed().as_secs_f64());
        }
        let figures = format!("output {}, ripple {}, frequency {}, load step {}", pct(d[0]), pct(d[1]), pct(d[2]), pct(d[3]));
        out = Some((run, vendor, live.clone(), max, figures));
        if max <= limit {
            break;
        }
    }
    let Some((run, vendor, live, max, figures)) = out else { return Ok(None) };
    if !(max <= limit) {
        return no(format!("over {} in the converter: {figures}", pct(limit)));
    }
    let circuit = match run.topology {
        Topology::Buck => "buck",
        Topology::Boost => "boost",
    };
    let n = net.units.len();
    let both: Vec<String> = live
        .iter()
        .zip(&vendor)
        .map(|(l, v)| {
            format!(
                "output {} V and {} V, ripple {} V and {} V, frequency {} Hz and {} Hz, load step {} V and {} V",
                sig(l.vout),
                sig(v.vout),
                sig(l.ripple),
                sig(v.ripple),
                sig(l.freq),
                sig(v.freq),
                sig(l.dip),
                sig(v.dip)
            )
        })
        .collect();
    let (ind, cap, esr) = FILTERS[run.filter];
    let detail = format!(
        "The vendor's own network, {n} elements and {} internal nodes, in a {circuit} converter from {} V with {} uH, {} uF and {} mOhm, and a load step from {} A to {} A. Live and vendor: {}. Limit {} each.",
        net.nodes,
        run.vin,
        sig(ind * 1e6),
        sig(cap * 1e6),
        sig(esr * 1e3),
        sig(run.load),
        sig(run.load * LOAD_STEP),
        both.join(". Second output: "),
        pct(LIMIT)
    );
    match proven(job, &net, &plan.bench(&run).held(0.0).doc(&plan.nets(), &net), max / LIMIT, max, &format!("{circuit} converter"), &[figures], detail) {
        Ok(o) => Ok(Some(o)),
        Err(m) => no(m.into()),
    }
}

/// The first deck the vendor model runs in: the converted one, then the vendor's text. `Ok(Err)`: neither ran, with the reason.
pub(super) fn vendor_first<T>(raw: (&Deck, &str), conv: Option<(&Deck, &str)>, dead: &mut bool, mut run: impl FnMut(&Deck, &str, Mode) -> Result<T, NgFail>) -> Result<Result<T, FitError>, NgFail> {
    let mut fails = vec![];
    for (d, m, mode) in conv.map(|(d, m)| (d, m, Mode::Native)).into_iter().chain([(raw.0, raw.1, Mode::Ltpsa)]) {
        match run(d, m, mode) {
            Ok(w) => return Ok(Ok(w)),
            Err(mut f) if f.fatal => {
                *dead = true;
                fails.push(format!("{mode:?}: {}", f.message));
                f.message = fails.join(". ");
                return Err(f);
            }
            Err(f) => fails.push(format!("{mode:?}: {}", f.message.chars().take(90).collect::<String>())),
        }
    }
    Ok(Err(format!("the vendor model does not run in it ({})", fails.join(". ")).into()))
}

/// The record of a network proven in a circuit, when that circuit (`doc`) starts in the live view and is fast enough for
/// it. `err` is the worst difference over its limit, `max` the worst difference.
#[allow(clippy::too_many_arguments)]
pub(super) fn proven(job: &EquivJob, net: &Network, doc: &Value, err: f64, max: f64, circuit: &str, figures: &[String], detail: String) -> Result<EquivOut, FitError> {
    match network::live_cost_in(doc) {
        Ok(c) if network::live_over_budget(&c) => return Err("the network is too slow for the live view".into()),
        Ok(_) => {}
        Err(m) => return Err(format!("the live start fails: {m}").into()),
    }
    let mut ht = HowText::new(format!("Measured on the vendor model in a {circuit}"));
    ht.figure(format!("the vendor's own network, {} elements", net.units.len()));
    for f in figures {
        ht.figure(f.clone());
    }
    Ok(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "network".into(),
        equiv: Some(network::equiv_value(net)),
        err: sig(err),
        max: sig(max),
        limit: 1.0,
        over_limit: false,
        how: ht.how(),
        detail,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn only_a_converter_with_one_internal_switch_has_a_plan() {
        let p = plan_of("regulator", &pins("BOOT EN GND PH VIN VSENSE")).unwrap();
        assert_eq!(p.nets(), pins("BOOT EN 0 SW VIN FB"));
        assert!(!p.fixed());
        let p = plan_of("regulator", &pins("EN GND PGOOD SW1 SW2 VIN VOUT")).unwrap();
        assert!(p.fixed());
        assert_eq!(p.nets(), pins("EN 0 PG SW SW VIN VOUT"));
        assert!(plan_of("regulator", &pins("IN OUT GND ADJ")).is_none(), "a linear regulator");
        let p = plan_of("regulator", &pins("VIN GND FB SW HO LO VCC")).unwrap();
        assert!(p.outside() && p.nets()[4..] == pins("HG LG VCC")[..], "a controller with two outside switches");
        assert_eq!(plan_of("regulator", &pins("EN SW VBST DRVH DRVL VFB TRIP V5IN GND")).unwrap().nets()[7], "V5");
        assert_eq!(plan_of("regulator", &pins("VREG EN SW VBST DRVH DRVL VDD VFB GND")).unwrap().nets()[..7], pins("VCC EN SW BOOT HG LG V5")[..]);
        assert!(plan_of("regulator", &pins("VIN GND FB SW GATE VCC")).is_none(), "one outside switch");
        assert!(plan_of("opamp", &pins("BOOT EN GND PH VIN VSENSE")).is_none());
    }

    #[test]
    fn the_figures_of_a_known_wave() {
        // 1.2 V with a 10 mV triangle at 500 kHz, and a dip of 30 mV that recovers after the step
        let (f, t_step, stop) = (500e3, 300e-6, 400e-6);
        let mut w = Wave::default();
        for k in 0..=80_000 {
            let t = k as f64 * 5e-9;
            let x = (t * f).fract();
            let tri = if x < 0.5 { 4.0 * x - 1.0 } else { 3.0 - 4.0 * x };
            let dip = if t > t_step { let u = (t - t_step) / 20e-6; 0.03 * std::f64::consts::E * u * (-u).exp() } else { 0.0 };
            w.t.push(t);
            w.vout.push(1.2 + 5e-3 * tri - dip);
            w.sw.push(if x < 0.1 { 12.0 } else { 0.0 });
        }
        let g = w.figures(t_step, stop);
        assert!((g.vout - 1.2).abs() < 1e-4 && (g.ripple - 0.01).abs() < 1e-4, "{g:?}");
        assert!((g.freq / f - 1.0).abs() < 1e-3 && (g.dip + 0.03).abs() < 3e-4, "{g:?}");
        assert!(differences(&g, &g).iter().all(|d| *d == 0.0));
        let d = differences(&g, &Figures { vout: 1.212, ripple: 0.012, freq: 450e3, dip: -0.015 });
        assert!((d[0] - 0.01).abs() < 1e-3 && (d[1] - 0.2).abs() < 0.02 && (d[2] - 0.1).abs() < 1e-3 && (d[3] - 0.5).abs() < 0.02, "{d:?}");
    }

    #[test]
    fn the_steady_state_start_is_set_in_the_models_own_defaults() {
        let d = crate::deck::Deck { lines: [".SUBCKT X A B PARAMS: STEADY_STATE=0 FOO_STEADY_STATE=3", "R1 A B 1k", ".ENDS"].iter().map(|s| s.to_string()).collect(), origin: vec![None; 3], ..Default::default() };
        let e = with_default(&d, "x", "STEADY_STATE", "1");
        assert_eq!(e.lines[0], ".SUBCKT X A B PARAMS: STEADY_STATE=1 FOO_STEADY_STATE=3");
        assert_eq!(e.lines[1..], d.lines[1..]);
    }

    /// A small voltage-mode buck controller with an internal switch, in PSpice's text: oscillator, ramp, error amplifier, PWM
    /// comparator with latch and a soft start by its initial values.
    const BUCK: &str = "* t\n.SUBCKT MYBUCK VIN SW GND FB EN\nVREF REF GND 0.6\nVOSC RAMP GND PULSE(0 1 0 1.9u 10n 10n 2u)\nEEA EA GND VALUE={LIMIT(20*(V(REF,FB))+0.2,0,0.9)}\nREA EA EAF 10k\nCEA EAF GND 1n IC=0.1\nEPWM PW GND VALUE={IF(V(EAF)>V(RAMP) & V(EN)>1,5,0)}\nRPW PW PWF 10\nCPW PWF GND 1n IC=0\nS1 VIN SW PWF GND SWM\nRSW SW GND 1MEG\n.MODEL SWM VSWITCH(RON=50m ROFF=1MEG VON=3 VOFF=2)\n.ENDS\n";

    #[test]
    fn a_controller_with_two_outputs_gets_a_converter_for_each() {
        let p = plan_of("regulator", &pins("CS1 CS2 DRVH1 DRVH2 DRVL1 DRVL2 EN1 EN2 PGOOD PwrPd SW1 SW2 VBST1 VBST2 VCLK VFB1 VFB2 VIN VO1 VREG3 VREG5")).unwrap();
        assert_eq!(p.nets().join(" "), "ILIM ILIM2 HG HG2 LG LG2 EN EN PG 0 SW SW2 BOOT BOOT2 X14 FB FB2 VIN VOUT VCC3 VCC");
        let b = p.bench(&Run { topology: Topology::Buck, vin: 12.0, low: false, vout: 1.2, vout2: 1.0, load: 1.0, filter: 0, t_step: 1.0, stop: 1e-3, tmax: 1e-8 });
        for net in ["VOUT2", "SW2", "HG2", "BOOT2", "FB2"] {
            assert!(b.nets.iter().any(|n| n == net), "{net}");
        }
        // two switch nodes of one output (a buck-boost) are not two converters
        assert!(plan_of("regulator", &pins("AGND BOOT1 BOOT2 COMP EN FB HDRV1 HDRV2 LDRV1 LDRV2 PGND SW1 SW2 VCC VIN VOSNS")).is_none());
    }

    #[test]
    fn a_buck_runs_live_against_its_vendor_model() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-switcher-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("b.lib");
        std::fs::write(&file, BUCK).unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        w.timeout = Duration::from_secs(60);
        let r = w.run_multi(&EquivJob { id: "B".into(), mpn: "MYBUCK".into(), kind: "regulator".into(), path: file, line: 2, native_only: false, mode: "multi".into() }, &[]);
        std::fs::remove_dir_all(&dir).ok();
        let o = r.chosen.unwrap_or_else(|| panic!("no live fit: {:?} {:?}", r.why, r.rejected.map(|x| x.reason)));
        assert_eq!((o.family.as_str(), o.over_limit), ("network", false), "{} {}", o.how, o.detail);
        assert!(o.how.contains("in a buck converter") && o.how.chars().count() <= HOW_MAX, "{}", o.how);
        assert!(o.max <= LIMIT, "{} ({})", o.max, o.detail);
    }

    /// One run of the small buck with what `set` changes on the worker.
    fn run_buck(tag: &str, mpn: &str, text: &str, set: impl Fn(&mut crate::equiv::EquivWorker)) -> crate::equiv::MultiRun {
        let dir = std::env::temp_dir().join(format!("bs-switcher-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("b.lib");
        std::fs::write(&file, text).unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        w.timeout = Duration::from_secs(60);
        set(&mut w);
        let r = w.run_multi(&EquivJob { id: "B".into(), mpn: mpn.into(), kind: "regulator".into(), path: file, line: 2, native_only: false, mode: "multi".into() }, &[]);
        std::fs::remove_dir_all(&dir).ok();
        r
    }

    #[test]
    fn a_network_that_passes_its_pins_and_misses_in_the_converter_is_not_live() {
        bs_ngspice::require_ngspice!();
        // with a capacitor on both ends of the switch the pins pass; two switch pins fit no converter, and the text says so
        let buck = BUCK.replace("RSW SW GND 1MEG", "RSW SW GND 1MEG\nCSW SW GND 1n\nCIN VIN GND 1n");
        let r = run_buck("pins", "MYBUCK", &buck.replace(" EN\n", " LX\n").replace("V(EN)", "V(LX)"), |_| {});
        let o = r.chosen.unwrap_or_else(|| panic!("the pins do not pass: {:?} {:?}", r.why, r.over.iter().map(|o| &o.how).collect::<Vec<_>>()));
        assert!(o.family == "network" && !o.over_limit && o.how.ends_with("Not compared in a converter."), "{}", o.how);
        // a miss: the converter runs, and its differences are over the limit of this run
        let r = run_buck("miss", "MYBUCK", &buck, |w| w.converter_limit = 1e-9);
        assert!(r.chosen.is_none(), "live by its pins: {:?}", r.chosen.map(|o| o.how));
        let why = r.why.expect("a reason");
        assert!(why.starts_with("over ") && why.contains("in the converter: output ") && why.contains("frequency "), "{why}");
        // no result: the converter was left out after it stopped twice
        let r = run_buck("left-out", "MYBUCK", &buck, |w| w.no_converter = true);
        assert!(r.chosen.is_none() && r.why.as_deref() == Some("not compared in a converter"), "{:?} {:?}", r.why, r.chosen.map(|o| o.how));
    }
}
