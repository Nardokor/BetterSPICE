//! Linear regulators and voltage references of the multi-pin family (`bspice models equiv --family multi`, `models
//! generic`). A regulator subcircuit maps onto the engine's `ldo` block with real pins (fixed, negative, enable,
//! adjustable) or the `reg` LDO block; a reference maps onto `reg` kind `ref` (series: input, output, ground, with
//! dropout and line regulation) or the `vref` block (shunt).
//!
//! The vendor model is measured in ngspice on the same benches the fitted engine part is then run on; every measured
//! figure's error is compared with its limit and the worst ratio is the record's error (`err`, `limit = 1`):
//!
//! | figure | limit |
//! |---|---|
//! | output voltage | 1 % |
//! | dropout (500 ohm load, 10 mA, half the current limit) | 15 % |
//! | current limit | 15 % |
//! | line and load regulation (output against the vendor's at the measured points) | 0.2 % of the output |
//! | PSRR at 100 Hz, 1 kHz and 10 kHz | 3 dB |
//! | ground current (input current minus the load current) | 25 % |
//!
//! Pin roles come from the names (`ic::name_role`), else from the vendor's header comments (pin-order rows, ADI
//! ladders, named pin lines, a pin-order sentence), else â€” three-pin parts only â€” from measurement: each (in, out,
//! reference) order is probed and the one that regulates is kept. Three-pin regulators map onto the adjustable block
//! with their reference pin as ADJ: with that pin grounded the output is the reference voltage, and a divider on it
//! sets any higher output exactly as a fixed part's ground pin does (a 78xx and an LM317 are the same circuit with a
//! different reference). A part with a ground pin and a feedback pin is told from a floating-ADJ part by its output at
//! two divider ratios (0.375: floating ADJ; 2.25: feedback to ground).

use super::*;
use crate::bench::{Ana, Bench, Class, El, Src};
use crate::ic;
use crate::ng::Plot;
use std::time::Duration;

// ------------------------------------------------------------------------------------------------------ limits

/// Fractional limits: output voltage, dropout, current limit, regulation (of the output), PSRR (dB), ground current.
pub const LIM_VOUT: f64 = 0.01;
pub const LIM_VDO: f64 = 0.15;
pub const LIM_ILIM: f64 = 0.15;
pub const LIM_REG: f64 = 0.002;
pub const LIM_PSRR_DB: f64 = 3.0;
pub const LIM_IQ: f64 = 0.25;

/// The PSRR frequencies (Hz) the limit is checked at.
const PSRR_F: [f64; 3] = [100.0, 1000.0, 10000.0];
/// The default PSRR corner of the engine's input average (Hz): 1 / (2 pi 1 ms).
const PSRR_FC0: f64 = 159.15494309189535;
/// The divider (top, bottom) on an adjustable pin, ohms (the LM317 datasheet's 240 / 720).
const DIV: (f64, f64) = (240.0, 720.0);
/// The second divider used to tell a floating-ADJ part from a feedback-to-ground part.
const DIV2: (f64, f64) = (240.0, 120.0);
/// Load of the line bench (ohms), as the regulator bench in `ic.rs`.
const RL_LINE: f64 = 500.0;
/// Reference bench: output load (ohms).
const RL_REF: f64 = 10e3;
const RS_SHUNT: f64 = 2.2e3;
/// PSRR bench: load and output capacitance.
const RL_PSRR: f64 = 100.0;
const CL_PSRR: f64 = 1e-6;

// ------------------------------------------------------------------------------------------------------ helpers

fn sig3(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

/// "4.7 Âµ" style number (3 significant digits, SI prefix).
fn eng3(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x} ");
    }
    let pre = ["f", "p", "n", "Âµ", "m", "", "k", "M", "G", "T"];
    let mut e = ((x.abs().log10() / 3.0).floor() as i32).clamp(-5, 4);
    let mut v = x / 10f64.powi(3 * e);
    if v.abs() >= 999.5 && e < 4 {
        e += 1;
        v = x / 10f64.powi(3 * e);
    }
    let s = if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    format!("{s} {}", pre[(e + 5) as usize])
}

fn fail(msg: &str) -> NgFail {
    NgFail { kind: "run", message: msg.into(), deck_line: None, lines: vec![], fatal: false }
}

fn dbg(msg: &str) {
    if std::env::var_os("BSPICE_REG_DEBUG").is_some() {
        eprintln!("[reg] {msg}");
    }
}

/// Linear interpolation in a table sorted by x; None outside its ends.
fn at(x: &[f64], y: &[f64], xq: f64) -> Option<f64> {
    if x.len() != y.len() || x.len() < 2 {
        return None;
    }
    let k = x.partition_point(|&xx| xx < xq);
    if k == 0 || k >= x.len() {
        return if (xq - x[x.len() - 1]).abs() < 1e-12 { y.last().copied() } else { None };
    }
    let (x0, x1) = (x[k - 1], x[k]);
    if x1 <= x0 {
        return None;
    }
    Some(y[k - 1] + (y[k] - y[k - 1]) * (xq - x0) / (x1 - x0))
}

fn median(v: &mut Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(v[v.len() / 2])
}

/// Comment lines above the subcircuit (up to 25, nearest last), the same rule as `ic::header_comments`.
fn header_comments(job: &EquivJob) -> Vec<String> {
    let Ok(raw) = std::fs::read(&job.path) else { return vec![] };
    let (text, _) = crate::text::decode(&raw);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    let mut i = job.line.saturating_sub(1);
    while i > 0 && out.len() < 25 {
        i -= 1;
        let t = lines.get(i).map(|s| s.trim()).unwrap_or("");
        if t.starts_with('*') || t.is_empty() {
            if !t.is_empty() {
                out.push(t.to_string());
            }
        } else {
            break;
        }
    }
    out.reverse();
    out
}

fn roles_ok(roles: &[&'static str], class: Class) -> bool {
    let n = |r: &str| roles.iter().filter(|x| **x == r).count();
    match class {
        Class::Reference => roles.iter().any(|r| *r == "k") || (n("in") >= 1 && n("out") == 1 && n("gnd") == 1),
        _ => n("in") >= 1 && n("out") >= 1 && (n("gnd") >= 1 || n("adj") >= 1),
    }
}

/// Roles from the pin names alone (`ic::name_role`); a few unknown pins become `x` (the driver, compensation and
/// current-limit pins of a controller are not the regulator's).
fn roles_from_names(pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    let mapped: Vec<Option<&'static str>> = pins.iter().map(|p| ic::name_role(p, class)).collect();
    let roles: Vec<&'static str> = mapped.iter().map(|r| r.unwrap_or("x")).collect();
    if roles_ok(&roles, class) && mapped.iter().filter(|r| r.is_none()).count() <= 3 {
        Some(roles)
    } else {
        None
    }
}

/// A comment row listing the pins in order, above or right below the `.subckt` line:
/// `*Connections Input Adj. Output` (LM337-1, LM317-MOT2, LM337K), `*Connections: 1=GND 2=IN ...` is left to the
/// designation rules.
fn rows_to_roles(rows: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    for c in rows {
        let t = c.trim_start_matches('*').trim();
        let low = t.to_ascii_lowercase();
        let Some(rest) = low.strip_prefix("connections").or_else(|| low.strip_prefix("connection")) else { continue };
        let skip = t.len() - rest.len();
        let tail = t[skip..].trim_start_matches(|ch: char| ch == ':' || ch == '=' || ch.is_whitespace());
        let toks: Vec<&str> = tail.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';').filter(|x| !x.is_empty()).collect();
        if toks.len() != pins.len() {
            continue;
        }
        let roles: Vec<&'static str> = toks.iter().map(|t| ic::name_role(t.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()), class).unwrap_or("x")).collect();
        if roles_ok(&roles, class) {
            return Some(roles);
        }
    }
    None
}

/// The last non-empty comment line read as pin names in order, without the words "pin order" (the LT108x macro-models'
/// `*                  ADJ OUT IN` row: a blank line before the `.subckt`). Every token must be a pin name and the set
/// must have an input, an output and a ground or adjust pin. None when the row is not one.
fn name_row_roles(comments: &[String], npins: usize, class: Class) -> Option<Vec<&'static str>> {
    let row = comments.iter().rev().find(|c| !c.trim_start_matches('*').trim().is_empty())?;
    let toks: Vec<&str> = row.trim_start_matches('*').split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';').filter(|t| !t.is_empty()).collect();
    if toks.len() != npins {
        return None;
    }
    let roles: Vec<&'static str> = toks.iter().map(|t| ic::name_role(t.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()), class).unwrap_or("x")).collect();
    roles_ok(&roles, class).then_some(roles)
}

/// A pin-order sentence above the subcircuit (`*LM317 TI voltage regulator - pin order: In, Adj, Out`).
fn pin_order_sentence(comments: &[String], pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    for c in comments {
        let low = c.to_ascii_lowercase();
        let Some(i) = low.find("pin order").or_else(|| low.find("pinout")) else { continue };
        let rest = &c[i..];
        let Some((_, tail)) = rest.split_once(':') else { continue };
        let toks: Vec<&str> = tail.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';' || ch == '/').filter(|t| !t.is_empty()).collect();
        if toks.len() != pins.len() {
            continue;
        }
        let roles: Vec<&'static str> = toks.iter().map(|t| ic::name_role(t.trim_matches(|ch: char| !ch.is_ascii_alphanumeric()), class).unwrap_or("x")).collect();
        if roles_ok(&roles, class) {
            return Some(roles);
        }
    }
    None
}

/// Reference roles from a ladder whose labels include multi-word names (`NOISE REDUCTION` in the AD587 table): the
/// last labels are joined until the count is the pin count; the highest-voltage output is the output pin, the others stay
/// taps, and a ground and an input are required. `None` unless the ladder fits.
fn ref_ladder_roles(comments: &[String], npins: usize) -> Option<Vec<&'static str>> {
    let mut labels = ic::ladder_labels(comments);
    while labels.len() > npins && labels.len() > 1 {
        let last = labels.pop()?;
        let prev = labels.pop()?;
        labels.push(format!("{prev} {last}"));
    }
    if labels.len() != npins || npins < 3 {
        return None;
    }
    let mut base = vec!["x"; npins];
    let mut outs: Vec<(usize, f64)> = vec![];
    let (mut gnd, mut input) = (false, false);
    for (i, l) in labels.iter().enumerate() {
        let l = l.trim();
        let volts = l.strip_suffix('v').and_then(|x| x.trim().parse::<f64>().ok());
        if l == "gnd" || l == "ground" || l == "com" {
            base[i] = "gnd";
            gnd = true;
        } else if l == "vin" || l == "vcc" || l == "v+" || l == "in" || l == "vdd" {
            base[i] = "in";
            input = true;
        } else if let Some(v) = volts {
            outs.push((i, v));
        } else if l == "out" || l == "vout" {
            outs.push((i, 1e9));
        }
    }
    if !gnd || !input || outs.is_empty() {
        return None;
    }
    let oi = outs.iter().max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))?.0;
    base[oi] = "out";
    Some(base)
}

/// The comment lines above the `.subckt` line and the first comment lines right below it: the `*Connections  Input
/// Adj. Output` row of the Motorola/KiCad macro-models sits inside the subcircuit (LM317-MOT2, LM337K).
fn comments_at(job: &EquivJob) -> Vec<String> {
    let mut c = header_comments(job);
    if let Ok(raw) = std::fs::read(&job.path) {
        let (text, _) = crate::text::decode(&raw);
        let all: Vec<&str> = text.lines().collect();
        let mut i = job.line;
        let mut n = 0;
        while i < all.len() && n < 4 {
            let t = all[i].trim();
            if t.starts_with('*') {
                c.push(t.to_string());
                n += 1;
                i += 1;
            } else if t.is_empty() {
                i += 1;
            } else {
                break;
            }
        }
    }
    c
}

/// Roles from the header comments (ADI ladder, pin-order row, pin-order sentence, named pin lines). The comment rows
/// right below the `.subckt` line are read by the `Connections` rule only: a description there is not a pin row.
fn roles_from_comments(job: &EquivJob, pins: &[String], class: Class) -> Option<Vec<&'static str>> {
    let above = header_comments(job);
    let c = comments_at(job);
    if let Some(roles) = rows_to_roles(&c, pins, class) {
        return Some(roles);
    }
    if above.is_empty() {
        return None;
    }
    if class == Class::Reference {
        if let Some(l) = ic::reference_ladders(&above, pins.len()).into_iter().next() {
            return Some(l);
        }
        if let Some(l) = ref_ladder_roles(&above, pins.len()) {
            return Some(l);
        }
    }
    if let Some(names) = ic::pinout_order_names(&above, pins.len()) {
        let roles: Vec<&'static str> = names.iter().map(|n| ic::name_role(&n.trim().to_ascii_lowercase(), class).unwrap_or("x")).collect();
        if roles_ok(&roles, class) {
            return Some(roles);
        }
    }
    if class == Class::Regulator {
        if let Some(roles) = ic::regulator_designations(&above, pins) {
            return Some(roles);
        }
        if let Some(names) = ic::regulator_name_row(&above, pins.len()) {
            let roles: Vec<&'static str> = names.iter().map(|n| ic::name_role(&n.trim().to_ascii_lowercase(), class).unwrap_or("x")).collect();
            if roles_ok(&roles, class) {
                return Some(roles);
            }
        }
        if let Some(roles) = name_row_roles(&above, pins.len(), class) {
            return Some(roles);
        }
    } else if let Some(roles) = ic::explicit_roles(&above, pins, class).or_else(|| ic::node_list_roles(&above, pins, class)) {
        if roles_ok(&roles, class) {
            return Some(roles);
        }
    }
    if let Some(roles) = pin_order_sentence(&above, pins, class) {
        return Some(roles);
    }
    // eight-pin package references: 2 = VIN, 4 = GND, 6 = VOUT (REF19x, AD587, REF50xx)
    if class == Class::Reference && pins.len() >= 6 && ["2", "4", "6"].iter().all(|q| pins.iter().any(|p| p == q)) {
        return Some(
            pins.iter()
                .map(|p| match p.as_str() {
                    "2" => "in",
                    "4" => "gnd",
                    "6" => "out",
                    _ => "x",
                })
                .collect(),
        );
    }
    // TO-99 three-pin references (AD581: 1 = VOUT, 4 = GND, 8 = VIN)
    if class == Class::Reference && pins.len() == 3 && ["1", "4", "8"].iter().all(|q| pins.iter().any(|p| p == q)) {
        return Some(pins.iter().map(|p| match p.as_str() { "1" => "out", "4" => "gnd", _ => "in" }).collect());
    }
    None
}

fn roles_of(pins: &[String], job: &EquivJob, class: Class) -> Option<Vec<&'static str>> {
    // numbered pins: the LTspice symbol names them (`LT3015.asy`: `_SHDN IN GND OUT ADJ`, `LT1086.asy`: `ADJ OUT IN`)
    if let Some(names) = ic::effective_pin_names(&job.mpn, pins, class) {
        if let Some(r) = roles_from_names(&names, class) {
            return Some(r);
        }
    }
    roles_from_names(pins, class).or_else(|| roles_from_comments(job, pins, class))
}

// ------------------------------------------------------------------------------------------------------ plan

/// How one subcircuit's pins are wired to the bench and to the engine block.
#[derive(Clone, Debug)]
struct Plan {
    /// bench role per subckt pin: in, out, gnd, adj, en, enl, pg, float, x
    roles: Vec<&'static str>,
    /// engine type ("ldo", "reg", "vref")
    ty: &'static str,
    variant: Option<&'static str>,
    /// subckt pin per engine pin
    map: Vec<usize>,
    neg: bool,
    /// divider on the `adj` pin (vout - top - adj - bottom - gnd); without it an `adj` pin is grounded
    divider: bool,
    /// the EN pin (node "en") is driven by VEN; None when the part has no enable or it is not wired
    en: Option<usize>,
    /// a floating pin that takes the engine's NC pin of en5 (a NR / BYP pin), else the GND pin
    nc: Option<usize>,
}

impl Plan {
    fn has(&self, r: &str) -> bool {
        self.roles.iter().any(|x| *x == r)
    }
    fn pin(&self, r: &str) -> Option<usize> {
        self.roles.iter().position(|x| *x == r)
    }
    /// Bench nodes: every supply pin is wired to `vin`, every ground pin to ground, the output and a `sense` pin to
    /// `vout`; a second output and pins with no role float (1 GOhm).
    fn nodes(&self) -> Vec<String> {
        let mut nodes: Vec<String> = vec![];
        let mut seen_out = false;
        for (k, r) in self.roles.iter().enumerate() {
            let n = match *r {
                "in" => "vin".into(),
                "sense" => "vout".into(),
                "out" => {
                    if !seen_out {
                        seen_out = true;
                        "vout".into()
                    } else {
                        format!("nc{k}")
                    }
                }
                "gnd" => "0".into(),
                "adj" => {
                    if self.divider {
                        "adj".into()
                    } else {
                        "0".into()
                    }
                }
                "en" => "en".into(),
                "enl" => "0".into(),
                "pg" => "pg".into(),
                _ => format!("nc{k}"),
            };
            nodes.push(n);
        }
        nodes
    }
    /// The elements every bench has: divider, EN high, PG pull-up, 1 GOhm on the floating pins.
    fn setup_els(&self, nodes: &[String], en_high: Option<f64>) -> Vec<El> {
        let mut v = vec![];
        if self.divider {
            v.push(El::R { name: "RA1".into(), a: "vout".into(), b: "adj".into(), r: DIV.0 });
            v.push(El::R { name: "RA2".into(), a: "adj".into(), b: "0".into(), r: DIV.1 });
        }
        if let (Some(e), Some(_)) = (en_high, self.en) {
            v.push(El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Dc(e) });
        }
        if self.has("pg") {
            v.push(El::V { name: "VPG".into(), p: "vpg".into(), n: "0".into(), src: Src::Dc(3.3) });
            v.push(El::R { name: "RPG".into(), a: "pg".into(), b: "vpg".into(), r: 100e3 });
        }
        for (k, n) in nodes.iter().enumerate() {
            if n.starts_with("nc") {
                v.push(El::R { name: format!("RNC{k}"), a: n.clone(), b: "0".into(), r: 1e9 });
            }
        }
        v
    }
    fn dut(&self, nodes: &[String]) -> El {
        El::Dut { nodes: nodes.to_vec() }
    }
}

