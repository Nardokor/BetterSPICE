//! Digital ICs on the shared logic building blocks (DEVICES_EXT 0.3, 0.5):
//! `gate` (single gates, optional supply pins) and `logic` (74xx / 4000
//! packages in package pin order).
//!
//! - din: level from the pin voltage against the family threshold (mid
//!   snap, or Schmitt with 0.15 Vcc hysteresis) relative to the chip's own
//!   GND pin; 3.5 pF to GND; ESD clamps to VCC / GND unless the family is
//!   tolerant. Level changes are located as events.
//! - dout: push-pull from the chip's own VCC / GND pins (rout_h / rout_l,
//!   edge tr, after tpd), so output current is drawn from the supply pins
//!   and KCL holds; open drain has no high side; tri-state = both off.
//! - supply: icc between VCC and GND; below the family minimum every
//!   output is released and W_SUPPLY is reported.

use crate::math::CrMath as _;
use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, Edge, G2};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};

// ------------------------------------------------------------- pin tables

struct Pkg {
    pins: &'static [&'static str],
    ins: &'static [&'static str],
    outs: &'static [&'static str],
}

const Q2: &[&str] = &["1A", "1B", "1Y", "2A", "2B", "2Y", "GND", "3Y", "3A", "3B", "4Y", "4A", "4B", "VCC"];
const Q2_IN: &[&str] = &["1A", "1B", "2A", "2B", "3A", "3B", "4A", "4B"];
const Q_OUT: &[&str] = &["1Y", "2Y", "3Y", "4Y"];
const Q02: &[&str] = &["1Y", "1A", "1B", "2Y", "2A", "2B", "GND", "3A", "3B", "3Y", "4A", "4B", "4Y", "VCC"];
const HEX: &[&str] = &["1A", "1Y", "2A", "2Y", "3A", "3Y", "GND", "4Y", "4A", "5Y", "5A", "6Y", "6A", "VCC"];
const HEX_IN: &[&str] = &["1A", "2A", "3A", "4A", "5A", "6A"];
const HEX_OUT: &[&str] = &["1Y", "2Y", "3Y", "4Y", "5Y", "6Y"];
const P125: &[&str] = &["1nOE", "1A", "1Y", "2nOE", "2A", "2Y", "GND", "3Y", "3A", "3nOE", "4Y", "4A", "4nOE", "VCC"];
const P125_IN: &[&str] = &["1nOE", "1A", "2nOE", "2A", "3nOE", "3A", "4nOE", "4A"];
const P74: &[&str] = &["1nCLR", "1D", "1CLK", "1nPRE", "1Q", "1nQ", "GND", "2nQ", "2Q", "2nPRE", "2CLK", "2D", "2nCLR", "VCC"];
const P74_IN: &[&str] = &["1nCLR", "1D", "1CLK", "1nPRE", "2nCLR", "2D", "2CLK", "2nPRE"];
const P74_OUT: &[&str] = &["1Q", "1nQ", "2Q", "2nQ"];
const P138: &[&str] = &["A", "B", "C", "nG2A", "nG2B", "G1", "nY7", "GND", "nY6", "nY5", "nY4", "nY3", "nY2", "nY1", "nY0", "VCC"];
const P138_IN: &[&str] = &["A", "B", "C", "nG2A", "nG2B", "G1"];
const P138_OUT: &[&str] = &["nY0", "nY1", "nY2", "nY3", "nY4", "nY5", "nY6", "nY7"];
const P151: &[&str] = &["D3", "D2", "D1", "D0", "Y", "nW", "nG", "GND", "C", "B", "A", "D7", "D6", "D5", "D4", "VCC"];
const P151_IN: &[&str] = &["D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "A", "B", "C", "nG"];
const P151_OUT: &[&str] = &["Y", "nW"];
const P157: &[&str] = &["S", "1A", "1B", "1Y", "2A", "2B", "2Y", "GND", "3Y", "3B", "3A", "4Y", "4B", "4A", "nG", "VCC"];
const P157_IN: &[&str] = &["S", "1A", "1B", "2A", "2B", "3A", "3B", "4A", "4B", "nG"];
const P161: &[&str] = &["nCLR", "CLK", "A", "B", "C", "D", "ENP", "GND", "nLOAD", "ENT", "QD", "QC", "QB", "QA", "RCO", "VCC"];
const P161_IN: &[&str] = &["nCLR", "CLK", "A", "B", "C", "D", "ENP", "nLOAD", "ENT"];
const P161_OUT: &[&str] = &["QA", "QB", "QC", "QD", "RCO"];
const P164: &[&str] = &["A", "B", "QA", "QB", "QC", "QD", "GND", "CLK", "nCLR", "QE", "QF", "QG", "QH", "VCC"];
const P164_IN: &[&str] = &["A", "B", "CLK", "nCLR"];
const QAH: &[&str] = &["QA", "QB", "QC", "QD", "QE", "QF", "QG", "QH"];
const P165: &[&str] = &["SH_nLD", "CLK", "E", "F", "G", "H", "nQH", "GND", "QH", "SER", "A", "B", "C", "D", "CLK_INH", "VCC"];
const P165_IN: &[&str] = &["SH_nLD", "CLK", "A", "B", "C", "D", "E", "F", "G", "H", "SER", "CLK_INH"];
const P165_OUT: &[&str] = &["QH", "nQH"];
const P244: &[&str] = &["1nOE", "1A1", "2Y4", "1A2", "2Y3", "1A3", "2Y2", "1A4", "2Y1", "GND", "2A1", "1Y4", "2A2", "1Y3", "2A3", "1Y2", "2A4", "1Y1", "2nOE", "VCC"];
const P244_IN: &[&str] = &["1nOE", "1A1", "1A2", "1A3", "1A4", "2nOE", "2A1", "2A2", "2A3", "2A4"];
const P244_OUT: &[&str] = &["1Y1", "1Y2", "1Y3", "1Y4", "2Y1", "2Y2", "2Y3", "2Y4"];
const P245: &[&str] = &["DIR", "A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "GND", "B8", "B7", "B6", "B5", "B4", "B3", "B2", "B1", "nOE", "VCC"];
const P245_IN: &[&str] = &["DIR", "nOE", "A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8"];
const P245_OUT: &[&str] = &["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8", "B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8"];
const P573: &[&str] = &["nOE", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "GND", "LE", "Q8", "Q7", "Q6", "Q5", "Q4", "Q3", "Q2", "Q1", "VCC"];
const P573_IN: &[&str] = &["nOE", "LE", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8"];
const P574: &[&str] = &["nOE", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "GND", "CLK", "Q8", "Q7", "Q6", "Q5", "Q4", "Q3", "Q2", "Q1", "VCC"];
const P574_IN: &[&str] = &["nOE", "CLK", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8"];
const Q18: &[&str] = &["Q1", "Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "Q8"];
const P595: &[&str] = &["QB", "QC", "QD", "QE", "QF", "QG", "QH", "GND", "QH'", "nSRCLR", "SRCLK", "RCLK", "nOE", "SER", "QA", "VCC"];
const P595_IN: &[&str] = &["SER", "SRCLK", "RCLK", "nSRCLR", "nOE"];
const P595_OUT: &[&str] = &["QA", "QB", "QC", "QD", "QE", "QF", "QG", "QH", "QH'"];
const P4017: &[&str] = &["Q5", "Q1", "Q0", "Q2", "Q6", "Q7", "Q3", "VSS", "Q8", "Q4", "Q9", "CO", "CLK_INH", "CLK", "RST", "VDD"];
const P4017_IN: &[&str] = &["CLK", "CLK_INH", "RST"];
const P4017_OUT: &[&str] = &["Q0", "Q1", "Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "Q8", "Q9", "CO"];
const P4040: &[&str] = &["Q12", "Q6", "Q5", "Q7", "Q4", "Q3", "Q2", "VSS", "Q1", "CLK", "RST", "Q9", "Q8", "Q10", "Q11", "VDD"];
const P4040_IN: &[&str] = &["CLK", "RST"];
const P4040_OUT: &[&str] = &["Q1", "Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "Q8", "Q9", "Q10", "Q11", "Q12"];
const P4060: &[&str] = &["Q12", "Q13", "Q14", "Q6", "Q5", "Q7", "Q4", "VSS", "PHO", "PHOB", "PHI", "RST", "Q9", "Q8", "Q10", "VDD"];
const P4060_IN: &[&str] = &["PHI", "RST"];
const P4060_OUT: &[&str] = &["PHOB", "PHO", "Q4", "Q5", "Q6", "Q7", "Q8", "Q9", "Q10", "Q12", "Q13", "Q14"];
const P4511: &[&str] = &["B", "C", "nLT", "nBL", "LE", "D", "A", "VSS", "e", "d", "c", "b", "a", "g", "f", "VDD"];
const P4511_IN: &[&str] = &["A", "B", "C", "D", "nLT", "nBL", "LE"];
const P4511_OUT: &[&str] = &["a", "b", "c", "d", "e", "f", "g"];
const P123: &[&str] = &["1nA", "1B", "1nCLR", "1nQ", "2Q", "2CEXT", "2REXT", "GND", "2nA", "2B", "2nCLR", "2nQ", "1Q", "1CEXT", "1REXT", "VCC"];
const P123_IN: &[&str] = &["1nA", "1B", "1nCLR", "2nA", "2B", "2nCLR"];
const P123_OUT: &[&str] = &["1Q", "1nQ", "2Q", "2nQ"];
const P1G2: &[&str] = &["A", "B", "GND", "Y", "VCC"];
const P1G1: &[&str] = &["NC", "A", "GND", "Y", "VCC"];
const P1G125: &[&str] = &["nOE", "A", "GND", "Y", "VCC"];

pub const LOGIC_VARIANTS: &[&str] = &[
    "00", "02", "04", "08", "14", "32", "86", "125", "74", "138", "151", "157", "161", "164", "165", "244", "245", "573", "574", "595", "4017", "4040",
    "4060", "4511", "123", "1g00", "1g04", "1g08", "1g14", "1g32", "1g86", "1g125", "u04",
];

fn pkg(v: &str) -> Option<Pkg> {
    let p = |pins, ins, outs| Some(Pkg { pins, ins, outs });
    match v {
        "00" | "08" | "32" | "86" => p(Q2, Q2_IN, Q_OUT),
        "02" => p(Q02, Q2_IN, Q_OUT),
        "04" | "14" | "u04" => p(HEX, HEX_IN, HEX_OUT),
        "125" => p(P125, P125_IN, Q_OUT),
        "74" => p(P74, P74_IN, P74_OUT),
        "138" => p(P138, P138_IN, P138_OUT),
        "151" => p(P151, P151_IN, P151_OUT),
        "157" => p(P157, P157_IN, Q_OUT),
        "161" => p(P161, P161_IN, P161_OUT),
        "164" => p(P164, P164_IN, QAH),
        "165" => p(P165, P165_IN, P165_OUT),
        "244" => p(P244, P244_IN, P244_OUT),
        "245" => p(P245, P245_IN, P245_OUT),
        "573" => p(P573, P573_IN, Q18),
        "574" => p(P574, P574_IN, Q18),
        "595" => p(P595, P595_IN, P595_OUT),
        "4017" => p(P4017, P4017_IN, P4017_OUT),
        "4040" => p(P4040, P4040_IN, P4040_OUT),
        "4060" => p(P4060, P4060_IN, P4060_OUT),
        "4511" => p(P4511, P4511_IN, P4511_OUT),
        "123" => p(P123, P123_IN, P123_OUT),
        "1g00" | "1g08" | "1g32" | "1g86" => p(P1G2, &["A", "B"], &["Y"]),
        "1g04" | "1g14" => p(P1G1, &["A"], &["Y"]),
        "1g125" => p(P1G125, &["nOE", "A"], &["Y"]),
        _ => None,
    }
}

// gate type: variants and pins
pub const GATE_BASE: &[&str] = &[
    "and2", "and3", "and4", "and8", "nand2", "nand3", "nand4", "nand8", "or2", "or3", "or4", "or8", "nor2", "nor3", "nor4", "nor8", "xor2", "xnor2", "buf",
    "inv", "buf_st", "inv_st", "tri_buf", "tri_inv",
];
const G_IN: &[&str] = &["in1", "in2", "in3", "in4", "in5", "in6", "in7", "in8"];

fn gate_split(v: &str) -> Option<(&str, bool)> {
    let (b, p) = match v.strip_suffix("_p") {
        Some(b) => (b, true),
        None => (v, false),
    };
    GATE_BASE.contains(&b).then_some((b, p))
}

// ------------------------------------------------------- sequential units
//
// Single flip-flops and latches for the live view of vendor subcircuits (`bspice models equiv`); they are `gate`
// variants but not in `GATE_BASE` (no library symbol): the equivalent record names them.
//
// Variant grammar: `<base>[_s][_r][_oe][_nq][_p]`.
//   base: `ff_d` (pins d clk), `ff_jk` (j k clk), `latch_d` (d en)
//   `_s` / `_r`: asynchronous set / reset pin (`set`, `rst`, active high unless `slow` = 1)
//   `_oe`: active-low output enable pin `oe` (outputs released while it is high)
//   `_nq`: no complementary output (pins q only, else q qn)
//   `_p`: VCC / GND pins last (the outputs are powered from them)
// Parameters: `neg` = 1 clocks on the falling edge (latch: transparent while en is low), `slow` = 1 set / reset are
// active low, `jinv` / `kinv` = 1 invert J / K (JBAR / KBAR pins), plus the usual `vcc`, `tpd`, `family`.
// When set and reset are both active both outputs are high (7474, 7476, CD4027) and the stored bit is kept.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeqKind {
    D,
    Jk,
    Latch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeqSpec {
    pub kind: SeqKind,
    /// J (and K) inputs of a JK flip-flop: 1 to 3, ANDed
    pub nj: u8,
    pub set: bool,
    pub rst: bool,
    pub oe: bool,
    pub nq: bool,
}

/// Parse a sequential variant: (spec, has supply pins).
pub fn seq_parse(v: &str) -> Option<(SeqSpec, bool)> {
    let (v, p) = match v.strip_suffix("_p") {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (v, nq) = match v.strip_suffix("_nq") {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (v, oe) = match v.strip_suffix("_oe") {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (v, rst) = match v.strip_suffix("_r") {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (v, set) = match v.strip_suffix("_s") {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (kind, nj) = match v {
        "ff_d" => (SeqKind::D, 1),
        "ff_jk" => (SeqKind::Jk, 1),
        "ff_jk2" => (SeqKind::Jk, 2),
        "ff_jk3" => (SeqKind::Jk, 3),
        "latch_d" => (SeqKind::Latch, 1),
        _ => return None,
    };
    Some((SeqSpec { kind, nj, set, rst, oe, nq }, p))
}

/// Pin names of a sequential variant (leaked once per variant string: there are few).
fn seq_pins(v: &str) -> Option<&'static [&'static str]> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static [&'static str]>>> = OnceLock::new();
    let (s, sup) = seq_parse(v)?;
    let mut c = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    if let Some(p) = c.get(v) {
        return Some(p);
    }
    let mut names: Vec<&'static str> = match s.kind {
        SeqKind::D => vec!["d", "clk"],
        SeqKind::Jk => match s.nj {
            1 => vec!["j", "k", "clk"],
            2 => vec!["j", "j2", "k", "k2", "clk"],
            _ => vec!["j", "j2", "j3", "k", "k2", "k3", "clk"],
        },
        SeqKind::Latch => vec!["d", "en"],
    };
    if s.set {
        names.push("set");
    }
    if s.rst {
        names.push("rst");
    }
    if s.oe {
        names.push("oe");
    }
    names.push("q");
    if !s.nq {
        names.push("qn");
    }
    if sup {
        names.extend(["VCC", "GND"]);
    }
    let leaked: &'static [&'static str] = Box::leak(names.into_boxed_slice());
    c.insert(v.to_string(), leaked);
    Some(leaked)
}

// ------------------------------------------------------- truth-table units
//
// Combinational lookup unit for the live view of vendor subcircuits (`bspice models equiv`): a `gate` variant without a
// library symbol. `lut<NI>x<NO>[_p]`, pins `in1 .. in<NI>`, `out1 .. out<NO>`, then `VCC`, `GND` with `_p`. The table is the
// string parameter `tt`: hex digits, entry `e` (bit k of `e` = input k+1) holds output `o` at bit `e * NO + o` of the
// string (digit c carries bits 4c .. 4c+3, least significant first). The optional string `zt` has the same layout:
// a 1 releases that output (high impedance) for that input pattern. Without `tt` every output is low.
//
// Timing: `family` gives the thresholds, the output drive and the edge time `tr`; `tpd` is the delay to the start of
// the output edge and `tr` overrides the family's edge time (the truth-table fit writes both from the measured
// edges, so the 50 % crossing of `tpd + edge` matches the vendor model's measured delay and its 10-90 % edge time).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LutSpec {
    pub ni: u32,
    pub no: u32,
}

/// Parse a lookup variant: (spec, has supply pins).
pub fn lut_parse(v: &str) -> Option<(LutSpec, bool)> {
    let (v, p) = match v.strip_suffix("_p") {
        Some(b) => (b, true),
        None => (v, false),
    };
    let (a, b) = v.strip_prefix("lut")?.split_once('x')?;
    let (ni, no): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
    ((1..=12).contains(&ni) && (1..=32).contains(&no)).then_some((LutSpec { ni, no }, p))
}

fn lut_pins(v: &str) -> Option<&'static [&'static str]> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static [&'static str]>>> = OnceLock::new();
    let (s, p) = lut_parse(v)?;
    let mut c = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    if let Some(x) = c.get(v) {
        return Some(x);
    }
    let mut names: Vec<String> = (1..=s.ni).map(|k| format!("in{k}")).chain((1..=s.no).map(|k| format!("out{k}"))).collect();
    if p {
        names.extend(["VCC".to_string(), "GND".to_string()]);
    }
    let leaked: Vec<&'static str> = names.into_iter().map(|n| &*Box::leak(n.into_boxed_str())).collect();
    let leaked: &'static [&'static str] = Box::leak(leaked.into_boxed_slice());
    c.insert(v.to_string(), leaked);
    Some(leaked)
}

/// A hex string as 64-bit words (digit c at bits 4c.. of the string). None when a character is not a hex digit: a
/// typo must not turn into a 0 nibble and rewrite the table silently.
fn hex_words(s: &str) -> Option<Vec<u64>> {
    let mut w = vec![0u64; s.len().div_ceil(16)];
    for (c, ch) in s.bytes().enumerate() {
        let n = (ch as char).to_digit(16)? as u64;
        w[c / 16] |= n << (4 * (c % 16));
    }
    Some(w)
}

/// `tt` / `zt` of a truth-table unit: absent (or an emptied text field) is no table; present but not a hex string is
/// an `E_PARAM` naming the part and the key (one bad digit used to become a 0 nibble, which rewrites the LUT).
fn lut_words(p: &Part, key: &str) -> Result<Vec<u64>, Diag> {
    // read through `Part::str` so the unknown-key check knows this part reads tt / zt
    let text = p.str(key);
    if p.p.get(key).is_some_and(|v| !v.is_null()) && text.is_none() {
        return Err(param_err(
            p,
            key,
            format!("{} ({}): {key} = {} must be a hex string.", p.id, p.kind, p.p[key]),
            format!("Set {} {key} to the truth table as hex digits (0-9, a-f), or delete it.", p.id),
        ));
    }
    let Some(text) = text.filter(|s| !s.trim().is_empty()) else { return Ok(Vec::new()) };
    hex_words(text).ok_or_else(|| {
        param_err(
            p,
            key,
            format!("{} ({}): {key} = {text} is not a hex truth table.", p.id, p.kind),
            format!("Set {} {key} to hex digits 0-9 and a-f, one digit per 4 output bits.", p.id),
        )
    })
}

fn bit_of(w: &[u64], k: usize) -> bool {
    w.get(k / 64).is_some_and(|x| x >> (k % 64) & 1 == 1)
}

// ------------------------------------------------------- counters and shift registers
//
// Counter and shift-register units for the live view of vendor subcircuits (`bspice models equiv`): `gate` variants
// without a library symbol, like the sequential units above.
//
// Counter `cnt<N>[_dn][_ud][_en][_en2][_clr][_ld][_p]`, pins in this order: `clk`, `dn` (second clock: `clk` counts up,
// `dn` counts down, the other clock must be high), `ud` (direction, 1 = up), `en` / `en2` (count enables, both must
// enable), `clr`, `ld` (load), `d0 ..` (load data, with `ld`), `q0 .. q<N-1>`, `VCC`, `GND` (with `_p`).
// Parameters: `neg` = 1 counts on the falling edge, `mod` modulus (default 2^N: 10 = decade), `inv` mask over the control
// pins (bit 0 `ud`, 1 `en`, 2 `en2`, 3 `clr`, 4 `ld`: 1 = the pin is inverted: up when low, enabled when low, ...), `sclr`
// = 1 the clear acts on the clock edge (else asynchronous), `sld` = 1 the load acts on the clock edge (else it holds
// the counter at the data while active).
//
// Shift register `sr<N>[_ser2][_sl][_m2][_en][_clr][_ld][_last][_nq][_p]`, pins: `clk`, `en` (clock inhibit), `ser` (serial
// input, enters stage 0 = q0), `ser2` (ANDed with `ser`), `sl` (serial input of a left shift), `s0` `s1` (mode: 00 hold,
// 01 shift right, 10 shift left, 11 load), `clr`, `ld`, `d0 ..` (parallel data, with `ld` or `m2`), then `q0 .. q<N-1>`
// or, with `last`, only `q` and `qn` of the last stage (`nq`: only `q`). Parameters: `neg`, `inv` (bit 0 `en`, 1 `clr`, 2 `ld`), `sclr`, `sld`.
// Stage k+1 takes stage k on a right shift.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CntSpec {
    pub n: u32,
    pub dn: bool,
    pub ud: bool,
    pub en: u32,
    pub clr: bool,
    pub ld: bool,
    /// decoded outputs (4017 / 4022): this many outputs `q0 ..`, one of them high (the count), instead of the binary count
    pub dec: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CntCfg {
    pub neg: bool,
    pub modulus: u32,
    pub inv: u32,
    pub sclr: bool,
    pub sld: bool,
}

impl CntCfg {
    pub fn of(p: &Part, s: &CntSpec) -> CntCfg {
        let full = 1u32 << s.n;
        let m = p.num("mod", if s.dec > 0 { s.dec as f64 } else { full as f64 }) as u32;
        CntCfg { neg: p.num("neg", 0.0) >= 0.5, modulus: if (2..=full).contains(&m) { m } else { full }, inv: p.num("inv", 0.0) as u32, sclr: p.num("sclr", 0.0) >= 0.5, sld: p.num("sld", 0.0) >= 0.5 }
    }
}

/// Parse a counter variant: (spec, has supply pins).
pub fn cnt_parse(v: &str) -> Option<(CntSpec, bool)> {
    let mut it = v.split('_');
    let n: u32 = it.next()?.strip_prefix("cnt")?.parse().ok()?;
    if !(1..=16).contains(&n) {
        return None;
    }
    let mut s = CntSpec { n, ..Default::default() };
    let mut p = false;
    for t in it {
        if let Some(d) = t.strip_prefix("dec").and_then(|d| d.parse::<u32>().ok()) {
            if !(2..=(1 << n)).contains(&d) {
                return None;
            }
            s.dec = d;
            continue;
        }
        match t {
            "dn" => s.dn = true,
            "ud" => s.ud = true,
            "en" => s.en = s.en.max(1),
            "en2" => s.en = 2,
            "clr" => s.clr = true,
            "ld" => s.ld = true,
            "p" => p = true,
            _ => return None,
        }
    }
    Some((s, p))
}

/// Input index of each pin of a counter (clk is 0) and the number of inputs.
struct CntIx {
    dn: Option<usize>,
    ud: Option<usize>,
    en: [Option<usize>; 2],
    clr: Option<usize>,
    ld: Option<usize>,
    d0: usize,
    nin: usize,
}

impl CntSpec {
    fn ix(&self) -> CntIx {
        let mut k = 1;
        let mut take = |on: bool| {
            on.then(|| {
                k += 1;
                k - 1
            })
        };
        let dn = take(self.dn);
        let ud = take(self.ud);
        let en = [take(self.en >= 1), take(self.en >= 2)];
        let clr = take(self.clr);
        let ld = take(self.ld);
        let d0 = k;
        let nin = k + if self.ld { self.n as usize } else { 0 };
        CntIx { dn, ud, en, clr, ld, d0, nin }
    }
    pub fn pin_list(&self, powered: bool) -> Vec<String> {
        let mut v = vec!["clk".to_string()];
        if self.dn {
            v.push("dn".into());
        }
        if self.ud {
            v.push("ud".into());
        }
        if self.en >= 1 {
            v.push("en".into());
        }
        if self.en >= 2 {
            v.push("en2".into());
        }
        if self.clr {
            v.push("clr".into());
        }
        if self.ld {
            v.push("ld".into());
            v.extend((0..self.n).map(|k| format!("d{k}")));
        }
        v.extend((0..self.nout() as u32).map(|k| format!("q{k}")));
        if powered {
            v.extend(["VCC".to_string(), "GND".to_string()]);
        }
        v
    }
    /// Number of output pins.
    pub fn nout(&self) -> usize {
        if self.dec > 0 {
            self.dec as usize
        } else {
            self.n as usize
        }
    }
}

/// One evaluation of a counter: `st` is the count, `i` the input levels (bit k = input k) and `p` the previous ones.
/// Returns the output bits (q0 = bit 0).
pub fn cnt_step(s: &CntSpec, c: &CntCfg, st: &mut u64, i: u64, p: u64) -> u64 {
    let ix = s.ix();
    let b = |k: usize| i >> k & 1 == 1;
    let rise = |k: usize| b(k) && p >> k & 1 == 0;
    let fall = |k: usize| !b(k) && p >> k & 1 == 1;
    let edge = |k: usize| if c.neg { fall(k) } else { rise(k) };
    let ctl = |k: Option<usize>, bit: u32| k.is_some_and(|k| b(k) != (c.inv >> bit & 1 == 1));
    let mask = (1u64 << s.n) - 1;
    let mut v = *st & mask;
    let clr = ctl(ix.clr, 3);
    let ld = ctl(ix.ld, 4);
    let data = if s.ld { (i >> ix.d0) & mask } else { 0 };
    let m = c.modulus as u64;
    if clr && !c.sclr {
        v = 0;
    } else if ld && !c.sld {
        v = data;
    } else {
        // the clock that counts and its direction; with two clocks the other one must be high
        let up_clk = edge(0) && ix.dn.is_none_or(b);
        let dn_clk = ix.dn.is_some_and(|k| edge(k) && b(0));
        if up_clk || dn_clk {
            if clr {
                v = 0;
            } else if ld {
                v = data;
            } else {
                let en = (ix.en[0].is_none() || ctl(ix.en[0], 1)) && (ix.en[1].is_none() || ctl(ix.en[1], 2));
                if en {
                    let up = if s.dn { up_clk } else { ix.ud.is_none() || ctl(ix.ud, 0) };
                    v = if up {
                        if v + 1 >= m {
                            0
                        } else {
                            v + 1
                        }
                    } else if v == 0 || v > m {
                        m - 1
                    } else {
                        v - 1
                    };
                }
            }
        }
    }
    *st = v;
    if s.dec > 0 {
        1u64 << v.min(63)
    } else {
        v
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SrSpec {
    pub n: u32,
    pub ser2: bool,
    pub sl: bool,
    pub m2: bool,
    pub en: bool,
    pub clr: bool,
    pub ld: bool,
    pub last: bool,
    /// with `last`: no complementary output
    pub nq: bool,
    /// the first stage is a JK flip-flop (`ser` = J, `kb` = K-bar): 74195 / 74199
    pub kb: bool,
    /// output storage register (595 / 594 / 4094): the outputs `q0 ..` are the register, clocked by `lclk`
    pub lat: bool,
    /// input storage register (597): the parallel data enter a register clocked by `lclk`; the shift register loads from it
    pub il: bool,
    /// the storage register has its own clear `lclr` (594)
    pub lclr: bool,
    /// output enable `oe` for the storage register outputs (595 / 594 / 4094)
    pub oe: bool,
    /// serial output `qs` after the stage outputs: the last stage of the shift register, ahead of the storage register
    pub qs: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SrCfg {
    pub neg: bool,
    pub inv: u32,
    pub sclr: bool,
    pub sld: bool,
    /// a simultaneous shift and storage clock: the register takes the shifted value (default: the value before the shift)
    pub lpost: bool,
    /// the storage register is transparent while its clock is active (4094 strobe), not edge-triggered
    pub ltrans: bool,
    /// the clock inhibit `en` does not stop a parallel load (74166)
    pub inhl: bool,
}

impl SrCfg {
    pub fn of(p: &Part) -> SrCfg {
        SrCfg {
            neg: p.num("neg", 0.0) >= 0.5,
            inv: p.num("inv", 0.0) as u32,
            sclr: p.num("sclr", 0.0) >= 0.5,
            sld: p.num("sld", 0.0) >= 0.5,
            lpost: p.num("lpost", 0.0) >= 0.5,
            ltrans: p.num("ltrans", 0.0) >= 0.5,
            inhl: p.num("inhl", 0.0) >= 0.5,
        }
    }
}

pub fn sr_parse(v: &str) -> Option<(SrSpec, bool)> {
    let mut it = v.split('_');
    let n: u32 = it.next()?.strip_prefix("sr")?.parse().ok()?;
    if !(2..=32).contains(&n) {
        return None;
    }
    let mut s = SrSpec { n, ..Default::default() };
    let mut p = false;
    for t in it {
        match t {
            "jk" => s.kb = true,
            "lat" => s.lat = true,
            "il" => s.il = true,
            "lclr" => s.lclr = true,
            "oe" => s.oe = true,
            "qs" => s.qs = true,
            "ser2" => s.ser2 = true,
            "sl" => s.sl = true,
            "m2" => s.m2 = true,
            "en" => s.en = true,
            "clr" => s.clr = true,
            "ld" => s.ld = true,
            "last" => s.last = true,
            "nq" => s.nq = true,
            "p" => p = true,
            _ => return None,
        }
    }
    if (s.lat && s.il) || (s.lclr && !s.lat) || (s.oe && !s.lat) || (s.lat && s.last) {
        return None;
    }
    Some((s, p))
}

struct SrIx {
    en: Option<usize>,
    ser: usize,
    ser2: Option<usize>,
    sl: Option<usize>,
    kb: Option<usize>,
    s0: Option<usize>,
    clr: Option<usize>,
    ld: Option<usize>,
    lclk: Option<usize>,
    lclr: Option<usize>,
    oe: Option<usize>,
    d0: usize,
}

impl SrSpec {
    fn has_data(&self) -> bool {
        self.ld || self.m2 || self.il
    }
    /// Number of output pins (stages or the last stage, plus the serial output).
    pub fn nout(&self) -> usize {
        (if self.last { if self.nq { 1 } else { 2 } } else { self.n as usize }) + self.qs as usize
    }
    fn ix(&self) -> SrIx {
        let mut k = 1;
        let mut take = |on: bool| {
            on.then(|| {
                k += 1;
                k - 1
            })
        };
        let en = take(self.en);
        let ser = take(true).unwrap();
        let ser2 = take(self.ser2);
        let sl = take(self.sl);
        let kb = take(self.kb);
        let s0 = take(self.m2);
        if self.m2 {
            let _s1 = take(true);
        }
        let clr = take(self.clr);
        let ld = take(self.ld);
        let lclk = take(self.lat || self.il);
        let lclr = take(self.lclr);
        let oe = take(self.oe);
        SrIx { en, ser, ser2, sl, kb, s0, clr, ld, lclk, lclr, oe, d0: k }
    }
    pub fn pin_list(&self, powered: bool) -> Vec<String> {
        let mut v = vec!["clk".to_string()];
        if self.en {
            v.push("en".into());
        }
        v.push("ser".into());
        if self.ser2 {
            v.push("ser2".into());
        }
        if self.sl {
            v.push("sl".into());
        }
        if self.kb {
            v.push("kb".into());
        }
        if self.m2 {
            v.extend(["s0".to_string(), "s1".to_string()]);
        }
        if self.clr {
            v.push("clr".into());
        }
        if self.ld {
            v.push("ld".into());
        }
        if self.lat || self.il {
            v.push("lclk".into());
        }
        if self.lclr {
            v.push("lclr".into());
        }
        if self.oe {
            v.push("oe".into());
        }
        if self.has_data() {
            v.extend((0..self.n).map(|k| format!("d{k}")));
        }
        if self.last {
            v.push("q".to_string());
            if !self.nq {
                v.push("qn".to_string());
            }
        } else {
            v.extend((0..self.n).map(|k| format!("q{k}")));
        }
        if self.qs {
            v.push("qs".into());
        }
        if powered {
            v.extend(["VCC".to_string(), "GND".to_string()]);
        }
        v
    }
    fn nin(&self) -> usize {
        self.ix().d0 + if self.has_data() { self.n as usize } else { 0 }
    }
}

/// Is the output enable of the storage register asserted for inputs `i` (`oe` pin, high unless `inv` bit 4)? True without the pin.
pub fn sr_oe(s: &SrSpec, c: &SrCfg, i: u64) -> bool {
    match s.ix().oe {
        Some(k) => (i >> k & 1 == 1) != (c.inv >> 4 & 1 == 1),
        None => true,
    }
}

/// One evaluation of a shift register (see `cnt_step`). Returns the output bits (the stages or the storage register, or q and qn
/// with `last`; the serial output `qs` after them). The state holds the stages in bits 0 .. n and the storage register above.
/// `inv` bits: 0 `en`, 1 `clr`, 2 `ld`, 3 `lclr`, 4 `oe`, 5 `kb` (the pin is K, not K-bar), 6 `lclk` (active low / falling edge).
pub fn sr_step(s: &SrSpec, c: &SrCfg, st: &mut u64, i: u64, p: u64) -> u64 {
    let ix = s.ix();
    let b = |k: usize| i >> k & 1 == 1;
    let edge = if c.neg { !b(0) && p & 1 == 1 } else { b(0) && p & 1 == 0 };
    let ctl = |k: Option<usize>, bit: u32| k.is_some_and(|k| b(k) != (c.inv >> bit & 1 == 1));
    let mask = (1u64 << s.n) - 1;
    let has_l = s.lat || s.il;
    let mut v = *st & mask;
    let mut lv = if has_l { (*st >> s.n) & mask } else { 0 };
    let v_old = v;
    let clr = ctl(ix.clr, 1);
    let ld = ctl(ix.ld, 2);
    // the storage clock: level and edge (a transparent register follows while it is active)
    let lk = |q: u64| ix.lclk.is_some_and(|k| (q >> k & 1 == 1) != (c.inv >> 6 & 1 == 1));
    let (l_now, l_edge) = (lk(i), lk(i) && !lk(p));
    let l_take = l_edge || (c.ltrans && l_now);
    if s.il && l_take {
        lv = (i >> ix.d0) & mask;
    }
    let data = if s.il { lv } else if s.has_data() { (i >> ix.d0) & mask } else { 0 };
    let en_ok = ix.en.is_none() || ctl(ix.en, 0);
    if clr && !c.sclr {
        v = 0;
    } else if ld && !c.sld {
        v = data;
    } else if edge && (en_ok || (c.inhl && ld)) {
        let mut ser = b(ix.ser) && ix.ser2.is_none_or(b);
        if let Some(k) = ix.kb {
            // JK first stage: J = ser, K-bar = kb (74195)
            let (j, kbar, q0) = (b(ix.ser), b(k) != (c.inv >> 5 & 1 == 1), v & 1 == 1);
            ser = (j && !q0) || (kbar && q0);
        }
        let right = |v: u64| ((v << 1) | ser as u64) & mask;
        if clr {
            v = 0;
        } else if ld {
            v = data;
        } else if let Some(m) = ix.s0 {
            v = match (b(m + 1), b(m)) {
                (false, false) => v,
                (false, true) => right(v),
                (true, false) => (v >> 1) | ((ix.sl.is_some_and(b) as u64) << (s.n - 1)),
                (true, true) => data,
            };
        } else {
            v = right(v);
        }
    }
    if s.lat {
        if ctl(ix.lclr, 3) {
            lv = 0;
        } else if l_take {
            lv = if c.ltrans || c.lpost { v } else { v_old };
        }
    }
    *st = v | if has_l { lv << s.n } else { 0 };
    let mut o = if s.last {
        let q = v >> (s.n - 1) & 1;
        if s.nq {
            q
        } else {
            q | (q ^ 1) << 1
        }
    } else if s.lat {
        if sr_oe(s, c, i) {
            lv
        } else {
            0
        }
    } else {
        v
    };
    if s.qs {
        o |= (v >> (s.n - 1) & 1) << s.n;
    }
    o
}

/// Pin names of a counter or shift-register variant (leaked once per variant string).
fn reg_pins(v: &str) -> Option<&'static [&'static str]> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static [&'static str]>>> = OnceLock::new();
    let names: Vec<String> = if let Some((s, p)) = cnt_parse(v) {
        s.pin_list(p)
    } else if let Some((s, p)) = sr_parse(v) {
        s.pin_list(p)
    } else {
        return None;
    };
    let mut c = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    if let Some(p) = c.get(v) {
        return Some(p);
    }
    let leaked: Vec<&'static str> = names.into_iter().map(|n| &*Box::leak(n.into_boxed_str())).collect();
    let leaked: &'static [&'static str] = Box::leak(leaked.into_boxed_slice());
    c.insert(v.to_string(), leaked);
    Some(leaked)
}

/// Gate pin names (static tables for every variant).
fn gate_pins(v: &str) -> Option<&'static [&'static str]> {
    if let Some(p) = seq_pins(v).or_else(|| reg_pins(v)).or_else(|| lut_pins(v)) {
        return Some(p);
    }
    let (b, p) = gate_split(v)?;
    macro_rules! t {
        ($($s:expr),*) => {
            if p { &[$($s,)* "VCC", "GND"] } else { &[$($s),*] }
        };
    }
    Some(match b {
        "buf" | "inv" | "buf_st" | "inv_st" => t!("in", "out"),
        "tri_buf" | "tri_inv" => t!("in", "oe", "out"),
        "xor2" | "xnor2" | "and2" | "nand2" | "or2" | "nor2" => t!("in1", "in2", "out"),
        "and3" | "nand3" | "or3" | "nor3" => t!("in1", "in2", "in3", "out"),
        "and4" | "nand4" | "or4" | "nor4" => t!("in1", "in2", "in3", "in4", "out"),
        _ => t!("in1", "in2", "in3", "in4", "in5", "in6", "in7", "in8", "out"),
    })
}

/// The input and output pin indices of a `gate` or `logic` part, as `Chip::build` reads them (a pin in both, the 245's
/// A and B ports, is an output here). `None` for another type or an unknown variant.
pub fn io_pins(p: &Part) -> Option<(Vec<usize>, Vec<usize>)> {
    let (pins, ins, outs): (&[&str], &[&str], &[&str]) = match p.kind.as_str() {
        "logic" => {
            let k = pkg(p.variant.as_deref().unwrap_or("00"))?;
            (k.pins, k.ins, k.outs)
        }
        "gate" => {
            let v = p.variant.as_deref().unwrap_or("nand2");
            let pins = gate_pins(v)?;
            if let Some((s, _)) = seq_parse(v) {
                let nin = pins.iter().take_while(|n| **n != "q").count();
                (pins, &pins[..nin], &pins[nin..(nin + if s.nq { 1 } else { 2 }).min(pins.len())])
            } else if let Some((s, _)) = lut_parse(v) {
                let (ni, no) = (s.ni as usize, s.no as usize);
                (pins, &pins[..ni.min(pins.len())], &pins[ni.min(pins.len())..(ni + no).min(pins.len())])
            } else if let Some((s, _)) = cnt_parse(v) {
                let nin = s.ix().nin.min(pins.len());
                (pins, &pins[..nin], &pins[nin..(nin + s.nout()).min(pins.len())])
            } else if let Some((s, _)) = sr_parse(v) {
                let nin = s.nin().min(pins.len());
                (pins, &pins[..nin], &pins[nin..(nin + s.nout()).min(pins.len())])
            } else {
                gate_split(v)?;
                let nin = pins.iter().take_while(|n| **n != "out").count();
                (pins, &pins[..nin], &["out"])
            }
        }
        _ => return None,
    };
    let at = |list: &[&str]| -> Vec<usize> { (0..p.pins.len().min(pins.len())).filter(|&k| list.contains(&pins[k])).collect() };
    let o = at(outs);
    Some((at(ins).into_iter().filter(|k| !o.contains(k)).collect(), o))
}

pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    match kind {
        "logic" => Some(pkg(variant.unwrap_or("00")).map_or(Q2, |p| p.pins)),
        "gate" => Some(gate_pins(variant.unwrap_or("nand2")).unwrap_or(&["in1", "in2", "out"])),
        _ => None,
    }
}

const COUNTS: [[usize; 1]; 65] = {
    let mut a = [[0usize; 1]; 65];
    let mut k = 0;
    while k < 65 {
        a[k][0] = k;
        k += 1;
    }
    a
};

pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    let n = pin_names(kind, variant)?.len();
    Some(&COUNTS[n.min(64)])
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    // `tt` / `zt` are hex text, not numbers: `lut_words` checks them here and in `Chip::finish` (`check_part` reads
    // them before the numeric rules can call a valid table "not a number").
    matches!(kind, "logic" | "gate").then(|| vec![ge0("tpd"), gt0("tr"), gt0("vcc"), ge0("icc"), range("od", 0.0, 1.0), range("schmitt", 0.0, 1.0), range("neg", 0.0, 1.0), range("slow", 0.0, 1.0), range("jinv", 0.0, 1.0), range("kinv", 0.0, 1.0), range("mod", 2.0, 65536.0), range("jmask", 0.0, 7.0), range("kmask", 0.0, 7.0), range("inv", 0.0, 255.0), range("sclr", 0.0, 1.0), range("sld", 0.0, 1.0)])
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    // a present-but-unreadable truth table is an E_PARAM (tt / zt are hex text, so they are not numeric specs)
    for key in ["tt", "zt"] {
        if let Err(d) = lut_words(p, key) {
            out.push(d);
        }
    }
    match p.kind.as_str() {
        "logic" => {
            let v = p.variant.as_deref().unwrap_or("00");
            if pkg(v).is_none() {
                out.push(variant_err(p, LOGIC_VARIANTS));
            }
        }
        _ => {
            let v = p.variant.as_deref().unwrap_or("nand2");
            if gate_split(v).is_none() && seq_parse(v).is_none() && cnt_parse(v).is_none() && sr_parse(v).is_none() && lut_parse(v).is_none() {
                let mut all: Vec<&str> = GATE_BASE.to_vec();
                all.push("…_p");
                out.push(variant_err(p, &all));
            }
        }
    }
    check_family(p, out);
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    let names = pin_names(&p.kind, p.variant.as_deref())?;
    // inputs and outputs see the supply pins (clamps, output stages)
    let n = p.pins.len().min(names.len());
    let has_sup = names.iter().any(|x| matches!(*x, "VCC" | "VDD"));
    let groups = if has_sup { vec![(0..n).filter(|&k| names[k] != "NC").collect()] } else { vec![(0..n).chain(std::iter::once(crate::checks::GND)).collect()] };
    let optional = (0..n).filter(|&k| names[k] == "NC").collect();
    Some(DcInfo { groups, vbranches: vec![], ibranches: vec![], optional })
}

// ------------------------------------------------------------ io blocks

pub struct DIn {
    pub net: usize,
    pub pin: usize,
    cin: Cap2,
    up: Option<Led>,
    dn: Option<Led>,
}

pub struct DOut {
    pub net: usize,
    pub pin: usize,
    hi: G2,
    lo: G2,
    pub lvl: Edge,
    pub oe: Edge,
    pub od: bool,
}

/// The 74LS output high side (DEVICES_EXT 0.5: VOH = Vcc - 1.5 V, SN74LS VOH 3.4 V typ at 5 V): the Darlington pull-up
/// sources current down to `LS_VOH_DROP` below the supply and none above it (an LS output pulled up by a resistor goes to
/// the resistor's supply). Current a -> b of the high-side branch (out pin to the supply) and its slope against
/// v = V(out) - V(supply): i = -gh s ln(1 + exp(d / s)), d = -LS_VOH_DROP - v, softened over s = 10 mV.
pub const LS_VOH_DROP: f64 = 1.5;
#[inline]
fn ls_high(gh: f64, v: f64) -> (f64, f64) {
    const S: f64 = 0.01;
    let z = (-LS_VOH_DROP - v) / S;
    let (sp, sig) = if z > 30.0 { (z, 1.0) } else if z < -30.0 { (z.cr_exp(), z.cr_exp()) } else { let e = z.cr_exp(); ((1.0 + e).cr_ln(), e / (1.0 + e)) };
    (-gh * S * sp, gh * sig)
}

impl DOut {
    /// (high-side g, low-side g) at time t.
    fn g(&self, t: f64, rh: f64, rl: f64) -> (f64, f64) {
        let s = self.lvl.value(t);
        let e = self.oe.value(t);
        let gh = if self.od { 0.0 } else { e * s / rh } + 1e-9;
        let gl = e * (1.0 - s) / rl + 1e-9;
        (gh, gl)
    }
}

#[derive(Clone, Copy, Debug)]
enum Func {
    Nand4x,
    And4x,
    Or4x,
    Nor4x,
    Xor4x,
    Inv6x,
    Buf125,
    Dff74,
    Dec138,
    Mux151,
    Mux157,
    Cnt161,
    Sr164,
    Sr165,
    Buf244,
    Xcvr245,
    Latch573,
    Ff574,
    Sr595,
    Cnt4017,
    Cnt4040,
    Cnt4060,
    Dec4511,
    Mono123,
    // single gates (gate type and 1gxx)
    And { n: u8, inv: bool },
    Or { n: u8, inv: bool },
    Xor { inv: bool },
    Buf { inv: bool },
    Tri { inv: bool },
    /// flip-flop or latch unit (`seq_parse`): spec, falling edge / active-low enable, active-low set / reset, J / K inverted
    Seq { s: SeqSpec, neg: bool, slow: bool, jinv: bool, kinv: bool, jm: u32, km: u32 },
    /// counter unit (`cnt_parse`)
    Cnt { s: CntSpec, c: CntCfg },
    /// shift register unit (`sr_parse`)
    Shift { s: SrSpec, c: SrCfg },
    /// truth-table unit (`lut_parse`)
    Lut { s: LutSpec },
}

const QN: usize = 8;

pub struct Chip {
    id: String,
    fam: Family,
    func: Func,
    nets: Vec<usize>,
    vcc: Option<usize>,
    gnd: Option<usize>,
    vfix: f64,
    ins: Vec<DIn>,
    outs: Vec<DOut>,
    sup: G2,
    rh: f64,
    rl: f64,
    tpd: f64,
    /// edge time when the record fits it (`tr`; otherwise the family's: a measured truth-table part whose vendor
    /// model has another edge time, or a much faster one than the family's default)
    tr: Option<f64>,
    icc: f64,
    schmitt: bool,
    lv: u64,
    st: [u64; 4],
    out_now: u64,
    oe_now: u64,
    q: [(f64, u64, u64); QN],
    nq: usize,
    sup_ok: bool,
    warned: bool,
    diags: Vec<Diag>,
    t_acc: f64,
    /// CD4000 with supply pins: the delay, edge time and output resistance follow the supply (DEVICES_EXT 0.5, x 5 / Vdd),
    /// read at every accepted point; (tpd given, rout given)
    vdd_scaled: Option<(Option<f64>, bool)>,
    /// 123: (REXT/CEXT pin, CEXT pin) per half, discharge switches and CEXT ties.
    mono: Vec<(usize, usize, G2, G2)>,
    /// truth-table unit: output values and released outputs (`tt`, `zt`)
    lut: Vec<u64>,
    lutz: Vec<u64>,
}

impl Chip {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        if p.kind == "logic" && p.variant.as_deref() == Some("u04") {
            return Unbuf::build(p);
        }
        let (pins, ins, outs, func, fam_def): (&[&str], &[&str], &[&str], Func, Family) = if p.kind == "logic" {
            let v = p.variant.as_deref().unwrap_or("00");
            let Some(k) = pkg(v) else { return Err(variant_err(p, LOGIC_VARIANTS)) };
            let f = match v {
                "00" => Func::Nand4x,
                "08" => Func::And4x,
                "32" => Func::Or4x,
                "02" => Func::Nor4x,
                "86" => Func::Xor4x,
                "04" | "14" => Func::Inv6x,
                "125" => Func::Buf125,
                "74" => Func::Dff74,
                "138" => Func::Dec138,
                "151" => Func::Mux151,
                "157" => Func::Mux157,
                "161" => Func::Cnt161,
                "164" => Func::Sr164,
                "165" => Func::Sr165,
                "244" => Func::Buf244,
                "245" => Func::Xcvr245,
                "573" => Func::Latch573,
                "574" => Func::Ff574,
                "595" => Func::Sr595,
                "4017" => Func::Cnt4017,
                "4040" => Func::Cnt4040,
                "4060" => Func::Cnt4060,
                "4511" => Func::Dec4511,
                "123" => Func::Mono123,
                "1g00" => Func::And { n: 2, inv: true },
                "1g08" => Func::And { n: 2, inv: false },
                "1g32" => Func::Or { n: 2, inv: false },
                "1g86" => Func::Xor { inv: false },
                "1g04" | "1g14" => Func::Buf { inv: true },
                _ => Func::Tri { inv: false },
            };
            let fd = if v.starts_with('4') && v.len() == 4 { Family::Cd4000 } else { Family::Hc };
            (k.pins, k.ins, k.outs, f, fd)
        } else {
            let v = p.variant.as_deref().unwrap_or("nand2");
            if let Some((s, _)) = seq_parse(v) {
                let pins = gate_pins(v).unwrap();
                let nin = pins.iter().take_while(|n| !matches!(**n, "q")).count();
                let nout = if s.nq { 1 } else { 2 };
                let f = Func::Seq { s, neg: p.num("neg", 0.0) >= 0.5, slow: p.num("slow", 0.0) >= 0.5, jinv: p.num("jinv", 0.0) >= 0.5, kinv: p.num("kinv", 0.0) >= 0.5, jm: p.num("jmask", 0.0) as u32, km: p.num("kmask", 0.0) as u32 };
                return Chip::finish(p, pins, &pins[..nin], &pins[nin..nin + nout], f, Family::Hc);
            }
            if let Some((s, _)) = lut_parse(v) {
                let pins = gate_pins(v).unwrap();
                let (ni, no) = (s.ni as usize, s.no as usize);
                return Chip::finish(p, pins, &pins[..ni], &pins[ni..ni + no], Func::Lut { s }, Family::Hc);
            }
            if let Some((s, _)) = cnt_parse(v) {
                let pins = gate_pins(v).unwrap();
                let nin = s.ix().nin;
                let c = CntCfg::of(p, &s);
                return Chip::finish(p, pins, &pins[..nin], &pins[nin..nin + s.nout()], Func::Cnt { s, c }, Family::Hc);
            }
            if let Some((s, _)) = sr_parse(v) {
                let pins = gate_pins(v).unwrap();
                let nin = s.nin();
                let nout = s.nout();
                return Chip::finish(p, pins, &pins[..nin], &pins[nin..nin + nout], Func::Shift { s, c: SrCfg::of(p) }, Family::Hc);
            }
            let Some((b, _)) = gate_split(v) else { return Err(variant_err(p, GATE_BASE)) };
            let n: u8 = b.trim_start_matches(|c: char| c.is_alphabetic() || c == '_').parse().unwrap_or(1);
            let f = match b.trim_end_matches(char::is_numeric) {
                "and" => Func::And { n, inv: false },
                "nand" => Func::And { n, inv: true },
                "or" => Func::Or { n, inv: false },
                "nor" => Func::Or { n, inv: true },
                "xor" => Func::Xor { inv: false },
                "xnor" => Func::Xor { inv: true },
                "buf" | "buf_st" => Func::Buf { inv: false },
                "inv" | "inv_st" => Func::Buf { inv: true },
                "tri_buf" => Func::Tri { inv: false },
                _ => Func::Tri { inv: true },
            };
            let pins = gate_pins(v).unwrap();
            let ins: &[&str] = match f {
                Func::Buf { .. } => &["in"],
                Func::Tri { .. } => &["oe", "in"],
                _ => &G_IN[..n as usize],
            };
            (pins, ins, &["out"], f, Family::Hc)
        };
        Chip::finish(p, pins, ins, outs, func, fam_def)
    }

    /// The chip for pin names, input / output names, function and default family.
    fn finish(p: &Part, pins: &[&str], ins: &[&str], outs: &[&str], func: Func, fam_def: Family) -> Result<Box<dyn Device>, Diag> {
        let fam = Family::of(p, fam_def);
        let idx = |name: &str| pins.iter().position(|x| *x == name);
        let vcc = idx("VCC").or_else(|| idx("VDD"));
        let gnd = idx("GND").or_else(|| idx("VSS"));
        let vfix = p.num("vcc", 5.0);
        let v_nom = if vcc.is_some() { 5.0 } else { vfix };
        let (rh, rl) = if p.has("rout") { (p.num("rout", 50.0).max(1e-3), p.num("rout", 50.0).max(1e-3)) } else { fam.rout(v_nom) };
        let schmitt = p.num("schmitt", 0.0) >= 0.5 || p.variant.as_deref().is_some_and(|v| v == "14" || v == "1g14" || v.contains("_st"));
        // a record may fit the edge time too (`tr`): a measured truth table whose vendor model has a much faster or
        // slower output edge than the family's default (an ideal gate, or a TTL model with its own rise / fall)
        let tr = if p.has("tr") { Some(p.num("tr", 6e-9).clamp(1e-12, 1e-3)) } else { None };
        let tr_nom = tr.unwrap_or_else(|| fam.tr(v_nom));
        let ins_v = ins.iter().map(|n| idx(n).expect("input pin")).map(|k| DIn { net: p.nets[k], pin: k, cin: Cap2::default(), up: None, dn: None }).collect();
        let od = p.num("od", 0.0) >= 0.5;
        let outs_v = outs
            .iter()
            .map(|n| idx(n).expect("output pin"))
            .map(|k| DOut { net: p.nets[k], pin: k, hi: G2::default(), lo: G2::default(), lvl: Edge::new(0.0, tr_nom), oe: Edge::new(1.0, tr_nom), od })
            .collect();
        Ok(Box::new(Chip {
            id: p.id.clone(),
            fam,
            func,
            nets: p.nets.clone(),
            vcc,
            gnd,
            vfix,
            ins: ins_v,
            outs: outs_v,
            sup: G2::default(),
            rh,
            rl,
            tpd: if p.has("tpd") { p.num("tpd", 9e-9) } else { fam.tpd(v_nom) },
            tr,
            icc: if p.has("icc") { p.num("icc", 0.0).max(0.0) } else { fam.icc() },
            schmitt,
            lv: 0,
            st: [0; 4],
            out_now: 0,
            oe_now: u64::MAX,
            q: [(0.0, 0, 0); QN],
            nq: 0,
            sup_ok: true,
            warned: false,
            diags: Vec::new(),
            t_acc: 0.0,
            vdd_scaled: (vcc.is_some() && fam == Family::Cd4000).then(|| (p.has("tpd").then(|| p.num("tpd", 9e-9)), p.has("rout"))),
            lut: lut_words(p, "tt")?,
            lutz: lut_words(p, "zt")?,
            mono: if matches!(func, Func::Mono123) { vec![(14, 13, G2::default(), G2::default()), (6, 5, G2::default(), G2::default())] } else { Vec::new() },
        }))
    }

    fn vgnd(&self, x: &[f64]) -> f64 {
        self.gnd.map_or(0.0, |g| x[self.nets[g]])
    }
    fn vsup(&self, x: &[f64]) -> f64 {
        match self.vcc {
            Some(v) => x[self.nets[v]] - self.vgnd(x),
            None => self.vfix,
        }
    }
    /// Input levels at solution x (hysteretic for Schmitt inputs).
    fn read(&self, x: &[f64]) -> u64 {
        let vcc = self.vsup(x).max(0.0);
        let g = self.vgnd(x);
        let th = self.fam.vth(vcc);
        let h = if self.schmitt { 0.075 * vcc } else { 0.0 };
        let mut b = 0u64;
        for (k, i) in self.ins.iter().enumerate() {
            let v = x[i.net] - g;
            let was = self.lv >> k & 1 == 1;
            let hi = if was { v > th - h } else { v > th + h };
            if hi {
                b |= 1 << k;
            }
        }
        // 123: timing node discharged (< 0.5 % Vcc) -> bit 16 + h, charged past 0.362 Vcc -> bit 18 + h
        for (h, (r, _, _, _)) in self.mono.iter().enumerate() {
            let v = x[self.nets[*r]] - g;
            if v < 0.005 * vcc {
                b |= 1 << (16 + h);
            }
            if v > 0.362 * vcc {
                b |= 1 << (18 + h);
            }
        }
        b
    }

    /// Next outputs and output enables for inputs `i` (previous `p`).
    fn eval(&mut self, i: u64, p: u64) -> (u64, u64) {
        let b = |k: u32| i >> k & 1 == 1;
        let rise = |k: u32| (i >> k & 1 == 1) && (p >> k & 1 == 0);
        let fall = |k: u32| (i >> k & 1 == 0) && (p >> k & 1 == 1);
        let all = u64::MAX;
        match self.func {
            Func::Nand4x | Func::And4x | Func::Or4x | Func::Nor4x | Func::Xor4x => {
                let mut o = 0;
                for g in 0..4 {
                    let (a, c) = (b(2 * g), b(2 * g + 1));
                    let y = match self.func {
                        Func::Nand4x => !(a && c),
                        Func::And4x => a && c,
                        Func::Or4x => a || c,
                        Func::Nor4x => !(a || c),
                        _ => a != c,
                    };
                    o |= (y as u64) << g;
                }
                (o, all)
            }
            Func::Inv6x => (!i & 0x3f, all),
            Func::Buf125 => {
                let (mut o, mut e) = (0, 0);
                for g in 0..4 {
                    o |= (b(2 * g + 1) as u64) << g;
                    e |= (!b(2 * g) as u64) << g;
                }
                (o, e)
            }
            Func::Dff74 => {
                let mut o = 0;
                for f in 0..2u32 {
                    let base = 4 * f;
                    let (nclr, d, ck, npre) = (b(base), b(base + 1), rise(base + 2), b(base + 3));
                    let mut q = self.st[0] >> f & 1 == 1;
                    if ck {
                        q = d;
                    }
                    let (qo, qno) = match (npre, nclr) {
                        (false, false) => (true, true),
                        (false, true) => {
                            q = true;
                            (true, false)
                        }
                        (true, false) => {
                            q = false;
                            (false, true)
                        }
                        _ => (q, !q),
                    };
                    self.st[0] = (self.st[0] & !(1 << f)) | ((q as u64) << f);
                    o |= (qo as u64) << (2 * f) | (qno as u64) << (2 * f + 1);
                }
                (o, all)
            }
            Func::Dec138 => {
                let en = b(5) && !b(3) && !b(4);
                let code = (i & 7) as u32;
                let o = if en { 0xff & !(1 << code) } else { 0xff };
                (o, all)
            }
            Func::Mux151 => {
                let code = ((i >> 8) & 7) as u32;
                let y = !b(11) && b(code);
                (y as u64 | ((!y as u64) << 1), all)
            }
            Func::Mux157 => {
                let s = b(0);
                let ng = b(9);
                let mut o = 0;
                for g in 0..4 {
                    let y = !ng && if s { b(2 + 2 * g) } else { b(1 + 2 * g) };
                    o |= (y as u64) << g;
                }
                (o, all)
            }
            Func::Cnt161 => {
                // nCLR, CLK, A, B, C, D, ENP, nLOAD, ENT
                let mut q = self.st[0] & 15;
                if !b(0) {
                    q = 0;
                } else if rise(1) {
                    if !b(7) {
                        q = (i >> 2) & 15;
                    } else if b(6) && b(8) {
                        q = (q + 1) & 15;
                    }
                }
                self.st[0] = q;
                let rco = b(8) && q == 15;
                (q | (rco as u64) << 4, all)
            }
            Func::Sr164 => {
                // A, B, CLK, nCLR
                let mut s = self.st[0] & 0xff;
                if !b(3) {
                    s = 0;
                } else if rise(2) {
                    s = ((s << 1) | (b(0) && b(1)) as u64) & 0xff;
                }
                self.st[0] = s;
                (s, all)
            }
            Func::Sr165 => {
                // SH_nLD, CLK, A..H, SER, CLK_INH; stage 0 = A ... stage 7 = H = QH
                let mut s = self.st[0] & 0xff;
                if !b(0) {
                    s = (i >> 2) & 0xff;
                } else if rise(1) && !b(11) {
                    s = ((s << 1) | b(10) as u64) & 0xff;
                }
                self.st[0] = s;
                let qh = s >> 7 & 1;
                (qh | ((qh ^ 1) << 1), all)
            }
            Func::Buf244 => {
                let o = ((i >> 1) & 0xf) | (((i >> 6) & 0xf) << 4);
                let e = if b(0) { 0 } else { 0xf } | if b(5) { 0 } else { 0xf0 };
                (o, e)
            }
            Func::Xcvr245 => {
                // DIR, nOE, A1..A8, B1..B8 -> outs A1..A8 (0..7), B1..B8 (8..15)
                let a = (i >> 2) & 0xff;
                let bb = (i >> 10) & 0xff;
                if b(1) {
                    (0, 0)
                } else if b(0) {
                    (a << 8, 0xff00)
                } else {
                    (bb, 0x00ff)
                }
            }
            Func::Latch573 => {
                if b(1) {
                    self.st[0] = (i >> 2) & 0xff;
                }
                (self.st[0], if b(0) { 0 } else { all })
            }
            Func::Ff574 => {
                if rise(1) {
                    self.st[0] = (i >> 2) & 0xff;
                }
                (self.st[0], if b(0) { 0 } else { all })
            }
            Func::Sr595 => {
                // SER, SRCLK, RCLK, nSRCLR, nOE; st0 = shift stage (bit 0 = QA), st1 = latch
                let mut s = self.st[0] & 0xff;
                if rise(2) {
                    self.st[1] = s; // the latch takes the stage before a simultaneous shift
                }
                if !b(3) {
                    s = 0;
                } else if rise(1) {
                    s = ((s << 1) | b(0) as u64) & 0xff;
                }
                self.st[0] = s;
                let qh_p = s >> 7 & 1;
                (self.st[1] | qh_p << 8, if b(4) { 1 << 8 } else { all })
            }
            Func::Cnt4017 => {
                // CLK, CLK_INH, RST: decade Johnson counter, advances on CLK rising when CLK_INH low
                let mut c = self.st[0] % 10;
                if b(2) {
                    c = 0;
                } else if (rise(0) && !b(1)) || (fall(1) && b(0)) {
                    c = (c + 1) % 10;
                }
                self.st[0] = c;
                ((1u64 << c) | ((c < 5) as u64) << 10, all)
            }
            Func::Cnt4040 => {
                let mut c = self.st[0] & 0xfff;
                if b(1) {
                    c = 0;
                } else if fall(0) {
                    c = (c + 1) & 0xfff;
                }
                self.st[0] = c;
                (c, all)
            }
            Func::Cnt4060 => {
                // PHI, RST -> PHOB = !PHI, PHO = PHI; counter on PHI falling; outputs Q4..Q10, Q12..Q14
                let mut c = self.st[0] & 0x3fff;
                if b(1) {
                    c = 0;
                } else if fall(0) {
                    c = (c + 1) & 0x3fff;
                }
                self.st[0] = c;
                let phi = b(0) as u64;
                let mut o = (phi ^ 1) | (phi << 1);
                for (k, q) in [4u32, 5, 6, 7, 8, 9, 10, 12, 13, 14].iter().enumerate() {
                    o |= ((c >> (q - 1)) & 1) << (k + 2);
                }
                // PHO / PHOB are held while RST is high in the real part; keep them following PHI
                (o, all)
            }
            Func::Mono123 => {
                // st0 bit h: pulse active, st1 bit h: discharging the timing capacitor
                for h in 0..2u32 {
                    let (na, bb, nclr) = (3 * h, 3 * h + 1, 3 * h + 2);
                    let trig = b(nclr) && ((fall(na) && b(bb)) || (rise(bb) && !b(na)) || (rise(nclr) && !b(na) && b(bb)));
                    let mut act = self.st[0] >> h & 1 == 1;
                    let mut dis = self.st[1] >> h & 1 == 1;
                    if !b(nclr) {
                        act = false;
                        dis = false;
                    } else if trig {
                        act = true;
                        dis = true;
                    } else if dis && b(16 + h) {
                        dis = false;
                    } else if act && !dis && b(18 + h) {
                        act = false;
                    }
                    self.st[0] = (self.st[0] & !(1 << h)) | ((act as u64) << h);
                    self.st[1] = (self.st[1] & !(1 << h)) | ((dis as u64) << h);
                }
                let q = self.st[0];
                ((q & 1) | (((q & 1) ^ 1) << 1) | (((q >> 1) & 1) << 2) | ((((q >> 1) & 1) ^ 1) << 3), all)
            }
            Func::Dec4511 => {
                // A, B, C, D, nLT, nBL, LE
                if !b(6) {
                    self.st[0] = i & 15;
                }
                let code = self.st[0] as usize;
                const SEG: [u64; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7c, 0x07, 0x7f, 0x67];
                let o = if !b(4) {
                    0x7f
                } else if !b(5) || code > 9 {
                    0
                } else {
                    SEG[code]
                };
                (o, all)
            }
            Func::And { n, inv } => {
                let m = (1u64 << n) - 1;
                (((i & m == m) != inv) as u64, all)
            }
            Func::Or { n, inv } => {
                let m = (1u64 << n) - 1;
                (((i & m != 0) != inv) as u64, all)
            }
            Func::Xor { inv } => (((b(0) != b(1)) != inv) as u64, all),
            Func::Buf { inv } => ((b(0) != inv) as u64, all),
            Func::Seq { s, neg, slow, jinv, kinv, jm, km } => {
                let nj = s.nj as usize;
                let nd = if s.kind == SeqKind::Jk { 2 * nj } else { 1 };
                let ck = nd as u32;
                let mut nx = ck + 1;
                let mut take = |on: bool| {
                    on.then(|| {
                        nx += 1;
                        nx - 1
                    })
                };
                let (ps, pr, po) = (take(s.set), take(s.rst), take(s.oe));
                let mut q = self.st[0] & 1 == 1;
                let edge = if neg { fall(ck) } else { rise(ck) };
                match s.kind {
                    SeqKind::D => {
                        if edge {
                            q = b(0);
                        }
                    }
                    SeqKind::Jk => {
                        if edge {
                            // J and K are the AND of their inputs; bit i of `jmask` / `kmask` inverts input i (`jinv` / `kinv` the first)
                            let jv = (0..nj).all(|t| b(t as u32) != (jm >> t & 1 == 1 || (t == 0 && jinv)));
                            let kv = (0..nj).all(|t| b((nj + t) as u32) != (km >> t & 1 == 1 || (t == 0 && kinv)));
                            q = match (jv, kv) {
                                (false, false) => q,
                                (true, false) => true,
                                (false, true) => false,
                                (true, true) => !q,
                            };
                        }
                    }
                    SeqKind::Latch => {
                        if b(ck) != neg {
                            q = b(0);
                        }
                    }
                }
                let sa = ps.is_some_and(|k| b(k) != slow);
                let ra = pr.is_some_and(|k| b(k) != slow);
                let (qo, qno) = match (sa, ra) {
                    (true, true) => (true, true),
                    (true, false) => {
                        q = true;
                        (true, false)
                    }
                    (false, true) => {
                        q = false;
                        (false, true)
                    }
                    _ => (q, !q),
                };
                self.st[0] = q as u64;
                let o = qo as u64 | (qno as u64) << 1;
                let en = if po.is_some_and(|k| b(k)) { 0 } else { all };
                (if s.nq { o & 1 } else { o }, en)
            }
            Func::Cnt { s, c } => {
                let mut v = self.st[0];
                let o = cnt_step(&s, &c, &mut v, i, p);
                self.st[0] = v;
                (o, all)
            }
            Func::Shift { s, c } => {
                let mut v = self.st[0];
                let o = sr_step(&s, &c, &mut v, i, p);
                self.st[0] = v;
                // a disabled storage register leaves its outputs open (the serial output stays driven)
                (o, if sr_oe(&s, &c, i) { all } else { all & !((1u64 << s.n) - 1) })
            }
            Func::Lut { s } => {
                let e = (i & ((1u64 << s.ni) - 1)) as usize;
                let (mut o, mut en) = (0u64, 0u64);
                for k in 0..s.no as usize {
                    let at = e * s.no as usize + k;
                    o |= (bit_of(&self.lut, at) as u64) << k;
                    en |= ((!bit_of(&self.lutz, at)) as u64) << k;
                }
                (o, en)
            }
            Func::Tri { inv } => {
                // ins: oe (or nOE for 1g125), in
                // oe / nOE is active low (DEVICES_EXT B8)
                let en = !b(0);
                (((b(1)) != inv) as u64, if en { all } else { 0 })
            }
        }
    }

    fn push(&mut self, t: f64, o: u64, e: u64) {
        if self.nq == QN {
            // collapse: keep the newest
            self.q.copy_within(1..QN, 0);
            self.nq -= 1;
        }
        self.q[self.nq] = (t, o, e);
        self.nq += 1;
    }

    fn apply(&mut self, t: f64, o: u64, e: u64, now: bool) -> bool {
        let mut ch = false;
        for (k, d) in self.outs.iter_mut().enumerate() {
            let v = if o >> k & 1 == 1 { 1.0 } else { 0.0 };
            let en = if e >> k & 1 == 1 && self.sup_ok { 1.0 } else { 0.0 };
            if now {
                if d.lvl.target != v || d.oe.target != en {
                    ch = true;
                }
                d.lvl = Edge { from: v, target: v, t0: -1.0, tr: d.lvl.tr };
                d.oe = Edge { from: en, target: en, t0: -1.0, tr: d.oe.tr };
            } else {
                if d.lvl.target != v {
                    d.lvl.go(t, v);
                    ch = true;
                }
                if d.oe.target != en {
                    d.oe.go(t, en);
                    ch = true;
                }
            }
        }
        self.out_now = o;
        self.oe_now = e;
        ch
    }
}

impl Device for Chip {
    fn setup(&mut self, s: &mut Setup) {
        let gnd = self.gnd.map_or(0, |g| self.nets[g]);
        let vcc = self.vcc.map(|v| self.nets[v]);
        let clamp = vcc.is_some() && !self.fam.tolerant();
        for i in self.ins.iter_mut() {
            i.cin = Cap2::new(s, i.net, gnd);
            if clamp {
                let mut up = Led::with_is(i.net, vcc.unwrap(), 1e-14, 1.0);
                let mut dn = Led::with_is(gnd, i.net, 1e-14, 1.0);
                up.setup(s);
                dn.setup(s);
                i.up = Some(up);
                i.dn = Some(dn);
            }
        }
        for o in self.outs.iter_mut() {
            o.hi = G2::new(s, o.net, vcc.unwrap_or(0));
            o.lo = G2::new(s, o.net, gnd);
        }
        if let Some(v) = vcc {
            self.sup = G2::new(s, v, gnd);
        }
        for (r, c, sw, tie) in self.mono.iter_mut() {
            *sw = G2::new(s, self.nets[*r], gnd);
            *tie = G2::new(s, self.nets[*c], gnd);
        }
    }

    fn load(&mut self, cx: &mut LoadCtx) {
        for i in self.ins.iter_mut() {
            i.cin.load(cx, 3.5e-12);
            if let (Some(u), Some(d)) = (i.up.as_mut(), i.dn.as_mut()) {
                u.load(cx);
                d.load(cx);
            }
        }
        let (rh, rl) = (self.rh, self.rl);
        let ls = self.fam == Family::Ls;
        for o in &self.outs {
            let (gh, gl) = o.g(cx.t, rh, rl);
            if ls {
                // one-way pull-up to Vcc - 1.5 V (ls_high), linearised at the present iterate
                let vab = o.hi.v(cx.x);
                let (i, g) = ls_high(gh, if self.vcc.is_none() { vab - self.vfix } else { vab });
                o.hi.conductance(cx, g);
                o.hi.current(cx, i - g * vab);
            } else {
                o.hi.conductance(cx, gh);
                if self.vcc.is_none() {
                    o.hi.current(cx, -gh * self.vfix);
                }
            }
            o.lo.conductance(cx, gl);
        }
        if self.vcc.is_some() {
            let v = self.sup.v(cx.x);
            let th = (v / 0.2).cr_tanh();
            let g = self.icc * (1.0 - th * th) / 0.2;
            self.sup.conductance(cx, g);
            self.sup.current(cx, self.icc * th - g * v);
        }
        for (h, (_, _, sw, tie)) in self.mono.iter().enumerate() {
            let dis = self.st[1] >> h & 1 == 1;
            sw.conductance(cx, if dis { 1.0 / 20.0 } else { 1e-12 });
            tie.conductance(cx, 1.0);
        }
    }

    fn converged(&self, x: &[f64]) -> bool {
        self.ins.iter().all(|i| i.up.as_ref().is_none_or(|u| u.converged(x)) && i.dn.as_ref().is_none_or(|d| d.converged(x)))
    }

    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        let ok = self.vcc.is_none() || self.vsup(a.x) >= self.fam.vrange().0;
        self.read(a.x) != self.lv || ok != self.sup_ok
    }

    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        self.t_acc = t;
        let mut ch = false;
        let vs = self.vsup(a.x);
        if let Some((tpd, rout)) = self.vdd_scaled {
            // CD4000: delay, edges and drive at the supply the chip sees (the families' laws take Vdd >= 1 V); a
            // fitted `tr` and `tpd` keep their 5 V value and scale with the same 1 / Vdd law as the family's
            self.tpd = tpd.unwrap_or_else(|| self.fam.tpd(vs));
            let tr = self.tr.map_or_else(|| self.fam.tr(vs), |t| t * 5.0 / vs.max(0.2));
            for o in self.outs.iter_mut() {
                o.lvl.tr = tr;
                o.oe.tr = tr;
            }
            if !rout {
                let r = self.fam.rout(vs);
                ch |= a.dc && r != (self.rh, self.rl);
                (self.rh, self.rl) = r;
            }
        }
        let (lo, hi) = self.fam.vrange();
        let ok = self.vcc.is_none() || vs >= lo;
        if self.vcc.is_some() && !self.warned && vs > 0.3 && (vs < lo || vs > hi * 1.2) {
            self.warned = true;
            self.diags.push(supply_warn(&self.id, vs, lo, hi, t));
        }
        let lv = self.read(a.x);
        if lv != self.lv || ok != self.sup_ok || a.dc {
            let prev = self.lv;
            self.lv = lv;
            self.sup_ok = ok;
            // DC: settle without edges (no clock events at the operating point)
            let (o, e) = self.eval(lv, if a.dc { lv } else { prev });
            if a.dc {
                self.nq = 0;
                ch |= self.apply(t, o, e, true);
            } else {
                // compare with the output state that is already scheduled, not just the present one: an input
                // glitch shorter than tpd (one input falls, another rises a few ns later) must not leave the stale
                // first event in the queue, or the output settles to the wrong value
                let now = (self.out_now, self.oe_now);
                let last = if self.nq > 0 { (self.q[self.nq - 1].1, self.q[self.nq - 1].2) } else { now };
                if (o, e) == now && self.nq > 0 && ok {
                    self.nq = 0; // inertial delay: the pulse never reaches the output
                    ch = true;
                } else if (o, e) != last || !ok {
                    self.push(t + self.tpd, o, e);
                    ch = true;
                }
            }
        }
        // due output changes
        let eps = 1e-15 + t * 1e-13;
        let mut k = 0;
        while k < self.nq && self.q[k].0 <= t + eps {
            let (_, o, e) = self.q[k];
            ch |= self.apply(t, o, e, false);
            k += 1;
        }
        if k > 0 {
            self.q.copy_within(k..self.nq, 0);
            self.nq -= k;
        }
        if ch {
            // Every change this chip reports in a transient is smooth: an output transition is an `Edge` ramp (started
            // by `go`, C1 continuous) and a pushed or cancelled delay-queue entry only changes when the output will
            // move next, not the analog solution now. The engine therefore keeps its integration order and step history
            // across it instead of restarting as backward Euler; the restarts used to damp a Pierce oscillator driven
            // through this buffer at coarse steps (B7: 14 backward-Euler steps a cycle at 1.25 ns).
            a.smooth.set(true);
        }
        ch
    }

    fn has_breakpoints(&self) -> bool {
        true
    }

    fn next_breakpoint(&self, t: f64) -> f64 {
        let mut b = if self.nq > 0 && self.q[0].0 > t { self.q[0].0 } else { f64::INFINITY };
        for o in &self.outs {
            b = b.min(o.lvl.next_breakpoint(t)).min(o.oe.next_breakpoint(t));
        }
        b
    }

    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let gpin = self.gnd;
        let vpin = self.vcc;
        let vg = self.vgnd(x);
        for i in &self.ins {
            let ic = i.cin.current(st);
            out[i.pin] += ic;
            if let Some(g) = gpin {
                out[g] -= ic;
            }
            if let (Some(u), Some(d)) = (&i.up, &i.dn) {
                let iu = u.current(x);
                let id = d.current(x);
                out[i.pin] += iu - id;
                if let Some(v) = vpin {
                    out[v] -= iu;
                }
                if let Some(g) = gpin {
                    out[g] += id;
                }
            }
        }
        let vh = vpin.map_or(self.vfix, |v| x[self.nets[v]]);
        for o in &self.outs {
            let (gh, gl) = o.g(self.t_acc, self.rh, self.rl);
            let vo = x[o.net];
            let ih = if self.fam == Family::Ls { ls_high(gh, vo - vh).0 } else { gh * (vo - vh) };
            let il = gl * (vo - vg);
            out[o.pin] += ih + il;
            if let Some(v) = vpin {
                out[v] -= ih;
            }
            if let Some(g) = gpin {
                out[g] -= il;
            }
        }
        if let (Some(v), Some(g)) = (vpin, gpin) {
            let is = self.icc * (self.sup.v(x) / 0.2).cr_tanh();
            out[v] += is;
            out[g] -= is;
        }
        for (h, (r, c, sw, tie)) in self.mono.iter().enumerate() {
            let dis = self.st[1] >> h & 1 == 1;
            let ir = sw.v(x) * if dis { 1.0 / 20.0 } else { 1e-12 };
            let ic = tie.v(x);
            out[*r] += ir;
            out[*c] += ic;
            if let Some(g) = gpin {
                out[g] -= ir + ic;
            }
        }
    }

    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bus("in", self.ins.len().min(64) as u8, self.lv));
        out.push(DigitalValue::bus("out", self.outs.len().min(64) as u8, self.out_now));
    }

    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("out", self.out_now as f64));
    }

    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }

    fn save(&self) -> Vec<f64> {
        // registers, the input levels last seen (a rebuilt chip must not see a fresh edge on
        // every high input), the outputs and the output changes still in flight (tpd)
        let mut v = vec![self.st[0] as f64, self.st[1] as f64, self.st[2] as f64, self.st[3] as f64];
        v.extend([self.lv as f64, self.out_now as f64, self.oe_now as f64, self.sup_ok as u8 as f64, self.warned as u8 as f64]);
        for &(t, o, e) in &self.q[..self.nq] {
            v.extend([t, o as f64, e as f64]);
        }
        v
    }

    fn restore(&mut self, s: &[f64]) {
        if s.len() >= 2 {
            self.st[0] = s[0] as u64;
            self.st[1] = s[1] as u64;
        }
        if s.len() >= 9 {
            self.st[2] = s[2] as u64;
            self.st[3] = s[3] as u64;
            self.lv = s[4] as u64;
            self.sup_ok = s[7] != 0.0;
            self.warned = s[8] != 0.0;
            self.apply(0.0, s[5] as u64, s[6] as u64, true);
            self.nq = 0;
            for c in s[9..].chunks_exact(3).take(QN) {
                self.q[self.nq] = (c[0], c[1] as u64, c[2] as u64);
                self.nq += 1;
            }
        }
    }
}

