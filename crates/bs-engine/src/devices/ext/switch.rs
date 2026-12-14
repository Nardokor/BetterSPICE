//! `sw`: mechanical switches (DEVICES_EXT A4).
//!
//! `state` is the lever position: spst/dpst 1 = closed; spdt/toggle/slide/
//! dpdt 0 = com-a, 1 = com-b; push_no/push_nc/tact4/micro 1 = pressed (the
//! UI holds it while the mouse is down; `pressed` is accepted as an alias);
//! reed 1 = magnet present (or `b_field` >= `b_close`, release below 0.6 x);
//! dipN bit k = switch k+1 on; rotary 0..positions-1 joins com-p(state+1).
//! A change set through `Live::set_param` applies at the next accepted time
//! point. Contacts that open start at once; on spdt/dpdt/rotary transfers
//! the closing contact starts `t_break` later (break before make). Every
//! closing bounces for `bounce` seconds (common::Contact).

use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Device, DigitalValue};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};

pub const VARIANTS: &[&str] = &[
    "spst", "spdt", "toggle", "slide", "dpst", "dpdt", "push_no", "push_nc", "tact4", "micro", "reed", "dip1", "dip2", "dip3", "dip4",
    "dip5", "dip6", "dip7", "dip8", "dip9", "dip10", "rotary",
];

const P_SPST: &[&str] = &["com", "a"];
const P_SPDT: &[&str] = &["com", "a", "b"];
const P_DPST: &[&str] = &["com1", "a1", "com2", "a2"];
const P_DPDT: &[&str] = &["com1", "a1", "b1", "com2", "a2", "b2"];
const P_TACT: &[&str] = &["a1", "a2", "b1", "b2"];
const P_MICRO: &[&str] = &["com", "nc", "no"];
const P_DIP: &[&str] = &[
    "com1", "a1", "com2", "a2", "com3", "a3", "com4", "a4", "com5", "a5", "com6", "a6", "com7", "a7", "com8", "a8", "com9", "a9", "com10", "a10",
];
const P_ROT: &[&str] = &["com", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8"];
const DIP_COUNTS: [[usize; 1]; 10] = [[2], [4], [6], [8], [10], [12], [14], [16], [18], [20]];

fn dip_n(variant: Option<&str>) -> Option<usize> {
    let n: usize = variant?.strip_prefix("dip")?.parse().ok()?;
    (1..=10).contains(&n).then_some(n)
}

pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    if kind != "sw" {
        return None;
    }
    if let Some(n) = dip_n(variant) {
        return Some(&P_DIP[..2 * n]);
    }
    Some(match variant {
        Some("spdt") | Some("toggle") | Some("slide") => P_SPDT,
        Some("dpst") => P_DPST,
        Some("dpdt") => P_DPDT,
        Some("tact4") => P_TACT,
        Some("micro") => P_MICRO,
        Some("rotary") => P_ROT,
        _ => P_SPST,
    })
}

pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    if kind != "sw" {
        return None;
    }
    if let Some(n) = dip_n(variant) {
        return Some(&DIP_COUNTS[n - 1]);
    }
    Some(match pin_names(kind, variant)?.len() {
        2 => &[2],
        3 => &[3],
        4 => &[4],
        6 => &[6],
        _ => &[9],
    })
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    if kind != "sw" {
        return None;
    }
    Some(vec![
        range("state", 0.0, 1023.0),
        gt0("ron"),
        gt0("roff"),
        ge0("bounce"),
        range("positions", 2.0, 8.0),
        gt0("b_close"),
        ge0("b_field"),
        gt0("imax"),
        ge0("t_break"),
        range("pressed", 0.0, 1.0),
    ])
}

/// Number of lever states.
fn positions(p: &Part) -> u32 {
    if let Some(n) = dip_n(p.variant.as_deref()) {
        return 1 << n;
    }
    match p.variant.as_deref() {
        // NaN (reported as E_PARAM by the range check) must not become 0 positions here
        Some("rotary") => p.num("positions", 8.0).round().max(2.0).min(8.0) as u32,
        _ => 2,
    }
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    if let Some(v) = p.variant.as_deref() {
        if !VARIANTS.contains(&v) {
            out.push(variant_err(p, VARIANTS));
            return;
        }
    }
    let s = p.num("state", 0.0);
    let np = positions(p);
    if (0.0..=1023.0).contains(&s) && (s.fract() != 0.0 || s >= np as f64) {
        out.push(param_err(
            p,
            "state",
            format!(
                "{} (sw {}) parameter state = {} is out of range. Allowed values: 0 to {} (whole numbers).",
                p.id,
                p.variant.as_deref().unwrap_or("spst"),
                fmt(s),
                np - 1
            ),
            format!("Set {} state to a whole number from 0 to {}.", p.id, np - 1),
        ));
    }
    let (ron, roff) = (p.num("ron", 0.02), p.num("roff", 1e9));
    if ron > 0.0 && roff > 0.0 {
        order_check(p, "ron", ron, "roff", roff, out);
    }
}