// ------------------------------------------------------------------------------------------------------ bench running

fn spice_src(b: &Bench) -> Vec<String> {
    let all = b.spice_lines('X', "DUT");
    let ana = b.ana.card();
    all.into_iter().filter(|l| !l.starts_with(".options") && !l.starts_with("XDUT ") && *l != ana).collect()
}

fn run_vendor(rig: &mut PinRig, b: &Bench) -> Result<Plot, NgFail> {
    let src = spice_src(b);
    let ana = b.ana.card();
    // `PinRig::run` writes the XDUT card from `rig.nodes`: it must be the bench's own pin nodes
    if let Some(El::Dut { nodes }) = b.els.iter().find(|e| matches!(e, El::Dut { .. })) {
        rig.nodes = nodes.clone();
    }
    rig.run(&b.name, &src, &ana)
}

/// Run one bench on the engine part (the same elements and analysis).
fn engine_plot(b: &Bench, ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>, map: &[usize]) -> Result<Plot, String> {
    let json = b.bsc(ty, variant, params, map);
    let c = bs_engine::load(&json.to_string()).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
    let o = bs_engine::analysis::SimOptions { reltol: b.reltol, ..Default::default() };
    let mut p = Plot::default();
    match &b.ana {
        Ana::Dc { src, start, stop, step } => {
            let w = bs_engine::analysis::dc_sweep_with(&c, src, *start, *stop, *step, &o).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
            p.x = w.t.clone();
            for s in &w.series {
                p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
            }
        }
        Ana::Ac { f1, f2, ppd } => {
            let src = b.els.iter().find_map(|e| match e {
                El::V { name, src: Src::Ac(_), .. } => Some(name.clone()),
                _ => None,
            });
            let Some(src) = src else { return Err(format!("{}: no AC source", b.name)) };
            let w = bs_engine::analysis::ac_with(&c, &src, *f1, *f2, *ppd, &o).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
            p.x = w.f.clone();
            for s in &w.series {
                let v: Vec<(f64, f64)> = s
                    .mag_db
                    .iter()
                    .zip(&s.phase_deg)
                    .map(|(db, ph)| {
                        let mag = 10f64.powf(db / 20.0);
                        (mag * ph.to_radians().cos(), mag * ph.to_radians().sin())
                    })
                    .collect();
                p.c.insert(s.name.to_ascii_lowercase(), v);
            }
        }
        _ => return Err(format!("{}: analysis not run on the engine", b.name)),
    }
    Ok(p)
}

// ------------------------------------------------------------------------------------------------------ measures

/// (sweep magnitude, output magnitude, input current magnitude) points of a DC sweep, sorted by the sweep.
fn dc_points(p: &Plot, sx: f64, sy: f64) -> Vec<(f64, f64, f64)> {
    let vo = p.get("v(vout)").cloned().unwrap_or_default();
    let ii = p.get("i(vin)").cloned().unwrap_or_default();
    if vo.len() != p.x.len() {
        return vec![];
    }
    let mut pts: Vec<(f64, f64, f64)> = p
        .x
        .iter()
        .enumerate()
        .map(|(k, &x)| (sx * x, sy * vo[k], ii.get(k).map_or(0.0, |i| -sy * i)))
        .collect();
    pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    pts
}

/// Output level and the 98 % input of a line sweep: (level, vin at 98 % of the level, upper end of the sweep).
fn line_level(pts: &[(f64, f64, f64)]) -> Option<(f64, f64, f64)> {
    if pts.len() < 10 {
        return None;
    }
    let n = pts.len();
    let mut top: Vec<f64> = pts[(n * 9 / 10)..].iter().map(|q| q.1).collect();
    let v = median(&mut top)?;
    if !(v > 0.2) || !v.is_finite() {
        return None;
    }
    let mut vin98 = None;
    for w in pts.windows(2) {
        let ((x0, y0, _), (x1, y1, _)) = (w[0], w[1]);
        if y0 < 0.98 * v && y1 >= 0.98 * v && x1 > x0 {
            vin98 = Some(x0 + (x1 - x0) * (0.98 * v - y0) / (y1 - y0));
            break;
        }
    }
    let xmax = pts[n - 1].0;
    Some((v, vin98.unwrap_or(xmax), xmax))
}

/// A flat stretch of the line sweep (the regulated plateau): (level, start, end) above `floor` volts.
fn plateau(pts: &[(f64, f64, f64)], floor: f64) -> Option<(f64, f64, f64)> {
    if pts.len() < 10 {
        return None;
    }
    let x0 = pts[0].0;
    let x1 = pts[pts.len() - 1].0;
    let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
    let xs: Vec<f64> = pts.iter().map(|q| q.0).collect();
    let flat_at = |x: f64| -> bool {
        let (a, b) = ((x - 0.25).max(x0), (x + 0.25).min(x1));
        match (at(&xs, &ys, a), at(&xs, &ys, b)) {
            (Some(ya), Some(yb)) if b > a => ya > floor && yb > floor && ((yb - ya) / (b - a)).abs() < 0.04,
            _ => false,
        }
    };
    let (mut best, mut start): (Option<(f64, f64)>, Option<f64>) = (None, None);
    let mut x = x0;
    while x <= x1 + 1e-9 {
        match (flat_at(x), start) {
            (true, None) => start = Some(x),
            (false, Some(st)) => {
                if best.map(|(a, b)| x - 0.05 - st > b - a).unwrap_or(true) {
                    best = Some((st, x - 0.05));
                }
                start = None;
            }
            _ => {}
        }
        x += 0.05;
    }
    if let Some(st) = start {
        if best.map(|(a, b)| x1 - st > b - a).unwrap_or(true) {
            best = Some((st, x1));
        }
    }
    let (a, b) = best?;
    if b - a < 1.0 {
        return None;
    }
    let level = at(&xs, &ys, 0.5 * (a + b))?;
    Some((level, a, b))
}

/// PSRR (dB, positive = rejection) at the three frequencies: -20 log10 |V(out)/V(in)|.
fn psrr_at(p: &Plot) -> [Option<f64>; 3] {
    let mut out = [None; 3];
    let Some(c) = p.cget("v(vout)") else { return out };
    if c.len() != p.x.len() {
        return out;
    }
    for (i, &f) in PSRR_F.iter().enumerate() {
        if let Some(k) = p.x.iter().position(|&x| (x - f).abs() / f < 0.02) {
            // the magnitude of the complex output (a ripple that is in phase gives a purely real vector)
            let m = (c[k].0 * c[k].0 + c[k].1 * c[k].1).sqrt();
            if m > 1e-15 {
                out[i] = Some(-20.0 * m.log10());
            }
        }
    }
    out
}

/// The engine's output ripple feedthrough (dB) at f: the line-regulation term (a flat feedthrough `h_floor` of the
/// *output*, V/V) plus the PSRR term, both scaled by `gain` (the output-to-target ratio: 1 fixed, 4 for an adj3 with
/// the 240/720 divider, 1.333 for an adj5). `psrr_db` is the PSRR *parameter* (target-referred).
fn psrr_model(psrr_db: f64, fc: f64, f: f64, h_floor: f64, gain: f64) -> f64 {
    let p0 = 10f64.powf(-psrr_db / 20.0);
    let r = f / fc.max(1e-9);
    let h = h_floor + gain * p0 * r / (1.0 + r * r).sqrt();
    -20.0 * h.max(1e-15).log10()
}

/// Fit `psrr_db` and `psrr_fc` to the measured output feedthrough, with the line-regulation output feedthrough
/// `h_floor` (V/V) included and the target-to-output gain: (psrr_db, psrr_fc, worst dB error).
fn fit_psrr(v: &[Option<f64>; 3], h_floor: f64, gain: f64) -> Option<(f64, f64, f64)> {
    let pts: Vec<(f64, f64)> = PSRR_F.iter().zip(v).filter_map(|(&f, &d)| d.map(|d| (f, d))).collect();
    if pts.len() < 2 {
        return None;
    }
    let gain = gain.max(1e-6);
    let mut best: Option<(f64, f64, f64)> = None;
    let mut e = -1.5f64;
    while e <= 7.0001 {
        let fc = 10f64.powf(e);
        let (mut num, mut den) = (0.0, 0.0);
        for &(f, db) in &pts {
            let r = f / fc;
            let g = r / (1.0 + r * r).sqrt();
            num += g * (10f64.powf(-db / 20.0) - h_floor);
            den += g * g;
        }
        if den > 0.0 {
            // p0_out is the output-referred feedthrough; the parameter is the target-referred one
            let p0_out = (num / den).max(0.0);
            let p0 = p0_out / gain;
            let db = (-20.0 * p0.max(1e-13).log10()).clamp(0.0, 250.0);
            let err = pts.iter().map(|&(f, d)| (psrr_model(db, fc, f, h_floor, gain) - d).abs()).fold(0.0f64, f64::max);
            if best.as_ref().is_none_or(|b| err < b.2) {
                best = Some((db, fc, err));
            }
        }
        e += 0.05;
    }
    best
}

// ------------------------------------------------------------------------------------------------------ regulator plan

/// Candidate (in, out, reference) orders for an unnamed three-pin regulator, most plausible first.
const TRI_ORDERS: [[usize; 3]; 6] = [[0, 2, 1], [0, 1, 2], [1, 2, 0], [1, 0, 2], [2, 1, 0], [2, 0, 1]];

fn tri_nodes(o: [usize; 3], divider: bool) -> Vec<String> {
    let mut n = vec![String::new(); 3];
    n[o[0]] = "vin".into();
    n[o[1]] = "vout".into();
    n[o[2]] = if divider { "adjs".into() } else { "0".into() };
    n
}

/// Probe one (in, out, reference) order at `vin`: the reference pin grounded, or behind the 240/720 divider (which
/// also carries the quiescent current of an LM317-class part into the output). Returns the output magnitude and the
/// current the reference pin itself carries (through a 10 ohm sense resistor to the divider tap).
fn tri_probe(rig: &mut PinRig, o: [usize; 3], s: f64, vin: f64, divider: bool) -> Result<Option<(f64, f64)>, NgFail> {
    let nodes = tri_nodes(o, divider);
    let mut els = vec![
        El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(s * vin) },
        El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: RL_LINE },
    ];
    if divider {
        els.push(El::R { name: "RA1".into(), a: "vout".into(), b: "adj".into(), r: DIV.0 });
        els.push(El::R { name: "RA2".into(), a: "adj".into(), b: "0".into(), r: DIV.1 });
        els.push(El::R { name: "RADJ".into(), a: "adjs".into(), b: "adj".into(), r: 10.0 });
    }
    els.push(El::Dut { nodes });
    let b = Bench { name: "tri probe".into(), els, ana: Ana::Op, reltol: 1e-4 };
    match run_vendor(rig, &b) {
        Ok(p) => {
            let Some(v) = p.get("v(vout)").and_then(|x| x.first().copied()) else { return Ok(None) };
            let iadj = if divider {
                match (p.get("v(adjs)").and_then(|x| x.first().copied()), p.get("v(adj)").and_then(|x| x.first().copied())) {
                    (Some(a), Some(b)) => (a - b).abs() / 10.0,
                    _ => 0.0,
                }
            } else {
                0.0
            };
            Ok(Some((s * v, iadj)))
        }
        Err(e) if e.fatal || rig.dead => Err(e),
        Err(_) => Ok(None),
    }
}

/// The (in, out, reference) order and polarity of an unnamed three-pin regulator: the first order whose output holds
/// at two supply voltages. A floating reference (the divider carries the part's quiescent current; an LM317-class
/// reference reads Vout / 4 under the 240/720 divider) is tried first: its pin carries only its own bias current
/// (tens of microamps), while a fixed part mapped the wrong way round puts its output or ground pin on the divider tap
/// and that pin carries the whole divider current (milliamps). Then the reference pin grounded finds a fixed part
/// (79xx, 78xx). Low supplies (16 V, 20 V) first; a higher-voltage part (LM7918, LM7924) needs 30 V and 40 V.
fn find_three_pin(rig: &mut PinRig) -> Result<Option<(Vec<&'static str>, bool)>, NgFail> {
    for (v1, v2) in [(16.0f64, 20.0f64), (30.0, 40.0)] {
        // floating reference first (an adjustable part: the reference pin carries only its bias current); then the
        // reference pin grounded, negative polarity first (a negative part's input pin at +16 V holds a false plateau
        // on its ground pin: LM7905 read 2.47 V at 20 V; the true order is the negative one)
        for (divider, s) in [(true, 1.0f64), (true, -1.0), (false, -1.0), (false, 1.0)] {
            for o in TRI_ORDERS {
                // a real regulator holds its output over the whole supply range: a low-voltage tier must also hold at
                // 30 and 40 V (LM7915 read 4.16 V at 16 V and 4.25 V at 20 V on a wrong order and did not hold at 40 V)
                let checks: &[(f64, f64)] = if v1 < 20.0 { &[(v1, v2), (30.0, 40.0)] } else { &[(v1, v2)] };
                let mut hi = None;
                let mut ok = true;
                let mut first = (0.0, 0.0);
                for (k, &(u1, u2)) in checks.iter().enumerate() {
                    let Some((a, ia)) = tri_probe(rig, o, s, u1, divider)? else {
                        ok = false;
                        break;
                    };
                    if !(0.3..=24.5).contains(&a) {
                        ok = false;
                        break;
                    }
                    let Some((b, ib)) = tri_probe(rig, o, s, u2, divider)? else {
                        ok = false;
                        break;
                    };
                    if (b - a).abs() > 0.02 * a.abs() + 0.01 {
                        ok = false;
                        break;
                    }
                    // a floating reference pin: its own current is a small part of the divider current (vout / 960)
                    if divider && ia.max(ib) > 0.1 * a.abs() / 960.0 + 2e-5 {
                        ok = false;
                        break;
                    }
                    if k == 0 {
                        first = (a, ia);
                    } else {
                        hi = Some((a, ia));
                    }
                }
                if !ok {
                    continue;
                }
                dbg(&format!(
                    "find_three_pin divider {divider} s {s} order {o:?} low {:.3} iadj {:.2e} hi {:?}",
                    first.0,
                    first.1,
                    hi.map(|q| (q.0, q.1))
                ));
                let mut roles = vec!["x"; 3];
                roles[o[0]] = "in";
                roles[o[1]] = "out";
                roles[o[2]] = if divider { "adj" } else { "gnd" };
                return Ok(Some((roles, s < 0.0)));
            }
        }
    }
    Ok(None)
}

/// The bench nodes of a probe Plan (after names/comments, before the topology is known): same wiring as `Plan::nodes`.
fn probe_nodes(roles: &[&'static str]) -> (Vec<String>, bool) {
    let divider = roles.contains(&"adj");
    let mut nodes = vec![];
    let mut so = false;
    for (k, r) in roles.iter().enumerate() {
        let n = match *r {
            "in" => "vin".into(),
            "sense" => "vout".into(),
            "out" if !so => {
                so = true;
                "vout".into()
            }
            "gnd" => "0".into(),
            "adj" => {
                if divider {
                    "adj".into()
                } else {
                    "0".into()
                }
            }
            "en" => "en".into(),
            "enl" => "0".into(),
            "pg" => "pg".into(),
            _ => format!("nc{k}"),
        };
        nodes.push(n);
    }
    (nodes, divider)
}

/// Step of a supply sweep: 0.05 V up to 16 V, wider on a 40 V sweep (0.133 V: 301 points) so a slow transistor-level
/// model stays inside one bench timeout; the plateau, dropout band and line chords are read on that grid.
fn sweep_step(vmax: f64) -> f64 {
    (vmax / 300.0).max(0.05)
}

/// A quick line sweep of a pin-role list at `vmax` (positive or negative): the plateau, if any.
fn quick_plateau(rig: &mut PinRig, roles: &[&'static str], neg: bool, vmax: f64) -> Result<Option<Vec<(f64, f64, f64)>>, NgFail> {
    let s = if neg { -1.0 } else { 1.0 };
    let (nodes, divider) = probe_nodes(roles);
    let mut els = vec![
        El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(0.0) },
        El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: RL_LINE },
    ];
    if divider {
        els.push(El::R { name: "RA1".into(), a: "vout".into(), b: "adj".into(), r: DIV.0 });
        els.push(El::R { name: "RA2".into(), a: "adj".into(), b: "0".into(), r: DIV.1 });
    }
    if roles.contains(&"en") {
        els.push(El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Dc(3.3) });
    }
    if roles.contains(&"pg") {
        els.push(El::V { name: "VPG".into(), p: "vpg".into(), n: "0".into(), src: Src::Dc(3.3) });
        els.push(El::R { name: "RPG".into(), a: "pg".into(), b: "vpg".into(), r: 100e3 });
    }
    for (k, n) in nodes.iter().enumerate() {
        if n.starts_with("nc") {
            els.push(El::R { name: format!("RNC{k}"), a: n.clone(), b: "0".into(), r: 1e9 });
        }
    }
    els.push(El::Dut { nodes });
    let b = Bench { name: "line".into(), els, ana: Ana::Dc { src: "VIN".into(), start: 0.0, stop: s * vmax, step: sweep_step(vmax) * s }, reltol: 1e-4 };
    match run_vendor(rig, &b) {
        Ok(p) => {
            let pts = dc_points(&p, s, s);
            let pl = plateau(&pts, 0.4);
            Ok(if pl.is_some() { Some(pts) } else { None })
        }
        Err(e) if e.fatal || rig.dead => Err(e),
        Err(e) => {
            dbg(&format!("quick_plateau s {s} vmax {vmax} failed: {:?} {}", e.kind, e.message));
            Ok(None)
        }
    }
}