// ------------------------------------------------------------- unbuffered

/// 74HCU04-style unbuffered hex inverter (`logic` variant `u04`): each gate is one CMOS
/// stage, a continuous high-gain inverting amplifier. The output sits at
/// VGND + w (VCC - VGND) behind `rout` (default 300 ohm), w = 1 - sigmoid(4 A (V(A) - VCC/2) / VCC)
/// with small-signal gain A (`gain`, default 20 V/V at mid supply), so a resistor from Y to A
/// biases it in its linear region and a crystal Pierce oscillator starts and runs sinusoidally.
pub struct Unbuf {
    nets: Vec<usize>,
    ch: Vec<(usize, usize, crate::device::FdBlock)>,
    vcc: usize,
    gnd: usize,
    gain: f64,
    rout: f64,
    sup: G2,
    icc: f64,
}

fn unbuf_i(gain: f64, rout: f64, v: &[f64], i: &mut [f64]) {
    // nodes: A, Y, VCC, GND
    let (va, vy, vc, vg) = (v[0], v[1], v[2], v[3]);
    let span = (vc - vg).max(0.5);
    let w = 1.0 - crate::num::sigmoid(4.0 * gain * (va - vg - 0.5 * span) / span);
    let iy = (vy - vg - w * (vc - vg)) / rout;
    i[0] = 1e-9 * (va - vg);
    i[1] = iy;
    i[2] = -w * iy;
    i[3] = -(1.0 - w) * iy - i[0];
}