pub fn dc_info(p: &Part) -> DcInfo {
    let n = p.pins.len();
    let groups: Vec<Vec<usize>> = if dip_n(p.variant.as_deref()).is_some() || p.variant.as_deref() == Some("dpst") {
        (0..n / 2).map(|k| vec![2 * k, 2 * k + 1]).collect()
    } else if p.variant.as_deref() == Some("dpdt") {
        vec![vec![0, 1, 2], vec![3, 4, 5]]
    } else {
        vec![(0..n).collect()]
    };
    DcInfo { groups, vbranches: vec![], ibranches: vec![], optional: vec![] }
}

#[derive(Clone, Copy, Debug)]
enum Rule {
    /// Closed when bit k of the state is set.
    Bit(u32),
    /// Closed when the state equals the value.
    Eq(u32),
    /// Always closed (tact4 internal joins).
    On,
}

impl Rule {
    fn closed(self, s: u32) -> bool {
        match self {
            Rule::Bit(k) => (s >> k) & 1 == 1,
            Rule::Eq(v) => s == v,
            Rule::On => true,
        }
    }
}

struct Pole {
    c: Contact,
    rule: Rule,
    a: usize,
    b: usize,
}

pub struct Sw {
    id: String,
    poles: Vec<Pole>,
    momentary: bool,
    reed: bool,
    b_close: f64,
    magnet: bool,
    state: u32,
    want: u32,
    /// Break-before-make gap on transfers (0 for independent contacts).
    t_break: f64,
    bounce: f64,
    imax: f64,
    width: u8,
    warned: bool,
    diags: Vec<Diag>,
}

fn read_state(p: &Part, momentary: bool) -> u32 {
    let s = if momentary && !p.has("state") { p.num("pressed", 0.0) } else { p.num("state", 0.0) };
    s.max(0.0).round() as u32
}

/// The contacts of a switch (pin, pin, when it is closed) and whether the lever transfers between them.
fn contacts(p: &Part) -> (Vec<(usize, usize, Rule)>, bool) {
    let var = p.variant.as_deref();
    let n = p.nets.len();
    let mut list: Vec<(usize, usize, Rule)> = Vec::new();
    let mut transfer = false;
    if dip_n(var).is_some() {
        for k in 0..n / 2 {
            list.push((2 * k, 2 * k + 1, Rule::Bit(k as u32)));
        }
    } else {
        match var {
            Some("spdt") | Some("toggle") | Some("slide") | Some("micro") => {
                list.extend([(0, 1, Rule::Eq(0)), (0, 2, Rule::Eq(1))]);
                transfer = true;
            }
            Some("dpst") => list.extend([(0, 1, Rule::Bit(0)), (2, 3, Rule::Bit(0))]),
            Some("dpdt") => {
                list.extend([(0, 1, Rule::Eq(0)), (0, 2, Rule::Eq(1)), (3, 4, Rule::Eq(0)), (3, 5, Rule::Eq(1))]);
                transfer = true;
            }
            Some("push_nc") => list.push((0, 1, Rule::Eq(0))),
            Some("tact4") => list.extend([(0, 1, Rule::On), (2, 3, Rule::On), (0, 2, Rule::Bit(0))]),
            Some("rotary") => {
                let np = positions(p) as usize;
                for k in 1..n.min(np + 1) {
                    list.push((0, k, Rule::Eq(k as u32 - 1)));
                }
                transfer = true;
            }
            _ => list.push((0, 1, Rule::Bit(0))),
        }
    }
    (list, transfer)
}