/// Find the roles and polarity of a regulator: names, comments, then (three pins) measurement.
fn regulator_roles(rig: &mut PinRig, job: &EquivJob, pins: &[String], why: &mut Option<String>) -> Result<Option<(Vec<&'static str>, bool)>, NgFail> {
    // named or commented roles first: 18 V, then 40 V for a higher-voltage part (LM7918, LM7924)
    if let Some(roles) = roles_of(pins, job, Class::Regulator) {
        dbg(&format!("roles_of -> {roles:?}"));
        for neg in [false, true] {
            for vmax in [18.0, 40.0] {
                let pl = quick_plateau(rig, &roles, neg, vmax)?;
                dbg(&format!("quick_plateau neg {neg} vmax {vmax}: {}", pl.is_some()));
                if pl.is_some() {
                    return Ok(Some((roles, neg)));
                }
            }
        }
    }
    if pins.len() == 3 {
        if let Some((roles, neg)) = find_three_pin(rig)? {
            return Ok(Some((roles, neg)));
        }
    }
    *why = Some(if roles_of(pins, job, Class::Regulator).is_some() {
        "regulator-vout: the vendor model does not hold a regulated output at 500 ohm (no flat stretch on a supply sweep of +-18 V)".into()
    } else if pins.len() == 3 {
        "regulator-pins: no pin names or header roles, and no order of the three pins regulates at 500 ohm".into()
    } else {
        "regulator-pins: no pin names or header roles for a multi-pin part, and no measured order search for more than three pins".into()
    });
    Ok(None)
}

/// A line sweep's output at `xq` and the current drawn from the input there.
fn pt_at(pts: &[(f64, f64, f64)], xq: f64) -> Option<(f64, f64)> {
    let xs: Vec<f64> = pts.iter().map(|q| q.0).collect();
    let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
    let is: Vec<f64> = pts.iter().map(|q| q.2).collect();
    Some((at(&xs, &ys, xq)?, at(&xs, &is, xq)?))
}

/// Build a regulator bench: `load` is a resistor to ground or a sink current; `vin` is the sweep or a fixed level.
fn reg_bench(plan: &Plan, name: &str, vin: Src, load: BenchLoad, ana: Ana, en_high: Option<f64>) -> Bench {
    let nodes = plan.nodes();
    let mut els: Vec<El> = vec![El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: vin }];
    match load {
        BenchLoad::R(r) => els.push(El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r }),
        BenchLoad::I(i) => {
            let s = if plan.neg { -1.0 } else { 1.0 };
            els.push(El::I { name: "ILOAD".into(), p: "vout".into(), n: "0".into(), dc: s * i, ac: false });
        }
        BenchLoad::ISweep(i0, i1) => {
            let s = if plan.neg { -1.0 } else { 1.0 };
            els.push(El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: 1e12 });
            els.push(El::I { name: "ILOAD".into(), p: "vout".into(), n: "0".into(), dc: s * i0, ac: false });
            let _ = i1;
        }
    }
    els.extend(plan.setup_els(&nodes, en_high));
    els.push(plan.dut(&nodes));
    Bench { name: name.into(), els, ana, reltol: 1e-4 }
}

#[derive(Clone, Copy)]
enum BenchLoad {
    R(f64),
    I(f64),
    ISweep(f64, f64),
}

/// The regulator's measurements from the vendor model on its bench set.
#[derive(Clone, Debug, Default)]
struct RegMeas {
    vnom: f64,
    vin_nom: f64,
    /// output at vin_nom (line bench) and the input current there
    v_nom: f64,
    iin_nom: f64,
    iout_nom: f64,
    /// dropout (the input-output offset in the follower) at 500 ohm, 10 mA and half the current limit
    vdo_b: f64,
    vdo_lo: f64,
    vdo_hi: f64,
    i_hi: f64,
    /// current limit (None: the sweep to 15 A never dropped the output below 90 %)
    ilim: Option<f64>,
    /// PSRR at 100 Hz, 1 kHz, 10 kHz
    psrr: [Option<f64>; 3],
    /// enable: output off (EN = 0) and on (EN = 3.3 V), and the half-output threshold
    en_off: bool,
    en_on: bool,
    ven_on: Option<f64>,
    line: Vec<(f64, f64, f64)>,
    load: Vec<(f64, f64, f64)>,
    drop_lo: Vec<(f64, f64, f64)>,
    drop_hi: Vec<(f64, f64, f64)>,
}

impl RegMeas {
    /// The input points where line regulation is compared: just above dropout, +2 V, nominal, mid, the top.
    fn line_compare(&self, vmax: f64) -> Vec<f64> {
        let hi = vmax.max(self.vin_nom + 0.5);
        let lo = (self.vnom + self.vdo_b + 1.0).min(self.vin_nom.max(self.vnom + 0.5));
        let a = (self.vnom + 2.0).clamp(lo, hi - 0.2);
        let b = (0.5 * (a + hi)).max(a);
        let mut v = vec![lo, a, self.vin_nom, b, hi];
        v.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        v.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
        v
    }
    /// The load currents where load regulation is compared (inside the current limit).
    fn load_compare(&self) -> Vec<f64> {
        let top = match self.ilim {
            Some(l) => (0.6 * l).max(0.01),
            None => self.load.last().map_or(0.5, |q| q.0 * 0.9).max(0.01),
        };
        let mut v = vec![0.001f64, 0.005, 0.02f64.min(top), 0.1f64.min(top), top];
        v.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        v.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
        v
    }
    fn vdo_points(&self) -> Vec<(f64, f64)> {
        vec![(self.vnom / RL_LINE, self.vdo_b), (0.01, self.vdo_lo), (self.i_hi, self.vdo_hi)]
    }
}

/// The top level of a line sweep: median of the last tenth.
fn top_level(pts: &[(f64, f64, f64)]) -> Option<f64> {
    if pts.len() < 10 {
        return None;
    }
    let n = pts.len();
    let mut top: Vec<f64> = pts[(n * 9 / 10)..].iter().map(|q| q.1).collect();
    let v = median(&mut top)?;
    (v > 0.2 && v.is_finite()).then_some(v)
}

/// The dropout of a line sweep: the input-output offset in the follower region (35 % to 85 % of the level), where
/// the pass element is fully on: the median of x - |Vout|. It does not depend on any line-regulation slope, so it is
/// the same figure a datasheet calls the dropout at the bench's load current.
fn vdo_follower(pts: &[(f64, f64, f64)], vnom: f64) -> Option<f64> {
    // the band is taken from the sweep's own top level (it can differ from the nominal output: a loaded sweep or a
    // model with a large output resistance)
    let lvl = top_level(pts).unwrap_or(vnom).max(0.2);
    let mut d: Vec<f64> = pts.iter().filter(|q| q.1 > 0.35 * lvl && q.1 < 0.85 * lvl).map(|q| q.0 - q.1).collect();
    if d.len() < 2 {
        return None;
    }
    median(&mut d).map(|x| x.max(0.0))
}

/// Least squares line y = a + b x through points (x, y); constant (b = 0) when there is no spread.
fn fit_ab(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    if points.len() < 2 {
        return (points.first().map_or(0.0, |q| q.1), 0.0);
    }
    let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
    for &(x, y) in points {
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    let den = n * sxx - sx * sx;
    if den.abs() < 1e-12 {
        return (sy / n, 0.0);
    }
    let b = (n * sxy - sx * sy) / den;
    let a = (sy - b * sx) / n;
    (a, b)
}

/// Dropout line Vdo(I) = a + b I through the measured points: a least-squares slope only when a point at a real current
/// exists (well above the two ~10 mA points of the 500 ohm and 10 mA benches). Without that point the two low-current
/// points are nearly the same current and the fit is ill-conditioned: a 1 mV difference became hundreds of ohms of
/// slope and `vdo` ran to tens of volts.
fn vdo_ab(points: &[(f64, f64)], _ilim: f64) -> (f64, f64) {
    let pts: Vec<(f64, f64)> = points.iter().copied().filter(|q| q.1 > 0.02 && q.1.is_finite() && q.0.is_finite()).collect();
    if pts.is_empty() {
        return (0.0, 0.0);
    }
    let low_max = pts.iter().filter(|q| q.0 <= 0.05).map(|q| q.0).fold(0.0, f64::max);
    let high = pts.iter().any(|q| q.0 > 3.0 * low_max + 0.02);
    if high && pts.len() >= 2 {
        let (a, b) = fit_ab(&pts);
        if a.is_finite() && b.is_finite() {
            return (a.max(0.0), b.max(0.0));
        }
    }
    let mean = pts.iter().map(|q| q.1).sum::<f64>() / pts.len() as f64;
    (mean.max(0.02), 0.0)
}

/// The correction of the dropout line from the engine-vendor differences `dv` (current, vendor - engine): the same
/// rule as `vdo_ab`; with only the low-current points the offset moves and the slope stays.
fn vdo_fix(dv: &[(f64, f64)], cur_a: f64, cur_b: f64) -> (f64, f64) {
    if dv.is_empty() {
        return (cur_a, cur_b);
    }
    let low_max = dv.iter().filter(|q| q.0 <= 0.05).map(|q| q.0).fold(0.0, f64::max);
    let high = dv.iter().any(|q| q.0 > 3.0 * low_max + 0.02);
    if high && dv.len() >= 2 {
        let (da, db) = fit_ab(dv);
        if da.is_finite() && db.is_finite() {
            return ((cur_a + da).max(0.0), (cur_b + db).max(0.0));
        }
    }
    let mean = dv.iter().map(|q| q.1).sum::<f64>() / dv.len() as f64;
    ((cur_a + mean).max(0.0), cur_b)
}

/// The current where a load sweep's output falls below 90 % of its level.
fn limit_on(pts: &[(f64, f64, f64)], vnom: f64) -> Option<f64> {
    for w in pts.windows(2) {
        let ((i0, y0, _), (i1, y1, _)) = (w[0], w[1]);
        if y0 >= 0.9 * vnom && y1 < 0.9 * vnom && i1 > i0 {
            return Some(i0 + (i1 - i0) * (y0 - 0.9 * vnom) / (y0 - y1));
        }
    }
    None
}

/// Measure the vendor model on the regulator bench set: line sweep (500 ohm), load sweep, the two loaded dropout
/// sweeps, PSRR and (where the part has an enable) the enable sweep.
/// The supply sweep of a negative regulator. A current-source bench (the dropout benches) starts at the top of the
/// sweep and comes down: started at 0 V, the injected current has nowhere to go and the vendor model runs away to
/// kilovolts at the first point, staying on that branch for the whole sweep (LM7905C: -3943 V at every input).
fn v_sweep(neg: bool, s: f64, vmax: f64) -> Ana {
    let st = sweep_step(vmax);
    if neg {
        Ana::Dc { src: "VIN".into(), start: s * vmax, stop: 0.0, step: st }
    } else {
        Ana::Dc { src: "VIN".into(), start: 0.0, stop: s * vmax, step: s * st }
    }
}

/// Supply of the load (current-limit) bench: enough headroom that the pass element is not in dropout at the current
/// limit. At only 3 V above the output a part with a 2-3 V dropout and a high current limit (LM338: 9.6 A) reaches its
/// dropout before its current limit, and the limit read is the dropout corner instead.
fn load_vin(vnom: f64, vin_nom: f64, vmax: f64) -> f64 {
    (vnom + 5.0).min(vmax - 0.2).max(vin_nom)
}

/// Top of a dropout sweep: `vin_nom` plus a few volts is enough to see the follower band and the regulated plateau.
/// A full 40 V sweep with a current-source load burns tens of watts and a negative model runs away from the branch
/// (LM7912C read 33 V of "dropout" at 40 V and half its current limit).
fn drop_vmax(vin_nom: f64, vmax: f64) -> f64 {
    (vin_nom + 4.0).min(vmax)
}

fn measure_reg(rig: &mut PinRig, plan: &Plan, quick_vnom: f64, vmax: f64, why: &mut Option<String>) -> Result<Option<RegMeas>, NgFail> {
    let s = if plan.neg { -1.0 } else { 1.0 };
    let prov = (quick_vnom + 3.0).min(vmax - 0.2).max(quick_vnom + 0.5);
    let mut m = RegMeas { vnom: quick_vnom, vin_nom: prov, ..Default::default() };
    // 1. the line sweep: the output at the nominal input, the follower dropout, the regulated level
    let line = reg_bench(plan, "line", Src::Dc(0.0), BenchLoad::R(RL_LINE), v_sweep(plan.neg, s, vmax), Some(3.3));
    match run_vendor(rig, &line) {
        Ok(p) => {
            let pts = dc_points(&p, s, s);
            let Some(top) = top_level(&pts) else {
                *why = Some("regulator-vout: the line sweep shows no output".into());
                return Ok(None);
            };
            let xmax = pts.last().map_or(vmax, |q| q.0);
            let vin_nom = (top + 3.0).min(xmax - 0.2).max(top + 0.5);
            let xs: Vec<f64> = pts.iter().map(|q| q.0).collect();
            let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
            let Some(vnom) = at(&xs, &ys, vin_nom) else {
                *why = Some("regulator-vout: the line sweep has no value at the nominal input".into());
                return Ok(None);
            };
            m.vnom = vnom;
            m.vin_nom = vin_nom;
            m.vdo_b = vdo_follower(&pts, vnom).unwrap_or(0.0);
            if let Some((v_n, iin_n)) = pt_at(&pts, vin_nom) {
                m.v_nom = v_n;
                m.iin_nom = iin_n;
                m.iout_nom = v_n / RL_LINE;
            }
            m.line = pts;
        }
        Err(e) if e.fatal || rig.dead => return Err(e),
        Err(e) => {
            *why = Some(format!("regulator-run: the line bench did not run in ngspice: {}", e.message.chars().take(80).collect::<String>()));
            return Ok(None);
        }
    }
    // 2. the load sweep: current limit and load regulation. A negative part's output node has no sink path above its
    // current limit (the vendor model runs away to megavolts too), so the engine's sweep stays below the limit; a model
    // that cannot sweep a high current keeps the smallest current it managed.
    let t_save = rig.timeout;
    let load_in = load_vin(m.vnom, m.vin_nom, vmax);
    let mut load_pts: Vec<(f64, f64, f64)> = vec![];
    let mut ilim: Option<f64> = None;
    let mut sweeps: Vec<f64> = vec![2.5, 15.0];
    let mut k = 0;
    while k < sweeps.len() {
        let sweep = sweeps[k];
        // the load sweep of a slow transistor-level model (LM338: 51 points from 0 to 2.5 A) needs 30-40 s on a loaded
        // machine; the 45 s cap still bounds a negative part's runaway sweep
        rig.timeout = t_save.min(Duration::from_secs(45));
        let b = reg_bench(plan, "load", Src::Dc(s * load_in), BenchLoad::ISweep(0.0, sweep), Ana::Dc { src: "ILOAD".into(), start: 0.0, stop: s * sweep, step: s * sweep / 50.0 }, Some(3.3));
        let r = run_vendor(rig, &b);
        rig.timeout = t_save;
        match r {
            Ok(p) => {
                let pts = dc_points(&p, s, s);
                let lim = limit_on(&pts, m.vnom);
                load_pts = pts;
                ilim = lim;
                if ilim.is_some() || sweep >= 15.0 {
                    break;
                }
                k += 1;
            }
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => {
                if sweep < 15.0 && !sweeps.contains(&0.5) {
                    sweeps = vec![0.5];
                    k = 0;
                } else {
                    break;
                }
            }
        }
    }
    m.load = load_pts;
    m.ilim = ilim;
    let ilim_eff = ilim.unwrap_or(20.0);
    m.i_hi = (0.5 * ilim_eff).clamp(0.05, 1.5);
    // 3. the two loaded dropout sweeps
    let drop_to = drop_vmax(m.vin_nom, vmax);
    for (name, i) in [("drop_lo", 0.01f64), ("drop_hi", m.i_hi)] {
        let b = reg_bench(plan, name, Src::Dc(0.0), BenchLoad::I(i), v_sweep(plan.neg, s, drop_to), Some(3.3));
        match run_vendor(rig, &b) {
            Ok(p) => {
                let pts = dc_points(&p, s, s);
                let d = vdo_follower(&pts, m.vnom).unwrap_or(0.0);
                if name == "drop_lo" {
                    m.drop_lo = pts;
                    m.vdo_lo = d;
                } else {
                    m.drop_hi = pts;
                    m.vdo_hi = d;
                }
            }
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(e) => {
            }
        }
    }
    // 4. PSRR: AC on the input, 100 ohm and 1 uF on the output
    let ps = reg_bench(plan, "psrr", Src::Ac(s * m.vin_nom), BenchLoad::R(RL_PSRR), Ana::Ac { f1: 100.0, f2: 100000.0, ppd: 10 }, Some(3.3));
    match run_vendor(rig, &ps) {
        Ok(p) => {
            m.psrr = psrr_at(&p);
        }
        Err(e) if e.fatal || rig.dead => return Err(e),
        Err(_) => {}
    }
    // 5. enable: the threshold where the output is at half its level (and whether EN = 0 switches it off)
    if plan.en.is_some() {
        let nodes = plan.nodes();
        let mut els: Vec<El> = vec![
            El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(s * m.vin_nom) },
            El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Dc(0.0) },
            El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: RL_LINE },
        ];
        if plan.divider {
            els.push(El::R { name: "RA1".into(), a: "vout".into(), b: "adj".into(), r: DIV.0 });
            els.push(El::R { name: "RA2".into(), a: "adj".into(), b: "0".into(), r: DIV.1 });
        }
        for (k, n) in nodes.iter().enumerate() {
            if n.starts_with("nc") {
                els.push(El::R { name: format!("RNC{k}"), a: n.clone(), b: "0".into(), r: 1e9 });
            }
        }
        els.push(El::Dut { nodes });
        let b = Bench { name: "en".into(), els, ana: Ana::Dc { src: "VEN".into(), start: 0.0, stop: 3.3, step: 0.02 }, reltol: 1e-4 };
        if let Ok(p) = run_vendor(rig, &b) {
            let pts = dc_points(&p, 1.0, s);
            let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
            if let Some(&y0) = ys.first() {
                m.en_off = y0 < 0.2 * m.vnom;
            }
            if let Some(&yl) = ys.last() {
                m.en_on = yl > 0.97 * m.vnom;
            }
            for w in pts.windows(2) {
                let ((e0, y0, _), (e1, y1, _)) = (w[0], w[1]);
                if y0 < 0.5 * m.vnom && y1 >= 0.5 * m.vnom && e1 > e0 {
                    m.ven_on = Some(e0 + (e1 - e0) * (0.5 * m.vnom - y0) / (y1 - y0));
                    break;
                }
            }
        } else if rig.dead {
            return Err(fail("enable sweep failed"));
        }
    }
    if m.v_nom <= 0.0 {
        return Ok(None);
    }
    Ok(Some(m))
}