impl Unbuf {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let ix = |n: &str| HEX.iter().position(|x| *x == n).unwrap();
        let ch = (0..6).map(|k| (ix(HEX_IN[k]), ix(HEX_OUT[k]), crate::device::FdBlock::default())).collect();
        Ok(Box::new(Unbuf { nets: p.nets.clone(), ch, vcc: ix("VCC"), gnd: ix("GND"), gain: p.num("gain", 20.0), rout: p.num("rout", 300.0), sup: G2::default(), icc: p.num("icc", 2e-5) }))
    }
}

impl Device for Unbuf {
    fn setup(&mut self, s: &mut Setup) {
        let n = &self.nets;
        for (a, y, fd) in self.ch.iter_mut() {
            *fd = crate::device::FdBlock::new(s, &[n[*a], n[*y], n[self.vcc], n[self.gnd]]);
        }
        self.sup = G2::new(s, n[self.vcc], n[self.gnd]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let (g, r) = (self.gain, self.rout);
        for (_, _, fd) in self.ch.iter_mut() {
            fd.load(cx, |v, i| unbuf_i(g, r, v, i));
        }
        let v = self.sup.v(cx.x);
        let th = (v / 0.3).cr_tanh();
        let gq = self.icc * (1.0 - th * th) / 0.3;
        self.sup.conductance(cx, gq + 1e-9);
        self.sup.current(cx, self.icc * th - gq * v);
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let n = &self.nets;
        for (a, y, _) in &self.ch {
            let v = [x[n[*a]], x[n[*y]], x[n[self.vcc]], x[n[self.gnd]]];
            let mut i = [0.0; 4];
            unbuf_i(self.gain, self.rout, &v, &mut i);
            out[*a] += i[0];
            out[*y] += i[1];
            out[self.vcc] += i[2];
            out[self.gnd] += i[3];
        }
        let iq = self.icc * (self.sup.v(x) / 0.3).cr_tanh() + 1e-9 * self.sup.v(x);
        out[self.vcc] += iq;
        out[self.gnd] -= iq;
    }
}

#[cfg(test)]
mod reg_tests {
    use super::*;