/// Every contact at the lever position (or magnet) the file gives: (pin, pin, closed).
pub fn contact_states(p: &Part) -> Vec<(usize, usize, bool)> {
    let var = p.variant.as_deref();
    let momentary = matches!(var, Some("push_no") | Some("push_nc") | Some("tact4") | Some("micro"));
    let magnet = var == Some("reed") && p.num("b_field", 0.0) >= p.num("b_close", 1e-3);
    let state = if magnet { 1 } else { read_state(p, momentary) };
    contacts(p).0.into_iter().map(|c| (c.0, c.1, c.2.closed(state))).collect()
}

/// The contacts closed at the lever position (or magnet) the file gives: (pin, pin) pairs.
pub fn closed_pairs(p: &Part) -> Vec<(usize, usize)> {
    contact_states(p).into_iter().filter(|c| c.2).map(|c| (c.0, c.1)).collect()
}

impl Sw {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref();
        if let Some(v) = var {
            if !VARIANTS.contains(&v) {
                return Err(variant_err(p, VARIANTS));
            }
        }
        let momentary = matches!(var, Some("push_no") | Some("push_nc") | Some("tact4") | Some("micro"));
        let reed = var == Some("reed");
        let lever = read_state(p, momentary);
        let (ron, roff) = (p.num("ron", 0.02), p.num("roff", 1e9));
        let (list, transfer) = contacts(p);
        let b_close = p.num("b_close", 1e-3);
        let magnet = reed && p.num("b_field", 0.0) >= b_close;
        let state = if magnet { 1 } else { lever };
        let poles = list
            .into_iter()
            .map(|(a, b, r)| Pole { c: Contact::new(p.nets[a], p.nets[b], ron, roff, T_EDGE, r.closed(state)), rule: r, a, b })
            .collect();
        let small = (momentary && var != Some("micro")) || dip_n(var).is_some();
        let width = match (dip_n(var), var) {
            (Some(k), _) => k as u8,
            (_, Some("rotary")) => 3,
            _ => 1,
        };
        Ok(Box::new(Sw {
            id: p.id.clone(),
            poles,
            momentary,
            reed,
            b_close,
            magnet,
            state,
            want: state,
            t_break: if transfer { p.num("t_break", 1e-3) } else { 0.0 },
            bounce: p.num("bounce", 0.0),
            imax: p.num("imax", if small { 0.05 } else { 3.0 }),
            width,
            warned: false,
            diags: Vec::new(),
        }))
    }
}

impl Device for Sw {
    fn setup(&mut self, s: &mut Setup) {
        for p in self.poles.iter_mut() {
            p.c.setup(s);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for p in &self.poles {
            p.c.load(cx);
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        if !self.warned {
            if let Some(i) = self.poles.iter().map(|p| p.c.current_at(a.x, t).abs()).find(|&i| i > self.imax) {
                self.warned = true;
                self.diags.push(rating(&self.id, "contact current", i, "A", "imax", self.imax, t));
            }
        }
        let mut ch = false;
        if self.want != self.state {
            self.state = self.want;
            let s = self.state;
            for p in self.poles.iter_mut() {
                let want = p.rule.closed(s);
                if a.dc {
                    p.c.set_now(want);
                } else if want != p.c.closed() {
                    if want {
                        p.c.go(t + self.t_break, true, self.bounce);
                    } else {
                        p.c.go(t, false, 0.0);
                    }
                }
            }
            ch = true;
        }
        for p in self.poles.iter_mut() {
            ch |= p.c.accept(t);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.poles.iter().map(|p| p.c.next_breakpoint(t)).fold(f64::INFINITY, f64::min)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for p in &self.poles {
            let i = p.c.current(x);
            out[p.a] += i;
            out[p.b] -= i;
        }
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("state", self.ui_state(x)));
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.state as f64
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        if self.width == 1 {
            out.push(DigitalValue::bit("state", self.state != 0));
        } else {
            out.push(DigitalValue::bus("state", self.width, self.state as u64));
        }
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let lever = read_state(p, self.momentary);
        if self.reed {
            let b = p.num("b_field", 0.0);
            self.b_close = p.num("b_close", 1e-3);
            if b >= self.b_close {
                self.magnet = true;
            } else if b < 0.6 * self.b_close {
                self.magnet = false;
            }
        }
        self.want = if self.magnet { 1 } else { lever };
        self.bounce = p.num("bounce", 0.0);
        let (ron, roff) = (p.num("ron", 0.02), p.num("roff", 1e9));
        for q in self.poles.iter_mut() {
            q.c.set_r(ron, roff);
        }
        Ok(true)
    }
}