// ------------------------------------------------------------------------------------------------------ regulator fit

/// The output-to-target ratio of the fitted block: 1 for a fixed part, 4 for an adj3 with the 240/720 divider
/// (Vout = vref (1 + 720/240)), 1.333 for an adj5 (Vout = vref (1 + 240/720)). The engine's line regulation and PSRR
/// act on the target (the reference voltage for an adjustable part), so their parameters are divided by this gain.
fn reg_gain(plan: &Plan) -> f64 {
    match plan.variant {
        Some("adj3") if plan.divider => 1.0 + DIV.1 / DIV.0,
        Some("adj5") => 1.0 + DIV.0 / DIV.1,
        _ => 1.0,
    }
}

/// The engine parameters of a regulator from the vendor measurements (first estimate, corrected below).
fn reg_params(plan: &Plan, m: &RegMeas, vref_nom: f64) -> BTreeMap<String, f64> {
    let mut p: BTreeMap<String, f64> = BTreeMap::new();
    let ilim = m.ilim.unwrap_or(20.0);
    let gain = reg_gain(plan);
    match plan.variant {
        Some("adj3") | Some("adj5") => {
            p.insert("vref".into(), vref_nom);
        }
        _ => {
            p.insert("vset".into(), m.vnom);
        }
    }
    if plan.variant == Some("adj5") {
        p.insert("gm".into(), 1e4);
    }
    // dropout: Vdo(I) = a + b I through the 500 ohm, 10 mA and half-limit points (a = vdo0, a + b ilim = vdo); a
    // missing point is left out and a slope needs a point at a real current (see `vdo_ab`)
    let (a, b) = vdo_ab(&m.vdo_points(), ilim);
    p.insert("vdo0".into(), sig3(a));
    p.insert("vdo".into(), sig3((a + b * ilim).max(a + 0.005)));
    p.insert("ilim".into(), sig3(ilim));
    // output resistance: the load chord over the compared currents (the datasheet's load regulation slope); the
    // target-to-output gain divides it
    let rout = {
        let ilim = m.ilim.unwrap_or(20.0);
        let (i_lo, i_hi) = (0.001, (0.6 * ilim).max(0.01));
        match (pt_at(&m.load, i_lo).map(|q| q.0), pt_at(&m.load, i_hi).map(|q| q.0)) {
            (Some(a), Some(b)) if i_hi > i_lo + 1e-6 => (((a - b) / (i_hi - i_lo)) / gain).clamp(1e-4, 1e4),
            _ => 0.05,
        }
    };
    p.insert("rout".into(), sig3(rout));
    // line regulation: the output slope of the line sweep from vin_nom to its top end (mV/V of the output); the engine's
    // parameter is the slope of the target
    let lnr_out = {
        let xs: Vec<f64> = m.line.iter().map(|q| q.0).collect();
        let ys: Vec<f64> = m.line.iter().map(|q| q.1).collect();
        let hi = xs.last().copied().unwrap_or(m.vin_nom + 1.0);
        match (at(&xs, &ys, m.vin_nom), at(&xs, &ys, hi)) {
            (Some(a), Some(b)) if hi > m.vin_nom + 0.2 => ((b - a) / (hi - m.vin_nom) * 1e3).clamp(-1e3, 1e3),
            _ => 0.0,
        }
    };
    let lnr = (lnr_out / gain).clamp(-1e3, 1e3);
    p.insert("lnr".into(), sig3(lnr));
    p.insert("vin_nom".into(), sig3(m.vin_nom));
    // ground current: the input current minus the load current at the nominal point. The engine's adjustable block
    // runs the quiescent current out of its output pin, so it appears twice in Iin - Iload.
    let ignd = (m.iin_nom - m.iout_nom).max(0.0);
    let iq = match plan.variant {
        Some("adj3") => (ignd * 0.5).max(1e-7),
        _ => ignd.max(1e-7),
    };
    p.insert("iq".into(), sig3(iq));
    // PSRR: the output's total ripple feedthrough is the line-regulation slope (flat) plus the PSRR term
    let h_floor = lnr_out * 1e-3;
    if let Some((db, fc, _)) = fit_psrr(&m.psrr, h_floor, gain) {
        p.insert("psrr_db".into(), sig3(db));
        p.insert("psrr_fc".into(), sig3(fc));
    }
    if plan.en.is_some() {
        p.insert("ven_on".into(), sig3(m.ven_on.unwrap_or(1.0)));
    }
    if plan.neg {
        p.insert("neg".into(), 1.0);
    }
    p
}

/// Run a regulator bench set on the engine; Err (a String) is a convergence or build failure.
fn run_engine(plan: &Plan, params: &BTreeMap<String, f64>, benches: &[Bench]) -> Result<BTreeMap<String, Plot>, String> {
    let mut out = BTreeMap::new();
    for b in benches {
        out.insert(b.name.clone(), engine_plot(b, plan.ty, plan.variant, params, &plan.map)?);
    }
    Ok(out)
}

fn reg_benches(plan: &Plan, m: &RegMeas, vmax: f64) -> Vec<Bench> {
    let s = if plan.neg { -1.0 } else { 1.0 };
    let ilim = m.ilim.unwrap_or(20.0);
    let i_hi = m.i_hi;
    // load sweep of the engine: stop at 98 % of the measured limit. Past its current limit the engine's output node
    // has nowhere to put the forced current (a negative part's output has no sink path; a positive part's 1 MOhm
    // discharge pulls it to -100 kV until Newton gives up: LM7805 failed at 2.55 A against a 2.4 A limit), and the
    // crossing at 90 % that the check needs is below the limit. A limit the pass element's dropout cuts short still
    // shows as a crossing below 98 %.
    let sweep_v = m.load.last().map_or(2.5, |q| q.0);
    let sweep_e = (ilim * 0.98).min(sweep_v.max(0.05)).max(0.05);
    let drop_to = drop_vmax(m.vin_nom, vmax);
    let mut v = vec![];
    v.push(reg_bench(plan, "line", Src::Dc(0.0), BenchLoad::R(RL_LINE), v_sweep(plan.neg, s, vmax), Some(3.3)));
    v.push(reg_bench(
        plan,
        "load",
        Src::Dc(s * load_vin(m.vnom, m.vin_nom, vmax)),
        BenchLoad::ISweep(0.0, sweep_e),
        Ana::Dc { src: "ILOAD".into(), start: 0.0, stop: s * sweep_e, step: s * sweep_e / 100.0 },
        Some(3.3),
    ));
    v.push(reg_bench(plan, "drop_lo", Src::Dc(0.0), BenchLoad::I(0.01), v_sweep(plan.neg, s, drop_to), Some(3.3)));
    v.push(reg_bench(plan, "drop_hi", Src::Dc(0.0), BenchLoad::I(i_hi), v_sweep(plan.neg, s, drop_to), Some(3.3)));
    v.push(reg_bench(
        plan,
        "psrr",
        Src::Ac(s * m.vin_nom),
        BenchLoad::R(RL_PSRR),
        Ana::Ac { f1: 100.0, f2: 100000.0, ppd: 10 },
        Some(3.3),
    ));
    if plan.en.is_some() {
        let nodes = plan.nodes();
        let mut els: Vec<El> = vec![
            El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(s * m.vin_nom) },
            El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Dc(0.0) },
            El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: RL_LINE },
        ];
        if plan.divider {
            els.push(El::R { name: "RA1".into(), a: "vout".into(), b: "adj".into(), r: DIV.0 });
            els.push(El::R { name: "RA2".into(), a: "adj".into(), b: "0".into(), r: DIV.1 });
        }
        for (k, n) in nodes.iter().enumerate() {
            if n.starts_with("nc") {
                els.push(El::R { name: format!("RNC{k}"), a: n.clone(), b: "0".into(), r: 1e9 });
            }
        }
        els.push(El::Dut { nodes });
        v.push(Bench { name: "en".into(), els, ana: Ana::Dc { src: "VEN".into(), start: 0.0, stop: 3.3, step: 0.02 }, reltol: 1e-4 });
    }
    v
}

/// The regulator's fit against its vendor measurements: (worst ratio, summary of the per-figure errors).
fn fit_against(m: &RegMeas, plan: &Plan, params: &BTreeMap<String, f64>, plots: &BTreeMap<String, Plot>) -> (f64, String) {
    let s = if plan.neg { -1.0 } else { 1.0 };
    let vmax = m.line.last().map_or(m.vin_nom + 1.0, |q| q.0);
    let mut worst = 0.0f64;
    let mut parts: Vec<String> = vec![];
    let mut bump = |name: &str, err: f64, lim: f64, text: String| {
        let r = err / lim;
        if r > worst {
            worst = r;
        }
        parts.push(format!("{name} {text} ({:.1} % of limit)", r * 100.0));
    };
    // regulation is the change of the output over the compared ranges (the datasheet quantity): the line regulation
    // from vin_nom to the top of the supply sweep, the load regulation from 1 mA to 0.6 x the current limit. The engine's
    // change must match the vendor's within 0.2 % of the output; the output level itself is the "output" check (1 %).
    let line = plots.get("line").map(|p| dc_points(p, s, s)).unwrap_or_default();
    let lxs: Vec<f64> = line.iter().map(|q| q.0).collect();
    let lys: Vec<f64> = line.iter().map(|q| q.1).collect();
    let vxs: Vec<f64> = m.line.iter().map(|q| q.0).collect();
    let vys: Vec<f64> = m.line.iter().map(|q| q.1).collect();
    let mut v_e_nom = 0.0;
    if let Some(b) = at(&lxs, &lys, m.vin_nom) {
        v_e_nom = b;
        let vout_e = (b - m.v_nom).abs() / m.v_nom;
        bump("output", vout_e, LIM_VOUT, format!("{b:.4} V vs {:.4} V", m.v_nom));
    }
    let mut reg_e = 0.0f64;
    let mut reg_ms = String::new();
    let hi = vmax;
    if let (Some(ve0), Some(ve1), Some(vv0), Some(vv1)) = (at(&lxs, &lys, m.vin_nom), at(&lxs, &lys, hi), at(&vxs, &vys, m.vin_nom), at(&vxs, &vys, hi)) {
        let de = (ve1 - ve0).abs();
        let dv = (vv1 - vv0).abs();
        reg_e = reg_e.max((de - dv).abs() / m.vnom);
        reg_ms.push_str(&format!("line {:.1} mV vs {:.1} mV", de * 1e3, dv * 1e3));
    }
    let load = plots.get("load").map(|p| dc_points(p, s, s)).unwrap_or_default();
    let ixs: Vec<f64> = load.iter().map(|q| q.0).collect();
    let iys: Vec<f64> = load.iter().map(|q| q.1).collect();
    let ilim = m.ilim.unwrap_or(20.0);
    let (i_lo, i_hi) = (0.001, (0.6 * ilim).max(0.01));
    if let (Some(ve0), Some(ve1), Some(vv0), Some(vv1)) = (at(&ixs, &iys, i_lo), at(&ixs, &iys, i_hi), pt_at(&m.load, i_lo).map(|q| q.0), pt_at(&m.load, i_hi).map(|q| q.0)) {
        let de = (ve1 - ve0).abs();
        let dv = (vv1 - vv0).abs();
        reg_e = reg_e.max((de - dv).abs() / m.vnom);
        if !reg_ms.is_empty() {
            reg_ms.push_str(", ");
        }
        reg_ms.push_str(&format!("load {:.1} mV vs {:.1} mV", de * 1e3, dv * 1e3));
    }
    bump("regulation", reg_e, LIM_REG, reg_ms);
    // dropout: the follower offset at the three loads
    let edrop = |name: &str| -> Option<f64> { vdo_follower(&dc_points(plots.get(name)?, s, s), m.vnom) };
    let mut vdo_e = 0.0f64;
    let mut vdo_ms = String::new();
    for (name, vendor, engine) in [
        ("500 ohm", m.vdo_b, edrop("line")),
        ("10 mA", m.vdo_lo, edrop("drop_lo")),
        ("high", m.vdo_hi, edrop("drop_hi")),
    ] {
        if let (true, Some(ev)) = (vendor > 0.02, engine) {
            let e = (ev - vendor).abs() / vendor;
            vdo_e = vdo_e.max(e);
            vdo_ms = format!("{:.3} V vs {:.3} V", ev, vendor);
        }
    }
    bump("dropout", vdo_e, LIM_VDO, vdo_ms);
    // current limit
    if let Some(il) = m.ilim {
        // the engine's own limit: where its load sweep crosses 90 %; a negative part's sweep stops below the limit (its
        // output node has no sink path beyond it), so its fitted limit parameter is the check
        let ie = limit_on(&load, m.vnom).or_else(|| params.get("ilim").copied());
        if let Some(ie) = ie {
            bump("current limit", (ie - il).abs() / il, LIM_ILIM, format!("{:.3} A vs {:.3} A", ie, il));
        }
    }
    // ground current: input current minus load current at the nominal point
    let ignd_v = (m.iin_nom - m.iout_nom).max(0.0);
    let ignd_e = {
        let xs: Vec<f64> = line.iter().map(|q| q.0).collect();
        let is: Vec<f64> = line.iter().map(|q| q.2).collect();
        let ys: Vec<f64> = line.iter().map(|q| q.1).collect();
        match (at(&xs, &is, m.vin_nom), at(&xs, &ys, m.vin_nom)) {
            (Some(i), Some(v)) => (i - v / RL_LINE).max(0.0),
            _ => 0.0,
        }
    };
    bump("ground current", (ignd_e - ignd_v).abs() / ignd_v.max(1e-6), LIM_IQ, format!("{} vs {}", eng3(ignd_e), eng3(ignd_v)));
    // PSRR: engine against vendor at the three frequencies
    let pe = plots.get("psrr").map(psrr_at).unwrap_or([None; 3]);
    let mut psrr_e = 0.0f64;
    let mut psrr_ms = String::new();
    let mut n = 0;
    for k in 0..3 {
        if let (Some(a), Some(b)) = (pe[k], m.psrr[k]) {
            psrr_e = psrr_e.max((a - b).abs());
            psrr_ms.push_str(&format!("{:.1}/{:.1} dB ", a, b));
            n += 1;
        }
    }
    if n > 0 {
        bump("PSRR", psrr_e, LIM_PSRR_DB, format!("engine/vendor {}", psrr_ms.trim()));
    }
    // enable: the engine must switch off at EN = 0 and on at EN = 3.3 V (the threshold is fitted; not an error limit)
    if plan.en.is_some() {
        if let Some(ep) = plots.get("en") {
            let pts = dc_points(ep, 1.0, s);
            let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
            let ok = ys.first().is_some_and(|y| *y < 0.2 * m.vnom) && ys.last().is_some_and(|y| *y > 0.97 * m.vnom);
            if !ok {
                bump("enable", 1.0, 0.5, format!("EN does not switch the output (threshold {} V)", m.ven_on.unwrap_or(0.0)));
            }
        }
    }
    (worst, parts.join("; "))
}

// ------------------------------------------------------------------------------------------------------ user text

/// A current in the units a user reads: "1.65 mA", "1.3 uA", "0 A", "under 1 uA".
fn amp(x: f64) -> String {
    let x = x.max(0.0);
    if x >= 1.0 {
        format!("{x:.2} A")
    } else if x >= 1e-3 {
        format!("{:.2} mA", x * 1e3)
    } else if x >= 1e-6 {
        format!("{:.1} uA", x * 1e6)
    } else if x <= 1e-12 {
        "0 A".into()
    } else {
        "under 1 uA".into()
    }
}

/// The no-load (lowest-load) ground current of a regulator: the input current at the load sweep's zero point, minus the
/// current the 240/720 divider draws from the output (adjustable parts only). None when the sweep gave no zero point.
fn no_load_ground(m: &RegMeas, divider: bool) -> Option<f64> {
    let q = m.load.iter().min_by(|a, b| a.0.abs().partial_cmp(&b.0.abs()).unwrap_or(std::cmp::Ordering::Equal))?;
    if q.0.abs() > 1e-6 {
        return None;
    }
    let div = if divider { q.1.abs() / (DIV.0 + DIV.1) } else { 0.0 };
    Some((q.2 - div).max(0.0))
}

/// The pins left open on the bench (a noise-reduction, bypass or unused pin): their catalog names, or "pin N".
fn open_pins(nodes: &[String], pins: &[String]) -> Vec<String> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.starts_with("nc"))
        .map(|(k, _)| match pins.get(k).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            Some(name) if name.chars().any(|c| c.is_ascii_alphabetic()) => format!("{name} pin left open"),
            _ => format!("pin {} left open", k + 1),
        })
        .collect()
}

/// The record's long text lists every figure, the assumed ones and the unmodelled ones; the shared helper's
/// `detail()` is private to `equiv_multi`, so the family renders the long form from the same parts.
fn full_text(t: &HowText) -> String {
    let mut s = t.source.trim().trim_end_matches('.').to_string();
    if !s.is_empty() {
        s.push('.');
    }
    if !t.figures.is_empty() {
        s.push_str(&format!(" {}.", t.figures.join(", ")));
    }
    if !t.assumed.is_empty() {
        s.push_str(&format!(" Assumed: {}.", t.assumed.join(", ")));
    }
    if !t.not_modelled.is_empty() {
        s.push_str(&format!(" Not modelled: {}.", t.not_modelled.join(", ")));
    }
    s
}