    /// Drive a counter through (inputs, previous inputs) steps; returns the outputs after each.
    fn run(s: &CntSpec, c: &CntCfg, steps: &[u64]) -> Vec<u64> {
        let mut st = 0;
        let mut p = 0;
        steps
            .iter()
            .map(|&i| {
                let o = cnt_step(s, c, &mut st, i, p);
                p = i;
                o
            })
            .collect()
    }

    #[test]
    fn decoded_counter_4017() {
        // clk en(low) clr, ten decoded outputs
        let (s, _) = cnt_parse("cnt4_dec10_en_clr").unwrap();
        assert_eq!(s.pin_list(false).len(), 3 + 10);
        let c = CntCfg::of(&Part { id: "U1".into(), kind: "gate".into(), variant: Some("cnt4_dec10_en_clr".into()), pins: vec![], nets: vec![], p: Default::default() }, &s);
        assert_eq!(c.modulus, 10);
        let c = CntCfg { inv: 0b10, ..c };
        let (clk, en, clr) = (1u64, 2u64, 4u64);
        let o = run(&s, &c, &[0, clk, 0, clk, 0, clk | en, 0, clr, 0]);
        assert_eq!((o[0], o[1], o[3], o[5], o[7]), (1, 2, 4, 4, 1), "one-hot outputs; held while the enable pin is high; clear");
        // wraps after the tenth count
        let mut v = vec![0];
        for _ in 0..10 {
            v.extend([clk, 0]);
        }
        assert_eq!(run(&s, &c, &v).last().copied(), Some(1));
    }