/// The user sentence and its long form of a fitted regulator: key figures a user knows (at most five), the figures the
/// engine assumes, what the block does not model; the long form adds the bench rows, the residuals against their
/// limits and the no-load condition of the ground current.
#[allow(clippy::too_many_arguments)]
fn regulator_text(type_desc: &str, plan: &Plan, m: &RegMeas, pins: &[String], params: &BTreeMap<String, f64>, worst: f64, summary: &str) -> (String, String) {
    let sign = if plan.neg { "-" } else { "" };
    let ignd_line = (m.iin_nom - m.iout_nom).max(0.0);
    let ignd_nl = no_load_ground(m, plan.divider);
    let ignd_show = ignd_nl.unwrap_or(ignd_line);
    let mut t = HowText::new("Fitted to the vendor model.");
    // the reference voltage a user reads is the bench output divided by the divider ratio the bench holds (4 for a
    // floating-ADJ part on the 240/720 divider, 1 + 240/720 for a feedback-to-ground part)
    let out_txt = match plan.variant {
        Some("adj3") | Some("adj5") => {
            let vref = m.vnom / reg_gain(plan);
            t.figure(format!("Reference {vref:.3} V"));
            format!("reference {vref:.4} V (bench output {sign}{:.4} V)", m.vnom)
        }
        _ => {
            t.figure(format!("Output {sign}{:.2} V", m.vnom));
            format!("output {sign}{:.4} V", m.vnom)
        }
    };
    if plan.variant != Some("adj3") {
        t.figure(format!("ground current {}", amp(ignd_show)));
    }
    match m.ilim {
        Some(i) => {
            t.figure(format!("current limit {:.2} A", i));
        }
        None => {
            t.assumed(format!("current limit {:.0} A", params.get("ilim").copied().unwrap_or(20.0)));
        }
    }
    t.figure(format!("dropout {:.2} V", m.vdo_b));
    let psrr_txt = match (m.psrr[0], m.psrr[1], m.psrr[2]) {
        (Some(a), Some(b), Some(c)) => {
            t.figure(format!("PSRR {a:.1}/{b:.1}/{c:.1} dB"));
            format!("PSRR {a:.1}/{b:.1}/{c:.1} dB at 100 Hz / 1 kHz / 10 kHz")
        }
        _ => {
            t.not_modelled("PSRR");
            "PSRR not measured".to_string()
        }
    };
    if plan.en.is_some() && m.ven_on.is_none() {
        t.assumed("enable threshold 1 V");
    }
    t.not_modelled("soft start");
    t.not_modelled("output noise");
    t.not_modelled("thermal shutdown");
    for p in open_pins(&plan.nodes(), pins) {
        t.not_modelled(p);
    }
    let ilim_txt = match m.ilim {
        Some(i) => format!("current limit {i:.2} A"),
        None => format!("current limit not reached in the sweep, assumed {:.0} A", params.get("ilim").copied().unwrap_or(20.0)),
    };
    let ignd_note = if plan.divider { "the 240/720 divider current is not counted" } else { "no load current" };
    let en_txt = match (plan.en, m.ven_on) {
        (Some(_), Some(v)) => format!(", enable threshold {v:.2} V"),
        _ => String::new(),
    };
    let detail = format!(
        "{type_desc}. Measured on the vendor model: {out_txt}, dropout {:.2} V at 500 ohm ({} at 10 mA, {} at half the current limit), {ilim_txt}{en_txt}, {psrr_txt}; ground current {} at the line bench, no-load ground current {} ({ignd_note}). Fitted against the vendor model on the same benches; worst error {:.1} % of its limit ({summary}). Full figures: {}",
        m.vdo_b,
        eng3(m.vdo_lo).trim(),
        eng3(m.vdo_hi).trim(),
        amp(ignd_line),
        amp(ignd_show),
        worst * 100.0,
        full_text(&t)
    );
    (t.how(), detail)
}

/// Fit one regulator: roles, benches, parameters, correction passes, record.
fn fit_regulator(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let Some((roles, neg)) = regulator_roles(rig, job, pins, why)? else {
        return Ok(None);
    };
    dbg(&format!("{} pins {pins:?} roles {roles:?} neg {neg}", job.mpn));
    // the plateau level from the probe sweep: the line bench repeats it, this gives the reference level
    let probe = quick_plateau(rig, &roles, neg, 40.0)?;
    let Some(pts) = probe else {
        *why = Some("regulator-vout: no regulated plateau on the supply sweep".into());
        return Ok(None);
    };
    let Some((vnom, _, _)) = line_level(&pts) else {
        *why = Some("regulator-vout: the plateau carries no output level".into());
        return Ok(None);
    };
    let vmax = pts.last().map_or(18.0, |q| q.0).max(18.0);
    // topology: a ground pin and a feedback pin are told from a floating-ADJ part by the divider ratio
    let has_gnd = roles.contains(&"gnd");
    let has_adj = roles.contains(&"adj");
    let (divider, vref_nom, variant, map, en, nc) = if has_adj && has_gnd {
        // two dividers: v2 / v1 = 0.375 for a floating ADJ, 2.25 for a feedback pin referred to ground
        let s = if neg { -1.0 } else { 1.0 };
        let measure_ratio = |rig: &mut PinRig, div: (f64, f64)| -> Result<Option<f64>, NgFail> {
            let (nodes, _) = probe_nodes(&roles);
            let mut els: Vec<El> = vec![
                El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(s * (vnom + 5.0)) },
                El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: 1e6 },
                El::R { name: "RA1".into(), a: "vout".into(), b: "adj".into(), r: div.0 },
                El::R { name: "RA2".into(), a: "adj".into(), b: "0".into(), r: div.1 },
            ];
            if roles.contains(&"en") {
                els.push(El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Dc(3.3) });
            }
            els.push(El::Dut { nodes });
            let b = Bench { name: "ratio".into(), els, ana: Ana::Op, reltol: 1e-4 };
            match run_vendor(rig, &b) {
                Ok(p) => Ok(p.get("v(vout)").and_then(|x| x.first().copied()).map(|v| s * v)),
                Err(e) if e.fatal || rig.dead => Err(e),
                Err(_) => Ok(None),
            }
        };
        let Some(v1) = measure_ratio(rig, DIV)? else {
            *why = Some("regulator-adjust: the adjustable part holds no output with a divider on its feedback pin".into());
            return Ok(None);
        };
        let Some(v2) = measure_ratio(rig, DIV2)? else {
            *why = Some("regulator-adjust: the adjustable part holds no output with the second divider".into());
            return Ok(None);
        };
        let r = if v1 > 1e-6 { v2 / v1 } else { 0.0 };
        if (r - 2.25).abs() < 0.8 {
            // feedback pin referred to ground: adj5 with the ADJ pin on the divider tap
            let (in_p, out_p, gnd_p, adj_p) = (roles.iter().position(|r| *r == "in").unwrap(), roles.iter().position(|r| *r == "out").unwrap(), roles.iter().position(|r| *r == "gnd").unwrap(), roles.iter().position(|r| *r == "adj").unwrap());
            let en_p = roles.iter().position(|r| *r == "en");
            let map = vec![en_p.unwrap_or(in_p), in_p, gnd_p, out_p, adj_p];
            let vref = vnom / (1.0 + DIV.0 / DIV.1);
            (true, vref, Some("adj5"), map, en_p, None)
        } else if (r - 0.375).abs() < 0.15 {
            // floating ADJ with a separate ground pin: the ground pin cannot be carried by adj3's three pins
            *why = Some("regulator-pins: a floating ADJ pin next to a ground pin is not a block the engine has".into());
            return Ok(None);
        } else {
            *why = Some(format!("regulator-adjust: divider ratio {r:.2} is neither a feedback-to-ground (2.25) nor a floating ADJ (0.375) part"));
            return Ok(None);
        }
    } else if has_adj {
        // floating ADJ, no ground pin (LM317 / LM337 / LT108x / AMS1117-ADJ): the 240/720 divider carries the
        // quiescent current into the output and sets Vout = vref (1 + 720/240) = 4 vref
        let in_p = roles.iter().position(|r| *r == "in").unwrap();
        let out_p = roles.iter().position(|r| *r == "out").unwrap();
        let adj_p = roles.iter().position(|r| *r == "adj").unwrap();
        let en_p = roles.iter().position(|r| *r == "en");
        (true, vnom / (1.0 + DIV.1 / DIV.0), Some("adj3"), vec![adj_p, out_p, in_p], en_p, None)
    } else {
        // fixed output: gnd pin; en5 with EN, en_pg with EN and PG, neg3 negative, fixed3 positive
        let in_p = roles.iter().position(|r| *r == "in").unwrap();
        let out_p = roles.iter().position(|r| *r == "out").unwrap();
        let gnd_p = roles.iter().position(|r| *r == "gnd").unwrap();
        let en_p = roles.iter().position(|r| *r == "en");
        let pg_p = roles.iter().position(|r| *r == "pg");
        if let Some(e) = en_p {
            if let Some(pg) = pg_p {
                (false, vnom, Some("en_pg"), vec![in_p, out_p, e, pg, gnd_p], Some(e), None)
            } else {
                // the engine's NC pin: a floating pin of the part (NR, BYP) when it has one, else the GND pin
                let float_p = roles.iter().enumerate().position(|(k, r)| *r == "float" && k != gnd_p);
                let nc_map = float_p.unwrap_or(gnd_p);
                (false, vnom, Some("en5"), vec![in_p, gnd_p, e, nc_map, out_p], Some(e), Some(nc_map))
            }
        } else if neg {
            (false, vnom, Some("neg3"), vec![gnd_p, in_p, out_p], None, None)
        } else {
            (false, vnom, Some("fixed3"), vec![in_p, gnd_p, out_p], None, None)
        }
    };
    let plan = Plan { roles, ty: "ldo", variant, map, neg, divider, en, nc };
    dbg(&format!("{} variant {:?} map {:?} divider {divider} vnom {vnom:.4} vref {vref_nom:.4} vmax {vmax:.1}", job.mpn, plan.variant, plan.map));
    // measure the vendor
    let Some(m) = measure_reg(rig, &plan, vnom, vmax, why)? else {
        return Ok(None);
    };
    dbg(&format!(
        "{} measured: vnom {:.4} vin_nom {:.2} v_nom {:.4} iin {:.4} iout {:.4} vdo_b {:.3} vdo_lo {:.3} vdo_hi {:.3} i_hi {:.3} ilim {:?} en_off {} en_on {} ven_on {:?} psrr {:?}",
        job.mpn, m.vnom, m.vin_nom, m.v_nom, m.iin_nom, m.iout_nom, m.vdo_b, m.vdo_lo, m.vdo_hi, m.i_hi, m.ilim, m.en_off, m.en_on, m.ven_on, m.psrr
    ));
    // A model whose output collapses at a fraction of a milliamp with its current-limit or enable pins left open
    // (the LT1175's Ilim2 / Ilim4 set the current limit through external resistors, floating on this bench) has no
    // load behaviour to measure: the fit would chase a 7 uA limit for minutes.
    if m.ilim.is_some_and(|l| l < 1e-3) {
        *why = Some(format!("regulator-load: the output collapses at {:.2} mA (a current-limit or enable pin needs an external part)", m.ilim.unwrap_or(0.0) * 1e3).into());
        return Ok(None);
    }
    // A model whose AC output ripple is not smaller than its input ripple is not a working regulator in this deck:
    // ngspice reads some raw LTspice / PSpice bodies wrongly (LM7905C: -2.8 dB at 100 Hz raw, 64.8 dB converted).
    // A non-fatal failure in the raw mode lets the worker try the converted deck; the converted deck keeps the
    // measurement it gives.
    if rig.mode == crate::ng::Mode::Ltpsa && m.psrr.iter().flatten().any(|&db| db < 0.5) {
        return Err(fail("regulator-ac: the output ripple is not smaller than the input ripple; the raw deck does not run this regulator"));
    }
    // EN: an enable that does not switch the output is not mapped (fixed / adjustable without EN)
    let mut plan = plan;
    if plan.en.is_some() && !(m.en_off && m.en_on) {
        let in_p = plan.roles.iter().position(|r| *r == "in").unwrap();
        let out_p = plan.roles.iter().position(|r| *r == "out").unwrap();
        let en_p = plan.roles.iter().position(|r| *r == "en");
        let gnd_p = plan.roles.iter().position(|r| *r == "gnd");
        plan.en = None;
        plan.map = match plan.variant {
            Some("adj5") => {
                let adj_p = plan.roles.iter().position(|r| *r == "adj").unwrap();
                vec![in_p, in_p, gnd_p.unwrap_or(adj_p), out_p, adj_p]
            }
            Some("en_pg") | Some("en5") => {
                let gnd_p = gnd_p.unwrap_or(in_p);
                if plan.variant == Some("en_pg") {
                    let pg = plan.roles.iter().position(|r| *r == "pg").unwrap();
                    vec![in_p, out_p, en_p.unwrap_or(in_p), pg, gnd_p]
                } else {
                    vec![in_p, gnd_p, en_p.unwrap_or(in_p), gnd_p, out_p]
                }
            }
            _ => plan.map.clone(),
        };
    }
    // fit
    let mut params = reg_params(&plan, &m, vref_nom);
    let benches = reg_benches(&plan, &m, vmax);
    let mut plots = match run_engine(&plan, &params, &benches) {
        Ok(p) => p,
        Err(e) => {
            *why = Some(format!("regulator-engine: the fitted block did not run: {e}"));
            return Ok(None);
        }
    };
    // correction passes: values the engine's own shapes move (output, iq, rout, lnr, dropout)
    let s = if plan.neg { -1.0 } else { 1.0 };
    let gain = reg_gain(&plan);
    dbg(&format!("{} initial params {params:?}", job.mpn));
    for pass in 0..2 {
        let line = plots.get("line").map(|p| dc_points(p, s, s)).unwrap_or_default();
        let lxs: Vec<f64> = line.iter().map(|q| q.0).collect();
        let lys: Vec<f64> = line.iter().map(|q| q.1).collect();
        let lis: Vec<f64> = line.iter().map(|q| q.2).collect();
        let ve_nom = at(&lxs, &lys, m.vin_nom);
        let ie_nom = at(&lxs, &lis, m.vin_nom);
        if let (Some(ve), Some(ie)) = (ve_nom, ie_nom) {
            // output level, line regulation and output resistance: the engine's output at the line bench's nominal
            // point against the vendor's; the line chord from vin_nom to the top of the sweep; the load chord over the
            // compared currents. The engine's line regulation and output resistance act on the target, so both changes
            // are divided by the target-to-output gain.
            let vxs: Vec<f64> = m.line.iter().map(|q| q.0).collect();
            let vys: Vec<f64> = m.line.iter().map(|q| q.1).collect();
            let key = if plan.variant == Some("adj3") || plan.variant == Some("adj5") { "vref" } else { "vset" };
            if let (Some(ve), true) = (at(&lxs, &lys, m.vin_nom), m.v_nom > 0.0) {
                let delta = (m.v_nom - ve) / gain;
                if delta.is_finite() {
                    params.insert(key.into(), sig3((params[key] + delta).max(0.01)));
                }
            }
            let hi = m.line.last().map_or(m.vin_nom + 1.0, |q| q.0);
            if let (Some(ve0), Some(ve1), Some(vv0), Some(vv1)) = (at(&lxs, &lys, m.vin_nom), at(&lxs, &lys, hi), at(&vxs, &vys, m.vin_nom), at(&vxs, &vys, hi)) {
                // the output's slope (V/V), engine against vendor; the parameter is the target's, in mV/V
                let d = ((vv1 - vv0) - (ve1 - ve0)) / (hi - m.vin_nom) * 1e3 / gain;
                if d.is_finite() {
                    params.insert("lnr".into(), sig3((params["lnr"] + d).clamp(-1e3, 1e3)));
                }
            }
            let load = plots.get("load").map(|p| dc_points(p, s, s)).unwrap_or_default();
            let ixs: Vec<f64> = load.iter().map(|q| q.0).collect();
            let iys: Vec<f64> = load.iter().map(|q| q.1).collect();
            let ilim = m.ilim.unwrap_or(20.0);
            let (i_lo, i_hi) = (0.001, (0.6 * ilim).max(0.01));
            if let (Some(ve0), Some(ve1), Some(vv0), Some(vv1)) = (at(&ixs, &iys, i_lo), at(&ixs, &iys, i_hi), pt_at(&m.load, i_lo).map(|q| q.0), pt_at(&m.load, i_hi).map(|q| q.0)) {
                let sv = (vv0 - vv1) / (i_hi - i_lo);
                let se = (ve0 - ve1) / (i_hi - i_lo);
                params.insert("rout".into(), sig3((params["rout"] + (sv - se) / gain).clamp(1e-4, 1e4)));
            }
            // ground current
            let ignd_e = (ie - ve / RL_LINE).max(0.0);
            let ignd_v = (m.iin_nom - m.iout_nom).max(0.0);
            let k = if plan.variant == Some("adj3") { 2.0 } else { 1.0 };
            let iq = params["iq"];
            let di = (ignd_v - ignd_e) / k;
            if di.is_finite() {
                params.insert("iq".into(), sig3((iq + di).max(0.0)));
            }
            // dropout: the follower offset at the three loads sets vdo0 and the slope
            let edrop = |name: &str| -> Option<f64> { vdo_follower(&dc_points(plots.get(name)?, s, s), m.vnom) };
            let mut dv: Vec<(f64, f64)> = vec![];
            for (i, vendor, engine) in [
                (m.vnom / RL_LINE, m.vdo_b, edrop("line")),
                (0.01, m.vdo_lo, edrop("drop_lo")),
                (m.i_hi, m.vdo_hi, edrop("drop_hi")),
            ] {
                if let (true, Some(ev)) = (vendor > 0.02, engine) {
                    dv.push((i, vendor - ev));
                }
            }
            if !dv.is_empty() {
                let ilim = m.ilim.unwrap_or(20.0);
                let cur_a = params["vdo0"];
                let cur_b = ((params["vdo"] - cur_a) / ilim).max(0.0);
                let (a, b) = vdo_fix(&dv, cur_a, cur_b);
                params.insert("vdo0".into(), sig3(a));
                params.insert("vdo".into(), sig3((a + b * ilim).max(a + 0.005)));
            }
        }
        match run_engine(&plan, &params, &benches) {
            Ok(p) => plots = p,
            Err(e) => {
                *why = Some(format!("regulator-engine: the fitted block did not run: {e}"));
                return Ok(None);
            }
        }
        let l2 = plots.get("line").map(|p| dc_points(p, s, s)).unwrap_or_default();
        let lx: Vec<f64> = l2.iter().map(|q| q.0).collect();
        let ly: Vec<f64> = l2.iter().map(|q| q.1).collect();
        let li: Vec<f64> = l2.iter().map(|q| q.2).collect();
        let edrop = |name: &str| -> Option<f64> { vdo_follower(&dc_points(plots.get(name)?, s, s), m.vnom) };
        let ld = plots.get("load").map(|p| dc_points(p, s, s)).unwrap_or_default();
        dbg(&format!(
            "{} pass {pass}: params {params:?} line@nom {:?} @hi {:?} iin {:?} | vdo line {:?} lo {:?} hi {:?} | load lim {:?} | psrr {:?}",
            job.mpn,
            at(&lx, &ly, m.vin_nom),
            at(&lx, &ly, m.line.last().map_or(m.vin_nom + 1.0, |q| q.0)),
            at(&lx, &li, m.vin_nom),
            edrop("line"),
            edrop("drop_lo"),
            edrop("drop_hi"),
            limit_on(&ld, m.vnom),
            plots.get("psrr").map(psrr_at)
        ));
    }
    // PSRR refit with the final line-regulation floor. The engine's ripple feedthrough is the line-regulation slope
    // (a flat feedthrough `h = gain * lnr / 1000`) plus the PSRR term, so the rejection can never be better than the
    // floor. A regulator's rejection at 100 Hz can be better than its DC line-regulation chord (LM7805: 73 dB against
    // 70 dB): lower the line slope to the best measured rejection (the smallest measured feedthrough) while the
    // line-regulation error stays inside 80 % of its limit, then fit the PSRR above that floor.
    if m.psrr.iter().any(|x| x.is_some()) {
        let mut h = gain * params["lnr"] * 1e-3;
        let h_best = m.psrr.iter().flatten().map(|&db| 10f64.powf(-db / 20.0)).fold(f64::INFINITY, f64::min);
        if h_best.is_finite() && h > h_best {
            let hi = m.line.last().map_or(m.vin_nom + 1.0, |q| q.0);
            let span = (hi - m.vin_nom).max(0.1);
            let line = plots.get("line").map(|p| dc_points(p, s, s)).unwrap_or_default();
            let lxs: Vec<f64> = line.iter().map(|q| q.0).collect();
            let lys: Vec<f64> = line.iter().map(|q| q.1).collect();
            let vxs: Vec<f64> = m.line.iter().map(|q| q.0).collect();
            let vys: Vec<f64> = m.line.iter().map(|q| q.1).collect();
            let line_err = match (at(&lxs, &lys, m.vin_nom), at(&lxs, &lys, hi), at(&vxs, &vys, m.vin_nom), at(&vxs, &vys, hi)) {
                (Some(ve0), Some(ve1), Some(vv0), Some(vv1)) => ((ve1 - ve0).abs() - (vv1 - vv0).abs()).abs(),
                _ => 0.0,
            };
            let budget = (0.8 * LIM_REG * m.vnom - line_err).max(0.0);
            if (h - h_best) * span <= budget {
                h = h_best;
                params.insert("lnr".into(), sig3((h * 1e3 / gain).clamp(-1e3, 1e3)));
            }
        }
        if let Some((db, fc, _)) = fit_psrr(&m.psrr, h, gain) {
            params.insert("psrr_db".into(), sig3(db));
            params.insert("psrr_fc".into(), sig3(fc));
        }
    }
    // refine the enable threshold from the engine's own sweep (not part of the error limit)
    if plan.en.is_some() {
        if let Some(ep) = plots.get("en") {
            let pts = dc_points(ep, 1.0, s);
            let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
            let mut ve = None;
            for w in pts.windows(2) {
                let ((e0, y0, _), (e1, y1, _)) = (w[0], w[1]);
                if y0 < 0.5 * m.vnom && y1 >= 0.5 * m.vnom && e1 > e0 {
                    ve = Some(e0 + (e1 - e0) * (0.5 * m.vnom - y0) / (y1 - y0));
                    break;
                }
            }
            if let (Some(a), Some(b)) = (ve, m.ven_on) {
                let cur = params["ven_on"];
                params.insert("ven_on".into(), sig3((cur + (b - a)).clamp(0.0, 5.0)));
            }
        }
    }
    // one final run with the fitted parameters; the error is measured on the engine's own plots
    match run_engine(&plan, &params, &benches) {
        Ok(p) => plots = p,
        Err(e) => {
            *why = Some(format!("regulator-engine: the fitted block did not run: {e}"));
            return Ok(None);
        }
    }
    let (mut worst, summary) = fit_against(&m, &plan, &params, &plots);
    if !worst.is_finite() {
        worst = 9.0;
    }
    let over = worst > 1.0 + 1e-9;
    let mut pjson = Map::new();
    for (k, v) in &params {
        pjson.insert(k.clone(), json!(v));
    }
    let type_desc = match plan.variant {
        Some("adj3") => "adjustable LDO (ADJ pin: V(OUT) - V(ADJ) = vref)",
        Some("adj5") => "adjustable LDO with enable (ADJ referred to ground)",
        Some("en5") => "LDO with enable",
        Some("en_pg") => "LDO with enable and power-good",
        Some("neg3") => "negative fixed LDO",
        _ => "fixed LDO",
    };
    let (how, detail) = regulator_text(&type_desc, &plan, &m, pins, &params, worst, &summary);
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "regulator".into(),
        equiv: Some(json!({ "type": plan.ty, "variant": plan.variant, "p": pjson, "pins": plan.map })),
        err: sig3(worst.max(1e-9)),
        max: sig3(worst.max(1e-9)),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: over,
        how,
        detail,
        ..Default::default()
    }))
}

// ------------------------------------------------------------------------------------------------------ references

/// Roles and wiring of a reference: series (`in`, `out`, `gnd`, optional `ref` feedback and `x` trim pins) or shunt
/// (`k`, `a`, optional `ref`).
struct RefPlan {
    roles: Vec<&'static str>,
    shunt: bool,
    negative: bool,
}

impl RefPlan {
    fn nodes(&self) -> Vec<String> {
        // in and out are wired (the first of each); a feedback pin (`ref`) is tied to the output for a series part and to
        // the cathode for a shunt; everything else floats
        let mut nodes = vec![];
        let (mut si, mut so) = (false, false);
        for (k, r) in self.roles.iter().enumerate() {
            let n = match *r {
                "in" if !si => {
                    si = true;
                    "vin".into()
                }
                "out" if !so => {
                    so = true;
                    "vout".into()
                }
                "gnd" => "0".into(),
                "ref" => {
                    if self.shunt {
                        "vout".into()
                    } else {
                        "vout".into()
                    }
                }
                "k" => "vout".into(),
                "a" => "0".into(),
                "en" => "vin".into(),
                _ => format!("nc{k}"),
            };
            nodes.push(n);
        }
        nodes
    }
    fn nc_els(&self, nodes: &[String]) -> Vec<El> {
        nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.starts_with("nc"))
            .map(|(k, n)| El::R { name: format!("RNC{k}"), a: n.clone(), b: "0".into(), r: 1e9 })
            .collect()
    }
}

/// The shunt or series role list of a reference from comments/names, or by measurement for three pins.
fn reference_roles(rig: &mut PinRig, job: &EquivJob, pins: &[String], why: &mut Option<String>) -> Result<Option<RefPlan>, NgFail> {
    if let Some(roles) = roles_of(pins, job, Class::Reference) {
        let shunt = roles.contains(&"k");
        return Ok(Some(RefPlan { roles, shunt, negative: false }));
    }
    if pins.len() == 3 {
        // three unnamed pins: (in, out, gnd) orders; 6/9 V for a low-voltage part, 30/40 V for a 10 V one
        for (v1, v2) in [(6.0f64, 9.0f64), (30.0, 40.0)] {
            for o in TRI_ORDERS {
                let Some((a, _)) = tri_probe(rig, o, 1.0, v1, false)? else { continue };
                if !(0.4..=11.5).contains(&a) {
                    continue;
                }
                let Some((b, _)) = tri_probe(rig, o, 1.0, v2, false)? else { continue };
                if (b - a).abs() <= 0.02 * a.abs() + 0.01 {
                    let mut roles = vec!["x"; 3];
                    roles[o[0]] = "in";
                    roles[o[1]] = "out";
                    roles[o[2]] = "gnd";
                    return Ok(Some(RefPlan { roles, shunt: false, negative: false }));
                }
            }
        }
    }
    *why = Some("reference-pins: no pin names or header roles, and no pin order regulates as a reference".into());
    Ok(None)
}

/// A series reference's measurements.
#[derive(Clone, Debug, Default)]
struct RefMeas {
    vnom: f64,
    vin_nom: f64,
    v_nom: f64,
    iin_nom: f64,
    iout_nom: f64,
    /// dropout: the input-output offset in the follower region of the supply sweep
    vdo: f64,
    vmax: f64,
    ilim: Option<f64>,
    /// ground current at no load (the datasheet's quiescent-current row): the input current with the output open
    iq_nl: Option<f64>,
    line: Vec<(f64, f64, f64)>,
    load: Vec<(f64, f64, f64)>,
}

/// The level of a coarse supply sweep of a reference: median of its top third, flat to 3 %, between 0.4 and 12.5 V.
fn ref_level(pts: &[(f64, f64, f64)]) -> Option<f64> {
    if pts.len() < 20 {
        return None;
    }
    let top = &pts[pts.len() * 2 / 3..];
    let mut ys: Vec<f64> = top.iter().map(|q| q.1).collect();
    let mn = ys.iter().cloned().fold(f64::INFINITY, f64::min);
    let mx = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let level = median(&mut ys)?;
    (level > 0.4 && level < 12.5 && (mx - mn) < 0.03 * level).then_some(level)
}

/// Measure the vendor model of a series reference: a coarse supply sweep (1 V: level, dropout follower, line slope) and a
/// load sweep (current limit, output resistance). A transistor-level reference macro-model (AD581: ~0.3 s a point) makes
/// the grid count; the engine's own sweeps are fine and cheap.
fn measure_ref(rig: &mut PinRig, plan: &RefPlan, why: &mut Option<String>) -> Result<Option<RefMeas>, NgFail> {
    let nodes = plan.nodes();
    let nc = plan.nc_els(&nodes);
    // 0..30 V, then 40 V when a 10 V part does not regulate below 30 V
    let mut vmax = 30.0;
    let mut lpts: Vec<(f64, f64, f64)> = vec![];
    let mut lev = None;
    for vm in [30.0f64, 40.0] {
        vmax = vm;
        let mut els = vec![El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(0.0) }, El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: RL_REF }];
        els.extend(nc.clone());
        els.push(El::Dut { nodes: nodes.clone() });
        let b = Bench { name: "ref line".into(), els, ana: Ana::Dc { src: "VIN".into(), start: 0.0, stop: vm, step: 1.0 }, reltol: 1e-4 };
        match run_vendor(rig, &b) {
            Ok(p) => {
                lpts = dc_points(&p, 1.0, 1.0);
                lev = ref_level(&lpts);
                if lev.is_some() {
                    break;
                }
            }
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => {}
        }
        if vm >= 40.0 {
            break;
        }
    }
    let Some(vnom) = lev else {
        *why = Some("reference-vout: the vendor model holds no regulated output on a 30 V supply sweep".into());
        return Ok(None);
    };
    let vin_nom = (vnom + 5.0).min(vmax - 0.2);
    let xs: Vec<f64> = lpts.iter().map(|q| q.0).collect();
    let ys: Vec<f64> = lpts.iter().map(|q| q.1).collect();
    let is: Vec<f64> = lpts.iter().map(|q| q.2).collect();
    let vdo = vdo_follower(&lpts, vnom).unwrap_or(0.5);
    let mut m = RefMeas { vnom, vin_nom, vdo, vmax, line: lpts, ..Default::default() };
    if let (Some(v_n), Some(iin_n)) = (at(&xs, &ys, vin_nom), at(&xs, &is, vin_nom)) {
        m.v_nom = v_n;
        m.iin_nom = iin_n;
        m.iout_nom = v_n / RL_REF;
    }
    if m.v_nom <= 0.0 {
        return Ok(None);
    }
    // load sweep: 0..50 mA; the current limit and the load slope
    let mut els = vec![
        El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(m.vin_nom) },
        El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: 1e12 },
        El::I { name: "ILOAD".into(), p: "vout".into(), n: "0".into(), dc: 0.0, ac: false },
    ];
    els.extend(nc.clone());
    els.push(El::Dut { nodes: nodes.clone() });
    let b = Bench { name: "ref load".into(), els, ana: Ana::Dc { src: "ILOAD".into(), start: 0.0, stop: 0.05, step: 0.002 }, reltol: 1e-4 };
    match run_vendor(rig, &b) {
        Ok(p) => {
            m.load = dc_points(&p, 1.0, 1.0);
            m.ilim = limit_on(&m.load, vnom);
        }
        Err(e) if e.fatal || rig.dead => return Err(e),
        Err(_) => {}
    }
    // no-load ground current (the datasheet's quiescent-current row): the input current with the output open
    let mut els = vec![El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(m.vin_nom) }, El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: 1e12 }];
    els.extend(nc.clone());
    els.push(El::Dut { nodes: nodes.clone() });
    let b = Bench { name: "ref noload".into(), els, ana: Ana::Op, reltol: 1e-4 };
    if let Ok(p) = run_vendor(rig, &b) {
        if let Some(i) = p.get("i(vin)").and_then(|v| v.first().copied()) {
            m.iq_nl = Some((-i).max(0.0));
        }
    }
    Ok(Some(m))
}