    #[test]
    fn variants_and_pins() {
        let (s, p) = cnt_parse("cnt4_dn_en2_clr_ld_p").unwrap();
        assert!(p && s.dn && s.en == 2 && s.clr && s.ld && s.n == 4);
        let pins = s.pin_list(true);
        assert_eq!(pins.join(" "), "clk dn en en2 clr ld d0 d1 d2 d3 q0 q1 q2 q3 VCC GND");
        assert_eq!(gate_pins("cnt4_dn_en2_clr_ld_p").unwrap().len(), 16);
        assert!(cnt_parse("cnt17").is_none() && cnt_parse("cnt4_xx").is_none() && cnt_parse("sr8").is_none());
        let (r, _) = sr_parse("sr8_ser2_clr_last").unwrap();
        assert_eq!(r.pin_list(false).join(" "), "clk ser ser2 clr q qn");
        let (r, _) = sr_parse("sr8_ld_last_nq").unwrap();
        assert_eq!(r.pin_list(false).join(" "), "clk ser ld d0 d1 d2 d3 d4 d5 d6 d7 q");
        assert_eq!(gate_pins("sr8_ld_last_nq").unwrap().len(), 12);
        let (r, _) = sr_parse("sr4_sl_m2_clr").unwrap();
        assert_eq!(r.pin_list(false).join(" "), "clk ser sl s0 s1 clr d0 d1 d2 d3 q0 q1 q2 q3");
        assert_eq!(gate_pins("sr4_sl_m2_clr").unwrap().len(), 14);
    }