/// Fit a series reference onto `reg` kind `ref` (in, out, gnd): vset, vdo, lnr, vin_nom, rout, iq, ilim. Its supply
/// sweep is the vendor's (the engine's own is fine and cheap), its load sweep stops below the current limit (beyond it
/// the forced current has nowhere to go and the output node runs away).
fn fit_reference_series(job: &EquivJob, rig: &mut PinRig, pins: &[String], plan: &RefPlan, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let Some(m) = measure_ref(rig, plan, why)? else { return Ok(None) };
    let in_p = plan.roles.iter().position(|r| *r == "in").unwrap();
    let out_p = plan.roles.iter().position(|r| *r == "out").unwrap();
    let gnd_p = plan.roles.iter().position(|r| *r == "gnd").unwrap();
    let regplan = Plan { roles: vec![], ty: "reg", variant: Some("ref"), map: vec![in_p, out_p, gnd_p], neg: false, divider: false, en: None, nc: None };
    let ilim_eff = m.ilim.unwrap_or(0.05);
    let load_stop = (0.95 * ilim_eff).clamp(0.002, 0.05);
    let mk_benches = |vin_nom: f64| -> Vec<Bench> {
        let nodes = plan.nodes();
        let nc = plan.nc_els(&nodes);
        let mut v = vec![];
        let mut mk = |name: &str, els: Vec<El>, ana: Ana| -> Bench {
            let mut e = els;
            e.extend(nc.clone());
            e.push(El::Dut { nodes: nodes.clone() });
            Bench { name: name.into(), els: e, ana, reltol: 1e-4 }
        };
        v.push(mk(
            "line",
            vec![El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(0.0) }, El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: RL_REF }],
            Ana::Dc { src: "VIN".into(), start: 0.0, stop: m.vmax, step: 0.05 },
        ));
        v.push(mk(
            "load",
            vec![
                El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin_nom) },
                El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r: 1e12 },
                El::I { name: "ILOAD".into(), p: "vout".into(), n: "0".into(), dc: 0.0, ac: false },
            ],
            Ana::Dc { src: "ILOAD".into(), start: 0.0, stop: load_stop, step: load_stop / 40.0 },
        ));
        v
    };
    let benches = mk_benches(m.vin_nom);
    // initial parameters
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    params.insert("vset".into(), sig3(m.vnom));
    params.insert("vdo".into(), sig3(m.vdo.max(0.01)));
    let vmax = m.vmax;
    let line_pairs = |xs: &[f64], ys: &[f64]| -> Vec<(f64, f64)> {
        let mut v = vec![];
        for x in [m.vin_nom, (0.5 * (m.vin_nom + vmax)).max(m.vin_nom), vmax] {
            if let Some(y) = at(xs, ys, x) {
                v.push((x - m.vin_nom, y));
            }
        }
        v
    };
    let vxs: Vec<f64> = m.line.iter().map(|q| q.0).collect();
    let vys: Vec<f64> = m.line.iter().map(|q| q.1).collect();
    let mut line_pts = line_pairs(&vxs, &vys);
    let lnr = {
        let (_, b) = fit_ab(&line_pts);
        (b * 1e3).clamp(-1e3, 1e3)
    };
    line_pts.clear();
    params.insert("lnr".into(), sig3(lnr));
    params.insert("vin_nom".into(), sig3(m.vin_nom));
    let load_pts = |xs: &[f64], ys: &[f64]| -> Vec<(f64, f64)> {
        let mut v = vec![];
        for i in [0.0005, 0.002, 0.01, (0.6 * ilim_eff).max(0.01)] {
            if let Some(y) = at(xs, ys, i) {
                v.push((i, y));
            }
        }
        v
    };
    let lxs0: Vec<f64> = m.load.iter().map(|q| q.0).collect();
    let lys0: Vec<f64> = m.load.iter().map(|q| q.1).collect();
    let rout = {
        let (_, b) = fit_ab(&load_pts(&lxs0, &lys0));
        (-b).clamp(1e-4, 1e4)
    };
    params.insert("rout".into(), sig3(rout));
    params.insert("iq".into(), sig3((m.iin_nom - m.iout_nom).max(1e-7)));
    params.insert("ilim".into(), sig3(if let Some(il) = m.ilim { il.max(0.001) } else { 1.0 }));
    let run = |params: &BTreeMap<String, f64>| -> Result<BTreeMap<String, Plot>, String> {
        let mut out = BTreeMap::new();
        for b in &benches {
            out.insert(b.name.clone(), engine_plot(b, "reg", Some("ref"), params, &regplan.map)?);
        }
        Ok(out)
    };
    let mut plots = match run(&params) {
        Ok(p) => p,
        Err(e) => {
            *why = Some(format!("reference-engine: the fitted block did not run: {e}"));
            return Ok(None);
        }
    };
    let i_line = m.vnom / RL_REF;
    for _ in 0..2 {
        let line = plots.get("line").map(|p| dc_points(p, 1.0, 1.0)).unwrap_or_default();
        let lxs: Vec<f64> = line.iter().map(|q| q.0).collect();
        let lys: Vec<f64> = line.iter().map(|q| q.1).collect();
        let lis: Vec<f64> = line.iter().map(|q| q.2).collect();
        let load = plots.get("load").map(|p| dc_points(p, 1.0, 1.0)).unwrap_or_default();
        let ixs: Vec<f64> = load.iter().map(|q| q.0).collect();
        let iys: Vec<f64> = load.iter().map(|q| q.1).collect();
        // residual (vendor - engine) on the line points and the load points: level, line slope, output resistance
        let mut dl: Vec<(f64, f64)> = vec![];
        for (dx, vy) in line_pairs(&vxs, &vys) {
            if let Some(ey) = at(&lxs, &lys, m.vin_nom + dx) {
                dl.push((dx, vy - ey));
            }
        }
        let mut di: Vec<(f64, f64)> = vec![];
        for (i, vy) in load_pts(&lxs0, &lys0) {
            if let Some(ey) = at(&ixs, &iys, i) {
                di.push((i - i_line, vy - ey));
            }
        }
        let (a1, b1) = fit_ab(&dl);
        let (a2, b2) = fit_ab(&di);
        if !dl.is_empty() || !di.is_empty() {
            let a = if dl.is_empty() { a2 } else if di.is_empty() { a1 } else { 0.5 * (a1 + a2) };
            params.insert("vset".into(), sig3((params["vset"] + a).max(0.05)));
        }
        if !dl.is_empty() {
            params.insert("lnr".into(), sig3((params["lnr"] + b1 * 1e3).clamp(-1e3, 1e3)));
        }
        if !di.is_empty() {
            params.insert("rout".into(), sig3((params["rout"] - b2).clamp(1e-4, 1e4)));
        }
        if let (Some(ve), Some(ie)) = (at(&lxs, &lys, m.vin_nom), at(&lxs, &lis, m.vin_nom)) {
            let ignd_e = (ie - ve / RL_REF).max(0.0);
            let ignd_v = (m.iin_nom - m.iout_nom).max(0.0);
            params.insert("iq".into(), sig3((params["iq"] + (ignd_v - ignd_e)).max(0.0)));
        }
        // dropout: the follower offset of the engine's supply sweep against the vendor's
        let vdo_e = vdo_follower(&line, m.vnom).unwrap_or(m.vdo);
        params.insert("vdo".into(), sig3((params["vdo"] + (m.vdo - vdo_e)).clamp(0.005, 20.0)));
        match run(&params) {
            Ok(p) => plots = p,
            Err(e) => {
                *why = Some(format!("reference-engine: the fitted block did not run: {e}"));
                return Ok(None);
            }
        }
    }
    // errors, measured on the engine's own plots
    let mut worst = 0.0f64;
    let mut parts: Vec<String> = vec![];
    let mut bump = |name: &str, err: f64, lim: f64, text: String| {
        let r = err / lim;
        if r > worst {
            worst = r;
        }
        parts.push(format!("{name} {text} ({:.1} % of limit)", r * 100.0));
    };
    let line = plots.get("line").map(|p| dc_points(p, 1.0, 1.0)).unwrap_or_default();
    let lxs: Vec<f64> = line.iter().map(|q| q.0).collect();
    let lys: Vec<f64> = line.iter().map(|q| q.1).collect();
    let lis: Vec<f64> = line.iter().map(|q| q.2).collect();
    let ve_nom = at(&lxs, &lys, m.vin_nom).unwrap_or(0.0);
    bump("output", (ve_nom - m.v_nom).abs() / m.v_nom, LIM_VOUT, format!("{ve_nom:.4} V vs {:.4} V", m.v_nom));
    // supply points above dropout: nominal, mid, the top
    let mut reg_e = 0.0f64;
    for x in [m.vin_nom, (0.5 * (m.vin_nom + vmax)).max(m.vin_nom), vmax] {
        if let (Some(a), Some(b)) = (pt_at(&m.line, x).map(|q| q.0), at(&lxs, &lys, x)) {
            reg_e = reg_e.max((b - a).abs() / m.vnom);
        }
    }
    let load = plots.get("load").map(|p| dc_points(p, 1.0, 1.0)).unwrap_or_default();
    let ixs: Vec<f64> = load.iter().map(|q| q.0).collect();
    let iys: Vec<f64> = load.iter().map(|q| q.1).collect();
    for i in [0.0005, 0.002, 0.01, (0.6 * ilim_eff).max(0.01)] {
        if let (Some(a), Some(b)) = (pt_at(&m.load, i).map(|q| q.0), at(&ixs, &iys, i)) {
            reg_e = reg_e.max((b - a).abs() / m.vnom);
        }
    }
    bump("regulation", reg_e, LIM_REG, format!("{:.3} % of the output", reg_e * 100.0));
    let vdo_e = vdo_follower(&line, m.vnom).unwrap_or(m.vdo);
    bump("dropout", (vdo_e - m.vdo).abs() / m.vdo.max(0.02), LIM_VDO, format!("{:.3} V vs {:.3} V", vdo_e, m.vdo));
    if let Some(il) = m.ilim {
        let ie = limit_on(&load, m.vnom).or_else(|| params.get("ilim").copied());
        if let Some(ie) = ie {
            bump("current limit", (ie - il).abs() / il, LIM_ILIM, format!("{:.3} A vs {:.3} A", ie, il));
        }
    }
    let ignd_v = (m.iin_nom - m.iout_nom).max(0.0);
    let ignd_e = at(&lxs, &lis, m.vin_nom).zip(at(&lxs, &lys, m.vin_nom)).map(|(i, v)| (i - v / RL_REF).max(0.0)).unwrap_or(0.0);
    bump("ground current", (ignd_e - ignd_v).abs() / ignd_v.max(1e-6), LIM_IQ, format!("{} vs {}", eng3(ignd_e), eng3(ignd_v)));
    if !worst.is_finite() {
        worst = 9.0;
    }
    let mut pjson = Map::new();
    for (k, v) in &params {
        pjson.insert(k.clone(), json!(v));
    }
    let iq_show = m.iq_nl.unwrap_or(ignd_v);
    let mut t = HowText::new("Fitted to the vendor model.");
    t.figure(format!("Output {:.3} V", m.vnom));
    t.figure(format!("ground current {}", amp(iq_show)));
    match m.ilim {
        Some(i) => {
            t.figure(format!("current limit {:.1} mA", i * 1e3));
        }
        None => {
            t.assumed(format!("current limit {:.0} A", params.get("ilim").copied().unwrap_or(1.0)));
        }
    }
    t.figure(format!("dropout {:.2} V", m.vdo));
    t.figure(format!("line regulation {:.3} mV/V", params.get("lnr").copied().unwrap_or(0.0)));
    t.not_modelled("PSRR");
    t.not_modelled("temperature drift");
    t.not_modelled("output noise");
    for p in open_pins(&plan.nodes(), pins) {
        t.not_modelled(p);
    }
    let ilim_txt = match m.ilim {
        Some(i) => format!("current limit {:.1} mA", i * 1e3),
        None => format!("current limit not reached in the 50 mA sweep, assumed {:.0} A", params.get("ilim").copied().unwrap_or(1.0)),
    };
    let detail = format!(
        "Series reference on the power block (kind ref). Measured on the vendor model: output {:.4} V, dropout {:.2} V, line regulation {:.3} mV/V, {ilim_txt}; ground current {} at the 10 kOhm bench load, no-load ground current {}. Fitted against the vendor model on the same benches; worst error {:.1} % of its limit ({}). Full figures: {}",
        m.vnom,
        m.vdo,
        params.get("lnr").copied().unwrap_or(0.0),
        amp(ignd_v),
        amp(iq_show),
        worst * 100.0,
        parts.join("; "),
        full_text(&t)
    );
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "regulator".into(),
        equiv: Some(json!({ "type": "reg", "variant": "ref", "p": pjson, "pins": regplan.map })),
        err: sig3(worst.max(1e-9)),
        max: sig3(worst.max(1e-9)),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: worst > 1.0 + 1e-9,
        how: t.how(),
        detail,
        ..Default::default()
    }))
}

/// A shunt reference: cathode current through a 2.2 kOhm resistor from a swept supply (`vref` shunt, or the two-pin
/// series symbol for a two-terminal shunt). Measured: the voltage and the dynamic resistance over the top third.
fn fit_reference_shunt(job: &EquivJob, rig: &mut PinRig, pins: &[String], plan: &RefPlan, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let nodes = plan.nodes();
    let nc = plan.nc_els(&nodes);
    let mk = |vmax: f64| -> Bench {
        let mut els = vec![
            El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(0.0) },
            El::R { name: "RS".into(), a: "vin".into(), b: "vout".into(), r: RS_SHUNT },
        ];
        els.extend(nc.clone());
        els.push(El::Dut { nodes: nodes.clone() });
        Bench { name: "shunt line".into(), els, ana: Ana::Dc { src: "VIN".into(), start: 0.0, stop: vmax, step: 0.02 }, reltol: 1e-4 }
    };
    let mut pts = vec![];
    let mut vnom = 0.0;
    for vm in [15.0f64, 30.0] {
        match run_vendor(rig, &mk(vm)) {
            Ok(p) => {
                pts = dc_points(&p, 1.0, 1.0);
                if let Some((v, _, _)) = line_level(&pts) {
                    vnom = v;
                    if v < 12.0 {
                        break;
                    }
                }
            }
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => {}
        }
    }
    if !(vnom > 0.4 && vnom < 12.0) {
        *why = Some("reference-shunt: the cathode does not regulate on a 15 V sweep through 2.2 kOhm".into());
        return Ok(None);
    }
    // dynamic resistance over the top third: dv / di with i = (vin - v) / RS
    let xs: Vec<f64> = pts.iter().map(|q| q.0).collect();
    let ys: Vec<f64> = pts.iter().map(|q| q.1).collect();
    let vend = xs.last().copied().unwrap_or(15.0);
    let (v0, v1) = (vend * 2.0 / 3.0, vend);
    let (a, b) = match (at(&xs, &ys, v0), at(&xs, &ys, v1)) {
        (Some(a), Some(b)) => (a, b),
        _ => {
            *why = Some("reference-shunt: the sweep ended before the top third".into());
            return Ok(None);
        }
    };
    let ia = (v0 - a) / RS_SHUNT;
    let ib = (v1 - b) / RS_SHUNT;
    if ib <= ia + 1e-9 {
        *why = Some("reference-shunt: the cathode current does not rise with the supply".into());
        return Ok(None);
    }
    let zka = ((b - a) / (ib - ia)).max(1e-4);
    let shunt3 = plan.roles.iter().any(|r| *r == "ref") || plan.roles.iter().any(|r| *r == "k");
    let mut p: BTreeMap<String, f64> = BTreeMap::new();
    p.insert("v".into(), sig3(vnom));
    let (ty, variant, map): (&'static str, Option<&'static str>, Vec<usize>) = if shunt3 {
        let k = plan.roles.iter().position(|r| *r == "k").unwrap_or(0);
        let a_pin = plan.roles.iter().position(|r| *r == "a").unwrap_or(0);
        let rf = plan.roles.iter().position(|r| *r == "ref");
        if let Some(r) = rf {
            p.insert("zka".into(), sig3(zka));
            ("vref", Some("shunt"), vec![k, a_pin, r])
        } else {
            // two-pin shunt: the series symbol across cathode and anode clamps like the shunt
            p.insert("rout".into(), sig3(zka));
            ("vref", None, vec![k, a_pin])
        }
    } else {
        p.insert("rout".into(), sig3(zka));
        ("vref", None, vec![0, 1])
    };
    // engine check: the dynamic resistance at the same two supply points (only where the fit is a linear one)
    let vs: Vec<f64> = vec![v0, v1];
    let mut worst = 0.0f64;
    let mut parts: Vec<String> = vec![];
    let mut bump = |name: &str, err: f64, lim: f64, text: String| {
        let r = err / lim;
        if r > worst {
            worst = r;
        }
        parts.push(format!("{name} {text} ({:.1} % of limit)", r * 100.0));
    };
    // output at the top point and the regulation (dynamic resistance) from two points
    let mut e_pts: Vec<(f64, f64)> = vec![];
    for x in &vs {
        let mut els = vec![
            El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(*x) },
            El::R { name: "RS".into(), a: "vin".into(), b: "vout".into(), r: RS_SHUNT },
        ];
        els.extend(nc.clone());
        els.push(El::Dut { nodes: nodes.clone() });
        let b = Bench { name: "shunt op".into(), els, ana: Ana::Dc { src: "VIN".into(), start: *x, stop: *x, step: 1.0 }, reltol: 1e-4 };
        let _ = b;
    }
    // the engine's own two-point check on the same supply sweep
    let bench = mk(vend);
    let ep = engine_plot(&bench, ty, variant, &p, &map);
    match ep {
        Ok(plot) => {
            let epts = dc_points(&plot, 1.0, 1.0);
            let exs: Vec<f64> = epts.iter().map(|q| q.0).collect();
            let eys: Vec<f64> = epts.iter().map(|q| q.1).collect();
            let (ea, eb) = (at(&exs, &eys, v0).unwrap_or(0.0), at(&exs, &eys, v1).unwrap_or(0.0));
            bump("output", (eb - b).abs() / b, LIM_VOUT, format!("{eb:.4} V vs {b:.4} V"));
            let eia = (v0 - ea) / RS_SHUNT;
            let eib = (v1 - eb) / RS_SHUNT;
            let ze = if eib > eia + 1e-9 { (eb - ea) / (eib - eia) } else { f64::INFINITY };
            bump("regulation", ((ze - zka) / zka).abs(), 1.0, format!("dynamic resistance {} vs {}", eng3(ze), eng3(zka)));
            e_pts.push((v0, ea));
            e_pts.push((v1, eb));
        }
        Err(e) => {
            *why = Some(format!("reference-shunt: the fitted block did not run: {e}"));
            return Ok(None);
        }
    }
    let _ = e_pts;
    if !worst.is_finite() {
        worst = 9.0;
    }
    let mut pjson = Map::new();
    for (k, v) in &p {
        pjson.insert(k.clone(), json!(v));
    }
    let mut t = HowText::new("Fitted to the vendor model.");
    t.figure(format!("Output {:.3} V", vnom));
    t.figure(format!("dynamic resistance {} ohm", eng3(zka).trim()));
    // the shunt block's own defaults, which the measurement does not set: named, never silent
    t.assumed("minimum cathode voltage 1 V");
    t.assumed("minimum cathode current 10 uA");
    t.not_modelled("temperature drift");
    t.not_modelled("output noise");
    for p in open_pins(&plan.nodes(), pins) {
        t.not_modelled(p);
    }
    let detail = format!(
        "Shunt reference on the vref block. Measured on the vendor model on a supply sweep through 2.2 kOhm: output {:.4} V, dynamic resistance {} ohm; worst error {:.1} % of its limit ({}). Full figures: {}",
        vnom,
        eng3(zka).trim(),
        worst * 100.0,
        parts.join("; "),
        full_text(&t)
    );
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "regulator".into(),
        equiv: Some(json!({ "type": ty, "variant": variant, "p": pjson, "pins": map })),
        err: sig3(worst.max(1e-9)),
        max: sig3(worst.max(1e-9)),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: worst > 1.0 + 1e-9,
        how: t.how(),
        detail,
        ..Default::default()
    }))
}

/// A reference: series -> `reg` kind `ref`; shunt -> `vref`.
fn fit_reference(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let Some(plan) = reference_roles(rig, job, pins, why)? else { return Ok(None) };
    if plan.shunt {
        fit_reference_shunt(job, rig, pins, &plan, why)
    } else {
        fit_reference_series(job, rig, pins, &plan, why)
    }
}

// ------------------------------------------------------------------------------------------------------ family

/// The linear regulator and reference family (`bspice models equiv --family multi`, `models generic`).
pub struct RegulatorFamily;

impl Family for RegulatorFamily {
    fn name(&self) -> &'static str {
        "regulator"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        if !(3..=64).contains(&pins.len()) {
            return false;
        }
        match job.kind.as_str() {
            "reference" => true,
            // switching regulators and controllers belong to the switching-regulator family, not here
            "regulator" => !ic::switching_pins(pins) && !ic::switching_part(&job.mpn, &job.mpn, pins),
            _ => false,
        }
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        // The regulator benches sweep a transistor-level vendor model a few hundred times: a bench that takes a few
        // seconds on an idle machine passes the multi-pin worker's 10 s bench limit on a loaded one, and a bench
        // timeout is fatal for the worker (the part would lose even the N-port fallback). Give the benches 60 s; the
        // caller's job timeout still bounds the whole part, and a model that cannot finish a bench in 60 s (LT1584's
        // 40 V line sweep) is not fitted and falls back through the driver's N-port retry.
        rig.timeout = rig.timeout.max(Duration::from_secs(60));
        if job.kind == "reference" {
            fit_reference(job, rig, pins, why)
        } else {
            fit_regulator(job, rig, pins, why)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limits_are_the_module_limits() {
        assert_eq!((LIM_VOUT, LIM_VDO, LIM_ILIM, LIM_REG, LIM_PSRR_DB, LIM_IQ), (0.01, 0.15, 0.15, 0.002, 3.0, 0.25));
    }

    #[test]
    fn psrr_model_is_the_high_pass_and_fits_both_shapes() {
        // flat 60 dB: a corner below 100 Hz and psrr_db 60 dB
        let flat = [Some(60.0), Some(60.0), Some(60.0)];
        let (db, fc, err) = fit_psrr(&flat, 0.0, 1.0).expect("flat fit");
        assert!(err < 0.5, "flat: {db} dB at {fc} Hz, err {err}");
        assert!((db - 60.0).abs() < 0.5 && fc < 5.0, "{db} {fc}");
        // 20 dB per decade (74.6 / 54.6 / 35.2 dB): a corner far above 10 kHz
        let slope = [Some(74.6), Some(54.6), Some(35.2)];
        let (db_s, fc_s, err_s) = fit_psrr(&slope, 0.0, 1.0).expect("slope fit");
        assert!(err_s < 1.0, "slope: {db_s} dB at {fc_s} Hz, err {err_s}");
        assert!(fc_s > 1e4, "{fc_s}");
        // a part whose output is 5 V and whose reference is 1.25 V (gain 4): the same flat output curve needs 12 dB less
        // PSRR in the target-referred parameter (no floor)
        let (db4, _fc4, err4) = fit_psrr(&flat, 0.0, 4.0).expect("gain fit");
        assert!(err4 < 0.5, "gain fit: {db4} dB, err {err4}");
        assert!((db4 - (db + 20.0 * 4.0f64.log10())).abs() < 1.5, "{db4} vs {db}");
        // the line-regulation floor belongs to the output: at low frequency the model's feedthrough is the floor itself,
        // not the floor times the divider gain
        let h_low = 10f64.powf(-psrr_model(80.0, 1e6, 1.0, 2e-4, 4.0) / 20.0);
        assert!((h_low - 2e-4).abs() < 1e-6, "floor {h_low}");
        // a floor above the smallest measured feedthrough limits the fit: the model can never reject better than the
        // floor, so the slope below a 2e-4 output floor (1.86e-4 at 100 Hz) stays over the 3 dB limit by 4.5 dB
        let (db5, _, err5) = fit_psrr(&slope, 2e-4, 4.0).expect("floored fit");
        assert!(db5 == 0.0 && err5 > 1.0 && err5 < 6.0, "floored: {db5} dB, err {err5}");
        // the old default corner reproduces the documented high-pass exactly (no floor, gain 1)
        let want = psrr_model(60.0, PSRR_FC0, 100.0, 0.0, 1.0);
        let tau = 1e-3;
        let wt = 2.0 * std::f64::consts::PI * 100.0 * tau;
        let doc = 60.0 - 20.0 * (wt / (1.0 + wt * wt).sqrt()).log10();
        assert!((want - doc).abs() < 1e-6, "{want} vs {doc}");
    }

    #[test]
    fn three_pin_orders_put_the_roles_on_the_pins() {
        let n = tri_nodes([2, 0, 1], false);
        assert_eq!(n, vec!["vout", "0", "vin"]);
        let d = tri_nodes([0, 2, 1], true);
        assert_eq!(d, vec!["vin", "adjs", "vout"]);
        // the follower dropout of a sweep and the least-squares line through three points
        let pts = vec![(1.0, 0.0, 0.0), (2.0, 0.91, 0.0), (3.0, 1.91, 0.0), (4.0, 2.91, 0.0), (5.0, 3.91, 0.0), (6.0, 4.91, 0.0), (7.0, 5.0, 0.0), (8.0, 5.0, 0.0), (9.0, 5.0, 0.0), (10.0, 5.0, 0.0)];
        let d = vdo_follower(&pts, 5.0).expect("follower");
        assert!((d - 1.09).abs() < 0.01, "{d}");
        let (a, b) = fit_ab(&[(1.0, 2.0), (2.0, 3.0), (3.0, 4.0)]);
        assert!((a - 1.0).abs() < 1e-9 && (b - 1.0).abs() < 1e-9, "{a} {b}");
    }

    #[test]
    fn role_tables_read_the_usual_pin_sets() {
        let n = |s: &str| s.split_whitespace().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(roles_from_names(&n("GND IN EN NR OUT"), Class::Regulator).is_some());
        assert!(roles_from_names(&n("IN ADJ OUT"), Class::Regulator).is_some());
        assert_eq!(roles_from_names(&n("1 2 3"), Class::Regulator), None);
        assert!(roles_from_names(&n("k a ref"), Class::Reference).is_some());
        let r = roles_from_names(&n("IN OUT GND"), Class::Regulator).unwrap();
        assert_eq!(r, vec!["in", "out", "gnd"]);
        // the LT3015 symbol names and the LT1175's gaps: three roles, a current-limit and a soft-start pin stay `x`
        assert_eq!(roles_from_names(&n("_SHDN IN GND OUT ADJ"), Class::Regulator), Some(vec!["en", "in", "gnd", "out", "adj"]));
        assert_eq!(roles_from_names(&n("Vin Ilim2 Output Sense GND _SHDN Ilim4"), Class::Regulator), Some(vec!["in", "x", "out", "sense", "gnd", "en", "x"]));
    }

    /// A tiny model file with the given lines and an `EquivJob` whose `.subckt` is at `line` (1-based).
    fn job_at(tag: &str, text: &str, line: usize, _pins: &[String]) -> EquivJob {
        let path = std::env::temp_dir().join(format!("reg_rows_{tag}_{}.lib", std::process::id()));
        std::fs::write(&path, text).unwrap();
        EquivJob { id: tag.into(), mpn: tag.into(), kind: "regulator".into(), path, line, native_only: false, mode: "multi".into() }
    }

    #[test]
    fn connections_rows_and_name_rows_give_the_pin_order() {
        let pins: Vec<String> = ["8", "1", "19"].iter().map(|s| s.to_string()).collect();
        // the row above the `.subckt` line (LM337-1)
        let j = job_at("above", "*LM337 negative voltage regulator\n*Connections Input Adj. Output\n.SUBCKT LM337-1 8 1 19\nQ1 1 2 3 0 NPN\n", 3, &pins);
        assert_eq!(roles_from_comments(&j, &pins, Class::Regulator), Some(vec!["in", "adj", "out"]));
        // the row right below the `.subckt` line (LM317-MOT2, LM337K)
        let j = job_at("below", "*LM337 negative voltage regulator\n.SUBCKT LM337K 8 1 19\n*Connections  Input  Adj. Output\nQ1 1 2 3 0 NPN\n", 2, &pins);
        assert_eq!(roles_from_comments(&j, &pins, Class::Regulator), Some(vec!["in", "adj", "out"]));
        // the LT108x row of names, without the word "pin order"
        let p3: Vec<String> = ["1", "2", "3"].iter().map(|s| s.to_string()).collect();
        let j = job_at("ccm", "*CCM     Fri May 15 11:42:15 1998\n*\n*                  ADJ OUT IN\n.SUBCKT LT1084     1   2   3\n* power section\n", 4, &p3);
        assert_eq!(roles_from_comments(&j, &p3, Class::Regulator), Some(vec!["adj", "out", "in"]));
        // a description is not a pin row
        assert_eq!(name_row_roles(&["*LM317 voltage regulator".to_string()], 3, Class::Regulator), None);
    }

    #[test]
    fn dropout_slope_needs_a_real_current_point() {
        // 500 ohm (10.07 mA) and 10 mA: a 1 mV difference is not a slope
        let low = [(0.01007, 0.660), (0.01, 0.668)];
        let (a, b) = vdo_ab(&low, 2.1);
        assert!(b == 0.0 && (a - 0.664).abs() < 1e-6, "{a} {b}");
        // with the half-limit point the slope is the pass element's resistance
        let all = [(0.01007, 0.799), (0.01, 0.806), (0.5, 1.02)];
        let (a, b) = vdo_ab(&all, 1.0);
        assert!((b - 0.43).abs() < 0.02 && (a - 0.80).abs() < 0.01, "{a} {b}");
        // the correction moves the offset when there is no high point (a missing drop_hi bench)
        let (a, b) = vdo_fix(&[(0.01007, -0.020), (0.01, -0.020)], 0.664, 0.0);
        assert!(b == 0.0 && (a - 0.644).abs() < 1e-6, "{a} {b}");
    }

    #[test]
    fn benches_keep_headroom_and_cut_the_dropout_sweep() {
        // a 5 V, 9.6 A part: 5 V of headroom at the load bench, so its 3.9 V dropout at the limit is not the limit
        assert!((load_vin(5.0662, 8.07, 40.0) - 10.0662).abs() < 1e-6);
        assert!((load_vin(5.0, 8.0, 18.0) - 10.0).abs() < 1e-6);
        assert!((load_vin(24.0, 27.0, 40.0) - 29.0).abs() < 1e-6);
        // the dropout benches stop at the nominal input plus 4 V, not at 40 V
        assert!((drop_vmax(8.03, 40.0) - 12.03).abs() < 1e-6);
        assert!((drop_vmax(30.0, 40.0) - 34.0).abs() < 1e-6);
        // a 40 V sweep is 301 points, a 16 V one 321
        assert!((sweep_step(40.0) - 40.0 / 300.0).abs() < 1e-9);
        assert_eq!(sweep_step(18.0), 0.06);
        assert_eq!(sweep_step(15.0), 0.05);
    }

    #[test]
    fn nodes_wire_every_supply_ground_and_sense_pin() {
        let plan = Plan { roles: vec!["adj", "sense", "out", "in", "in"], ty: "ldo", variant: Some("adj3"), map: vec![0, 2, 3], neg: false, divider: true, en: None, nc: None };
        assert_eq!(plan.nodes(), vec!["adj", "vout", "vout", "vin", "vin"]);
        let fixed = Plan { roles: vec!["in", "gnd", "gnd", "out", "x"], ty: "ldo", variant: Some("fixed3"), map: vec![0, 1, 3], neg: false, divider: false, en: None, nc: None };
        assert_eq!(fixed.nodes(), vec!["vin", "0", "0", "vout", "nc4"]);
    }

    /// User text of the family: the short sentence follows the live-view rule, keeps at most five figures and names the
    /// assumed and unmodelled items; the long form carries the bench rows, the residuals and the no-load condition.
    #[test]
    fn user_text_is_short_and_the_detail_keeps_the_rows() {
        let pins: Vec<String> = ["GND", "IN", "EN", "FB", "OUT"].iter().map(|s| s.to_string()).collect();
        let plan = Plan { roles: vec!["gnd", "in", "en", "adj", "out"], ty: "ldo", variant: Some("adj5"), map: vec![0, 1, 2, 3, 4], neg: false, divider: true, en: Some(2), nc: None };
        let m = RegMeas {
            vnom: 1.6017, vin_nom: 5.6, v_nom: 1.6017, iin_nom: 0.00485, iout_nom: 0.00320,
            vdo_b: 0.28, vdo_lo: 0.280, vdo_hi: 0.283, i_hi: 0.125, ilim: Some(0.25),
            psrr: [Some(64.5), Some(54.2), Some(34.8)],
            load: vec![(0.0, 1.6017, 0.00165), (0.1, 1.59, 0.10165)],
            ..Default::default()
        };
        let mut params = BTreeMap::new();
        params.insert("vref".to_string(), 1.201);
        params.insert("vdo".to_string(), 0.283);
        params.insert("ilim".to_string(), 0.25);
        let (how, detail) = regulator_text("adjustable LDO with enable (ADJ referred to ground)", &plan, &m, &pins, &params, 1.193, "output 1.58 V vs 1.58 V (1.5 % of limit); regulation line 19.9 mV vs 19.9 mV, load 0.0 mV vs 3.8 mV (119.3 % of limit)");
        assert!(how_problems(&how).is_empty(), "{how}: {:?}", how_problems(&how));
        assert!(how.starts_with("Fitted to the vendor model."), "{how}");
        assert!(how.contains("Reference 1.201 V"), "{how}");
        // the ground current is the no-load row without the 240/720 divider current (1.6017 V / 960 ohm = 1.67 mA):
        // the model's ground current here is ~0, not the 1.65 mA the line bench would report
        assert!(how.contains("ground current 0 A"), "{how}");
        assert!(how.contains("Not modelled: soft start, output noise, thermal shutdown."), "{how}");
        assert!(detail.contains("load 0.0 mV vs 3.8 mV (119.3 % of limit)"), "{detail}");
        assert!(detail.contains("no-load ground current 0 A"), "{detail}");
        assert!(detail.contains("240/720 divider current is not counted"), "{detail}");
        // a fixed part: the no-load row is the input current at zero load
        let plan = Plan { roles: vec!["in", "gnd", "out"], ty: "ldo", variant: Some("neg3"), map: vec![1, 0, 2], neg: true, divider: false, en: None, nc: None };
        let m = RegMeas {
            vnom: 5.01, vin_nom: 10.0, v_nom: 5.01, iin_nom: 0.0188, iout_nom: 0.0100,
            vdo_b: 1.11, vdo_lo: 1.10, vdo_hi: 1.14, i_hi: 0.5, ilim: Some(1.9),
            psrr: [Some(60.0), Some(50.0), Some(40.0)],
            load: vec![(0.0, 5.02, 0.0086), (0.1, 5.01, 0.1086)],
            ..Default::default()
        };
        let pins: Vec<String> = ["1", "2", "3"].iter().map(|s| s.to_string()).collect();
        let mut params = BTreeMap::new();
        params.insert("vset".to_string(), 5.01);
        params.insert("ilim".to_string(), 1.9);
        params.insert("vdo".to_string(), 1.14);
        let (how, detail) = regulator_text("negative fixed LDO", &plan, &m, &pins, &params, 0.045, "output 5.01 V vs 5.01 V (0.2 % of limit)");
        assert!(how_problems(&how).is_empty(), "{how}: {:?}", how_problems(&how));
        assert!(how.contains("Output -5.01 V"), "{how}");
        assert!(how.contains("ground current 8.60 mA"), "{how}");
        assert!(detail.contains("output -5.0100 V"), "{detail}");
        assert!(!detail.contains("divider current is not counted"), "{detail}");
        // an unreached current limit is an assumed engine figure, never a measured key figure
        let m2 = RegMeas { ilim: None, ..m.clone() };
        let mut p2 = params.clone();
        p2.insert("ilim".to_string(), 20.0);
        let (how2, detail2) = regulator_text("negative fixed LDO", &plan, &m2, &pins, &p2, 0.1, "output 5.01 V vs 5.01 V (0.2 % of limit)");
        assert!(how2.contains("Assumed: current limit 20 A."), "{how2}");
        assert!(!how2.contains("current limit 20 A,"), "an assumed figure is not a measured key figure: {how2}");
        assert!(detail2.contains("current limit not reached in the sweep, assumed 20 A"), "{detail2}");
        assert!(how_problems(&how2).is_empty(), "{how2}: {:?}", how_problems(&how2));
    }

    #[test]
    fn the_user_text_helper_keeps_the_rule() {
        let mut t = HowText::new("Fitted to the vendor model.");
        for f in ["Output 1.2 V", "dropout 0.3 V", "current limit 0.5 A", "ground current 1 uA", "PSRR 60 dB", "enable 1.2 V"] {
            t.figure(f);
        }
        t.assumed("current limit 20 A");
        t.not_modelled("soft start");
        let how = t.how();
        assert!(how.chars().count() <= 240, "{how}");
        assert!(how_problems(&how).is_empty(), "{how}: {:?}", how_problems(&how));
        // only the first five figures, then the assumed and not-modelled sentences
        assert!(how.contains("Output 1.2 V") && how.contains("PSRR 60 dB") && !how.contains("enable 1.2 V"), "{how}");
        assert!(how.contains("Assumed: current limit 20 A."), "{how}");
        assert!(how.contains("Not modelled: soft start."), "{how}");
        // the long form keeps the sixth figure and everything else
        assert!(full_text(&t).contains("enable 1.2 V"), "{}", full_text(&t));
        // a very long figure list still stays within 240 characters (whole trailing items are dropped)
        let mut t = HowText::new("Fitted to the vendor model.");
        for k in 0..30 {
            t.figure(format!("figure number {k} with a long description"));
        }
        t.not_modelled("something long that does not fit");
        let how = t.how();
        assert!(how.chars().count() <= 240, "{}: {}", how.chars().count(), how);
        assert!(how_problems(&how).is_empty(), "{how}: {:?}", how_problems(&how));
        // the rule checker catches what the owner asked to keep out of the live view
        assert!(how_problems("The block residual is 0.5; see facts.md (vdo parameter)").len() >= 5);
        assert!(how_problems("Uses the default value").iter().any(|p| p.contains("default")));
        assert!(how_problems("Fitted. Current limit 1 A; dropout 0.2 V.").iter().any(|p| p.contains(';')));
        assert!(how_problems("Output 5 V (typical)").iter().any(|p| p.contains("bracket")));
    }

    #[test]
    fn no_load_ground_current_is_the_zero_load_row_without_the_divider() {
        // a fixed part: the zero-load input current is the ground current
        let m = RegMeas { load: vec![(0.0, 5.0, 0.0086), (0.1, 4.99, 0.1086)], ..Default::default() };
        assert!((no_load_ground(&m, false).unwrap() - 0.0086).abs() < 1e-9);
        // an adjustable part: the 240/720 divider carries v/960 through the output and is not the device's current
        let m = RegMeas { load: vec![(0.0, 1.6, 1.6 / 960.0), (0.1, 1.59, 0.10167)], ..Default::default() };
        assert!(no_load_ground(&m, true).unwrap() < 1e-9);
        // no zero point in the sweep: the caller falls back to the line bench
        let m = RegMeas { load: vec![(0.05, 5.0, 0.1086)], ..Default::default() };
        assert!(no_load_ground(&m, false).is_none());
    }

    /// A part that both the regulator block and the vendor's own network fit runs as the network, which is exact.
    #[test]
    fn the_exact_network_is_taken_before_a_fitted_block() {
        bs_ngspice::require_ngspice!();
        // the node is not called GND: ngspice ties that name to ground in the raw text
        let text = ".subckt REGX IN COM OUT\nR1 IN B 220\nD1 COM B DZ\nQ1 IN B OUT QN\nR2 OUT COM 1k\n.model DZ D(IS=1e-14 BV=5.6)\n.model QN NPN(IS=1e-13 BF=200)\n.ends\n";
        let pins: Vec<String> = ["IN", "GND", "OUT"].iter().map(|s| s.to_string()).collect();
        let job = job_at("exact", text, 1, &pins);
        let mut lib = crate::parse::Library::with_search(vec![]);
        lib.load_file(&job.path);
        let def = lib.at_line(lib.file_index(&job.path).unwrap(), 1).unwrap();
        let deck = crate::deck::closure_full(&mut lib, def);
        let mut rig = PinRig { deck: &deck, mode: crate::ng::Mode::Native, model: "REGX".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(25), dead: false, params: vec![], gentle: false };
        let mut why = None;
        let block = RegulatorFamily.fit(&job, &mut rig, &pins, &mut why).unwrap_or_else(|f| panic!("{}", f.message)).unwrap_or_else(|| panic!("{why:?}"));
        assert!(super::super::within(&block) && block.family == "regulator", "{} {}", block.family, block.how);
        let t = super::super::try_families(&job, &mut rig, &pins, &[]).unwrap_or_else(|f| panic!("{}", f.message));
        let o = t.chosen.expect("a fit");
        assert_eq!(o.family, "network", "{}", o.how);
        assert!(o.err < block.err, "{} {}", o.err, block.err);
    }
}