    #[test]
    fn decade_up_counter_wraps_at_ten() {
        let (s, _) = cnt_parse("cnt4").unwrap();
        let c = CntCfg { neg: false, modulus: 10, inv: 0, sclr: false, sld: false };
        let mut steps = vec![];
        for _ in 0..12 {
            steps.extend([1, 0]);
        }
        let o = run(&s, &c, &steps);
        let counts: Vec<u64> = o.iter().step_by(2).copied().collect();
        assert_eq!(counts, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2]);
        // unchanged at the falling edge
        assert!(o.chunks(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn falling_edge_binary_ripple_counter_with_async_clear() {
        let (s, _) = cnt_parse("cnt3_clr").unwrap();
        let c = CntCfg { neg: true, modulus: 8, inv: 0, sclr: false, sld: false };
        // inputs: bit 0 clk, bit 1 clr
        let o = run(&s, &c, &[1, 0, 1, 0, 1, 0, 0b11, 0b10, 0b00, 1, 0]);
        assert_eq!(o, vec![0, 1, 1, 2, 2, 3, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn up_down_counter_with_direction_pin_inverted_enable_and_sync_load() {
        // pins: clk ud en ld d0..d3; en and ld active low (inv bits 1 and 4), ud: 1 = up; synchronous load
        let (s, _) = cnt_parse("cnt4_ud_en_ld").unwrap();
        let c = CntCfg { neg: false, modulus: 16, inv: 0b10010, sclr: false, sld: true };
        let (clk, ud, en_off, ld_off) = (1u64, 2u64, 4u64, 8u64);
        let d = |x: u64| x << 4;
        // a sequence of (levels without the clock, whether to clock): outputs after each clock high
        let steps: &[(u64, bool)] = &[
            (en_off | d(5), true),          // load 5 (ld low)
            (en_off | d(9), false),         // data changes, no clock: sync load does nothing
            (ud | ld_off, true),            // up: 6
            (ld_off, true),                 // down: 5
            (ld_off, true),                 // down: 4
            (ud | en_off | ld_off, true),   // disabled: stays 4
            (ud | ld_off, true),            // up: 5
        ];
        let mut st = 0;
        let mut p = 0;
        let mut got = vec![];
        for &(lv, ck) in steps {
            cnt_step(&s, &c, &mut st, lv, p);
            p = lv;
            if ck {
                got.push(cnt_step(&s, &c, &mut st, lv | clk, p));
                p = lv | clk;
                cnt_step(&s, &c, &mut st, lv, p);
                p = lv;
            } else {
                got.push(st);
            }
        }
        assert_eq!(got, vec![5, 5, 6, 5, 4, 4, 5]);
    }

    #[test]
    fn dual_clock_counter_counts_on_the_clock_with_the_other_one_high() {
        // pins: clk(up) dn clr (async, active high); both clocks idle high
        let (s, _) = cnt_parse("cnt4_dn_clr").unwrap();
        let c = CntCfg { neg: false, modulus: 16, inv: 0, sclr: false, sld: false };
        let (up, dn, clr) = (1u64, 2u64, 4u64);
        let o = run(&s, &c, &[up | dn, dn, up | dn, dn, up | dn, up, up | dn, 0, up, up | clr, up | dn]);
        // the first step rises from 0 (counts 1); up pulse: 2; up pulse: 3; dn pulse (dn low, then rising with up high): 2
        assert_eq!((o[0], o[2], o[4], o[6]), (1, 2, 3, 2));
        // the clock rises while dn is low: ignored
        assert_eq!(o[8], 2);
        // clear (active high) is asynchronous
        assert_eq!(o[9], 0);
    }

    #[test]
    fn two_enables_and_a_sync_clear_with_priority_over_the_enable() {
        // clk en en2 clr: sync clear (active high)
        let (s, _) = cnt_parse("cnt4_en2_clr").unwrap();
        let c = CntCfg { neg: false, modulus: 16, inv: 0, sclr: true, sld: false };
        let (clk, en, en2, clr) = (1u64, 2u64, 4u64, 8u64);
        let o = run(&s, &c, &[en | en2, en | en2 | clk, en | en2, en | clk, en | en2, en | en2 | clk, en | en2 | clr, en | en2 | clr | clk]);
        assert_eq!((o[1], o[3], o[5], o[6], o[7]), (1, 1, 2, 2, 0));
    }

    #[test]
    fn shift_register_164_with_two_serial_inputs_and_async_clear() {
        // clk ser ser2 clr(active low via inv bit 1)
        let (s, _) = sr_parse("sr4_ser2_clr").unwrap();
        let c = SrCfg { inv: 0b10, ..Default::default() };
        let mut st = 0;
        let mut p = 0;
        let mut go = |i: u64| {
            let o = sr_step(&s, &c, &mut st, i, p);
            p = i;
            o
        };
        let (clk, ser, ser2, clr_n) = (1, 2, 4, 8);
        go(clr_n);
        assert_eq!(go(clr_n | ser | ser2 | clk), 0b0001);
        go(clr_n | ser | ser2);
        assert_eq!(go(clr_n | ser | clk), 0b0010, "ser2 low: a zero enters");
        go(clr_n | ser);
        assert_eq!(go(clr_n | ser | ser2 | clk), 0b0101);
        assert_eq!(go(0), 0, "clear active (low)");
    }

    #[test]
    fn universal_shift_register_modes_and_last_stage_outputs() {
        // 194-like: clk ser sl s0 s1 clr d0..d3
        let (s, _) = sr_parse("sr4_sl_m2_clr").unwrap();
        let c = SrCfg { inv: 0b10, ..Default::default() };
        let mut st = 0;
        let mut p = 0;
        let mut go = |i: u64| {
            let o = sr_step(&s, &c, &mut st, i, p);
            p = i;
            o
        };
        let (clk, ser, sl, s0, s1, clr_n) = (1, 2, 4, 8, 16, 32);
        let d = |x: u64| x << 6;
        go(clr_n);
        // load 0b1001 (s1 s0 = 11)
        go(clr_n | s0 | s1 | d(0b1001));
        assert_eq!(go(clr_n | s0 | s1 | d(0b1001) | clk), 0b1001);
        // hold (00)
        go(clr_n);
        assert_eq!(go(clr_n | clk), 0b1001);
        // shift right with ser = 0: stage k+1 <- stage k
        go(clr_n | s0);
        assert_eq!(go(clr_n | s0 | clk), 0b0010);
        // shift left (s1 = 1) with sl = 1
        go(clr_n | s1 | sl);
        assert_eq!(go(clr_n | s1 | sl | clk), 0b1001);
        let _ = ser;
        // last-stage outputs
        let (l, _) = sr_parse("sr4_last").unwrap();
        let mut st2 = 0b1000;
        let o = sr_step(&l, &SrCfg::default(), &mut st2, 0, 0);
        assert_eq!(o, 0b01);
    }
    /// Drives `sr_step` with a sequence of input words and returns the outputs.
    fn drive(s: &SrSpec, c: &SrCfg, steps: &[u64]) -> Vec<u64> {
        let (mut st, mut p) = (0u64, 0u64);
        steps
            .iter()
            .map(|&i| {
                let o = sr_step(s, c, &mut st, i, p);
                p = i;
                o
            })
            .collect()
    }

    #[test]
    fn output_latch_register_595() {
        // pins: clk ser clr(low) lclk oe(low) q0..q7 qs
        let (s, _) = sr_parse("sr8_clr_lat_oe_qs").unwrap();
        assert_eq!(s.pin_list(false), vec!["clk", "ser", "clr", "lclk", "oe", "q0", "q1", "q2", "q3", "q4", "q5", "q6", "q7", "qs"]);
        let c = SrCfg { inv: 0b10010, ..Default::default() };
        let (clk, ser, clr_n, lclk, oe_n) = (1u64, 2u64, 4u64, 8u64, 16u64);
        let (idle, _) = (clr_n, 0);
        // clear, then shift three ones: the outputs (the storage register) stay 0 until the storage clock
        let mut v = vec![idle];
        for _ in 0..3 {
            v.extend([idle | ser, idle | ser | clk]);
        }
        v.extend([idle | ser, idle | ser | lclk, idle | ser]);
        let o = drive(&s, &c, &v);
        assert_eq!(o[6], 0, "outputs wait for the storage clock");
        assert_eq!(o[8] & 0xff, 0b111, "storage clock copies the shift register");
        // the serial output is the last stage: eight ones in and it goes high
        let mut v = vec![idle];
        for _ in 0..8 {
            v.extend([idle | ser, idle | ser | clk]);
        }
        let o = drive(&s, &c, &v);
        assert_eq!(o.last().unwrap() >> 8, 1, "qs follows stage 7");
        assert_eq!(o.last().unwrap() & 0xff, 0);
        // output enable high (disabled): the outputs read 0 and the enable function says so
        let mut st = 0;
        let o = sr_step(&s, &c, &mut st, idle | ser | oe_n, 0);
        assert_eq!(o & 0xff, 0);
        assert!(!sr_oe(&s, &c, idle | oe_n) && sr_oe(&s, &c, idle));
        // simultaneous shift and storage clock: the register stores the value before the shift unless `lpost`
        let two = |c: &SrCfg| drive(&s, c, &[idle, idle | ser, idle | ser | clk, idle | ser, idle | ser | clk | lclk]);
        assert_eq!(two(&c)[4] & 0xff, 0b01, "pre-shift value: the first shifted one");
        let post = SrCfg { lpost: true, ..c };
        assert_eq!(two(&post)[4] & 0xff, 0b11);
    }

    #[test]
    fn strobe_register_4094_follows_while_the_strobe_is_high() {
        let (s, _) = sr_parse("sr4_lat_qs").unwrap();
        let c = SrCfg { ltrans: true, ..Default::default() };
        let (clk, ser, lclk) = (1u64, 2u64, 4u64);
        let o = drive(&s, &c, &[0, ser, ser | clk, ser | clk | lclk, ser | lclk, 0, ser, ser | clk, ser | clk | lclk]);
        assert_eq!(o[3] & 0xf, 0b0001, "strobe high: the register follows");
        assert_eq!(o[5] & 0xf, 0b0001, "strobe low: it holds");
        assert_eq!(o[7] & 0xf, 0b0001, "a shift while the strobe is low does not show");
        assert_eq!(o[8] & 0xf, 0b0011);
    }

    #[test]
    fn jk_first_stage_with_parallel_load_195() {
        // pins: clk ser(J) kb(K-bar) clr(low) ld(low) d0..d3
        let (s, _) = sr_parse("sr4_jk_clr_ld").unwrap();
        let c = SrCfg { inv: 0b110, sld: true, ..Default::default() };
        let (clk, j, kb, clr_n, ld_n) = (1u64, 2u64, 4u64, 8u64, 16u64);
        let h = clr_n | ld_n;
        // J = 1, K-bar = 1: set; J = 1, K-bar = 0: toggle; J = 0, K-bar = 0: reset; J = 0, K-bar = 1: hold
        let o = drive(&s, &c, &[h, h | j | kb, h | j | kb | clk, h | j, h | j | clk, h | clk, h | kb, h | kb | clk, h | j | kb, h | j | kb | clk]);
        let q0 = |k: usize| o[k] & 1;
        assert_eq!((q0(2), q0(4), q0(5), q0(7), q0(9)), (1, 0, 0, 0, 1));
        // load is synchronous with the clock when `sld`
        let d = |x: u64| x << 5;
        let o = drive(&s, &c, &[clr_n | d(0b1010), clr_n | d(0b1010) | clk]);
        assert_eq!(o[1], 0b1010);
    }

    #[test]
    fn input_register_597_loads_the_shift_register_from_the_storage_register() {
        // pins: clk ser ld(low) lclk d0..d3 q
        let (s, _) = sr_parse("sr4_il_ld_last_nq").unwrap();
        assert_eq!(s.pin_list(false), vec!["clk", "ser", "ld", "lclk", "d0", "d1", "d2", "d3", "q"]);
        let c = SrCfg { inv: 0b100, ..Default::default() };
        let (_clk, _ser, ld_n, lclk) = (1u64, 2u64, 4u64, 8u64);
        let d = |x: u64| x << 4;
        // the data go into the storage register on its clock; a load (ld low) then takes them from there, not from the pins
        let o = drive(&s, &c, &[ld_n | d(0b1000), ld_n | d(0b1000) | lclk, ld_n | d(0b1000), d(0b0000), ld_n | d(0b0000)]);
        assert_eq!((o[2], o[3]), (0, 1), "asynchronous load from the storage register: q is stage 3");
    }

    #[test]
    fn clock_inhibit_can_leave_the_load_alone() {
        // 166-like: clk en ser ld(low) d0..d3, last stage out
        let (s, _) = sr_parse("sr4_en_ld_last_nq").unwrap();
        let (clk, en, ld_n) = (1u64, 2u64, 8u64);
        let d = |x: u64| x << 4;
        let inh = SrCfg { inv: 0b101, sld: true, ..Default::default() };
        // inhibit active (en high, inverted), load asserted: the standard gate holds
        let o = drive(&s, &inh, &[en | d(0b1000), en | d(0b1000) | clk]);
        assert_eq!(o[1], 0);
        let free = SrCfg { inhl: true, ..inh };
        let o = drive(&s, &free, &[en | d(0b1000), en | d(0b1000) | clk]);
        assert_eq!(o[1], 1);
        let _ = ld_n;
    }
}

#[cfg(test)]
mod lut_tests {
    use super::*;

    fn gate(tt: serde_json::Value) -> Part {
        let mut p = serde_json::Map::new();
        p.insert("tt".into(), tt);
        Part { id: "U1".into(), kind: "gate".into(), variant: Some("lut2x2".into()), pins: vec![], nets: vec![], p }
    }

    #[test]
    fn a_bad_hex_digit_is_refused_not_read_as_zero() {
        assert_eq!(hex_words("4f"), Some(vec![0xf4]));
        assert!(hex_words("zz").is_none());
        let d = lut_words(&gate(serde_json::json!("zz")), "tt").unwrap_err();
        assert_eq!(d.code, crate::diag::codes::E_PARAM);
        assert!(d.message.contains("U1") && d.message.contains("tt"), "{}", d.message);
        // a value that is not text at all is refused too
        assert!(lut_words(&gate(serde_json::json!(12)), "tt").is_err());
        // absent and an emptied field keep the all-zero table (class a)
        let empty = Part { id: "U1".into(), kind: "gate".into(), variant: None, pins: vec![], nets: vec![], p: Default::default() };
        assert!(lut_words(&empty, "tt").unwrap().is_empty());
        assert!(lut_words(&gate(serde_json::json!("")), "tt").unwrap().is_empty());
    }
}
