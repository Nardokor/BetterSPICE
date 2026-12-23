//! Counters and shift registers of the multi-pin family (`bspice models equiv --family multi`): binary, decade, up / down and
//! dual-clock counters (160 .. 163, 168 / 169, 190 .. 193, 4510 / 4516, 4024 / 4040 / 393 ripple counters ...) and shift registers
//! (164, 165 / 166, 194 ...). They map onto the engine's `gate` variants `cnt<N>` and `sr<N>` (`devices/ext/digital.rs`).
//!
//! Every mapping is measured in ngspice: one transient drives the pins with pseudo-random controls and data, 2 us per slot (the
//! controls change early in the slot, the clock pulses in the middle) and the outputs are sampled before and after the clock
//! pulse of every slot. The same events are then replayed on the engine's own step function (`cnt_step` / `sr_step`) for every
//! reading of the pins (clock edge, modulus, synchronous or asynchronous clear and load, polarity of every control); the part
//! maps when one reading reproduces every sample. Pins the unit has no counterpart for (carry, borrow, terminal count) are left
//! open in the bench and in the live block, and the record says so.

use crate::fit_error::FitError;
use super::*;
use bs_engine::devices::ext::digital::{cnt_step, sr_oe, sr_step, CntCfg, CntSpec, SrCfg, SrSpec};

/// What a pin does in a counter or shift register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RR {
    Clk,
    Dn,
    Ud,
    En,
    En2,
    Clr,
    Ld,
    Data,
    Ser,
    Ser2,
    Sl,
    S0,
    S1,
    /// storage clock (595 RCLK, 4094 STROBE, 597 input-register clock)
    Lclk,
    /// clear of the storage register alone (594 RCLR)
    Lclr,
    /// output enable of the storage register
    Oe,
    /// K-bar of a JK first stage (195)
    Kb,
}

/// One input of the engine unit: its role, the subcircuit pin, and whether the pin name says active low (enable: enabled when low).
#[derive(Clone, Debug, PartialEq)]
pub struct RIn {
    pub role: RR,
    pub pin: usize,
    pub low: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegSpec {
    Cnt(CntSpec),
    Sr(SrSpec),
}

/// A reading of the pins as a counter or a shift register.
#[derive(Clone, Debug, PartialEq)]
pub struct RegPins {
    pub spec: RegSpec,
    /// inputs in the engine unit's pin order (clk first)
    pub ins: Vec<RIn>,
    /// outputs in the engine unit's pin order
    pub outs: Vec<usize>,
    /// outputs the unit has no counterpart for (carry out, borrow, terminal count, the other outputs of a `last` register)
    pub open: Vec<usize>,
    /// the bench's clock idle level when it is not the default (see `idle_high`)
    pub hi: Option<bool>,
}

impl RegPins {
    /// Does the clock idle high (the pulse is a low pulse)? Two-clock counters (the other clock must be high) and registers with mode
    /// pins S0 / S1, which a datasheet lets change only while the clock is high.
    fn idle_high(&self) -> bool {
        self.clock_count() == 2 || self.hi.unwrap_or_else(|| self.ins.iter().any(|x| x.role == RR::S0) || matches!(self.spec, RegSpec::Sr(r) if r.en))
    }
    fn clock_count(&self) -> usize {
        self.ins.iter().filter(|x| matches!(x.role, RR::Clk | RR::Dn)).count()
    }
}

// ------------------------------------------------------------------------------------------------------ pin names

/// Uppercase name without a `_I` / `_O` suffix and without underscores.
fn norm(n: &str) -> String {
    let mut s = n.trim().to_ascii_uppercase().replace('\'', "S");
    for suf in ["_I", "_O"] {
        if s.len() > 3 && s.ends_with(suf) {
            s.truncate(s.len() - 2);
        }
    }
    s.replace(['_', ' '], "")
}

/// The base word of a control pin and whether the name marks it active low (`CLRBAR`, `_CTEN`, `/clr_bar`, `LOADBAR`, `CLRB`).
fn word(n: &str) -> (String, bool) {
    let mut s = n.trim().to_ascii_uppercase().replace('\'', "S");
    for suf in ["_I", "_O"] {
        if s.len() > 3 && s.ends_with(suf) {
            s.truncate(s.len() - 2);
        }
    }
    let mut low = false;
    while s.starts_with(['/', '~', '_']) {
        low = true;
        s.remove(0);
    }
    let mut s = s.replace(['_', ' ', '/', '-'], "");
    if s.contains("BAR") {
        low = true;
        s = s.replace("BAR", "");
    }
    (s, low)
}

/// Role of a control pin from its (base) word; the flag is the extra active-low reading of a trailing `N` / `B` or a leading `N`.
fn control(w: &str, shift: bool) -> Option<(RR, bool, bool)> {
    let known = |w: &str| -> Option<(RR, bool)> {
        Some(match w {
            "CLK" | "CP" | "CLOCK" | "CK" | "CLKI" | "CPU" | "UP" | "CLK1" | "CP0" | "CPUP" | "CLKA" | "CKA" | "CLKUP" | "CPA" | "CKI" | "CPI" | "CLOCKUP" | "CPUPCLK" | "CPN" | "SHCP" | "SRCK" | "SRCLK" | "SHCLK" | "SCK" | "SRCP" | "SCLK" => (RR::Clk, false),
            "STCP" | "RCK" | "RCLK" | "LTCLK" | "STR" | "STROBE" | "STCLK" | "LCLK" | "RCP" | "LATCHCLK" | "LE" => (RR::Lclk, false),
            "RCLR" | "RCLEAR" | "RRST" | "RMR" => (RR::Lclr, false),
            "OE" | "OUTENAB" | "OUTEN" | "OEN" | "OUTPUTENABLE" | "G" => (RR::Oe, false),
            "K" => (RR::Kb, false),
            "CP1" => (RR::En, true),
            "CPD" | "DOWN" | "DN" | "CLKDN" | "CPDN" | "CPDOWN" | "DOWNCLK" | "CLKDOWN" | "CLOCKDOWN" => (RR::Dn, false),
            "UD" | "DU" | "UPDN" | "DNUP" | "UPDOWN" | "DOWNUP" | "UPDWN" | "UPDOWNSEL" | "BINARYDECADE" => (RR::Ud, false),
            "CLR" | "CLEAR" | "MR" | "RESET" | "RST" | "R" | "CD" | "RD" | "CL" | "MCLR" | "CLRN" | "RS" | "SRCLR" | "SHR" | "SHRST" | "SRRST" | "SRCLEAR" => (RR::Clr, false),
            "LOAD" | "LD" | "SHLD" | "PE" | "PL" | "PLOAD" | "PRESETENABLE" | "PSENABLE" | "PREENAB" | "LDN" | "PRESETEN" | "SSPL" | "SRLOAD" => (RR::Ld, false),
            "ENP" | "ENT" | "CEP" | "CET" | "CE" | "CTEN" | "EN" | "ENABLE" | "ENABP" | "ENABT" | "CIN" | "CLKEN" | "CARRYIN" | "CI" | "ENA" | "CEN" => (RR::En, false),
            "CLKINH" | "INH" | "CLKINHIBIT" | "INHIBIT" | "CLKINH1" => (RR::En, true),
            "SER" | "SERIN" | "SI" | "DS" | "DSR" | "DSA" | "DS1" | "SERA" | "DIN" | "SERIAL" | "SERIALIN" | "J" | "SA" | "DATA" => (RR::Ser, false),
            "DSB" | "DS2" | "SERB" => (RR::Ser2, false),
            "SL" | "DSL" | "SLSER" | "SERL" => (RR::Sl, false),
            "S0" => (RR::S0, false),
            "S1" => (RR::S1, false),
            _ => return None,
        })
    };
    let mut cands: Vec<(String, bool)> = vec![(w.to_string(), false)];
    if let Some(r) = w.strip_prefix('N') {
        cands.push((r.to_string(), true));
    }
    for suf in ['N', 'B'] {
        if let Some(r) = w.strip_suffix(suf) {
            cands.push((r.to_string(), true));
        }
    }
    for (c, low) in cands {
        let mut w2 = c.as_str();
        // 74160: SR is a synchronous reset in a counter and the serial input of a universal shift register
        if w2 == "SR" {
            w2 = if shift { "SER" } else { "CLR" };
        }
        if w2 == "SRSER" || w2 == "SLSER" {
            w2 = if w2 == "SRSER" { "SER" } else { "SL" };
        }
        if let Some((r, l)) = known(w2) {
            return Some((r, low || l, true));
        }
    }
    None
}

/// Outputs that are carry-like and left open.
fn is_carry(w: &str) -> bool {
    matches!(
        w,
        "O59" | "Q59" | "O47" | "Q47" | "RCO" | "TC" | "CO" | "BO" | "MAXMIN" | "TCU" | "TCD" | "CARRY" | "BORROW" | "COUT" | "RC" | "MAX" | "MIN" | "TCUP" | "TCDN" | "CARRYOUT" | "CARRYOUTBAR" | "RIPPLECARRY" | "COBAR" | "BOBAR" | "CARRYOUTN" | "ZERO" | "CF" | "QS" | "QSPRIME" | "SQH"
    )
}

/// Index of the pin whose normalised name is `name` (None when none or several).
fn pin_of(u: &[String], name: &str) -> Option<usize> {
    let hits: Vec<usize> = u.iter().enumerate().filter(|(_, n)| n.as_str() == name).map(|(i, _)| i).collect();
    (hits.len() == 1).then(|| hits[0])
}

/// The names `pre` + A, B, C ... / 0, 1, 2 ... / 1, 2, 3 ... (three styles) as the pins of the longest series that starts at the first name.
fn series(u: &[String], pre: &str, max: usize) -> Vec<Vec<usize>> {
    let mut out = vec![];
    for style in 0..3 {
        let mut run = vec![];
        for k in 0..max.min(26) {
            let name = match style {
                0 => format!("{pre}{}", (b'A' + k as u8) as char),
                1 => format!("{pre}{k}"),
                _ => format!("{pre}{}", k + 1),
            };
            match pin_of(u, &name) {
                Some(p) => run.push(p),
                None => break,
            }
        }
        out.push(run);
    }
    out
}

/// The longest output series Q.. (>= 2 stages): letters first on a tie.
fn out_series(u: &[String]) -> Option<Vec<usize>> {
    let mut s = series(u, "Q", 20);
    s.extend(series(u, "QP", 20));
    s.extend(series(u, "O", 20));
    let best = s.iter().map(|r| r.len()).max()?;
    if best < 2 {
        return None;
    }
    s.into_iter().find(|r| r.len() == best)
}

/// A series of exactly `n` data pins (A..D, P0..P3, D0..D3, DATAA.., JAM1.., I0..).
fn data_series(u: &[String], n: usize, avoid: &[usize]) -> Option<Vec<usize>> {
    for pre in ["", "P", "D", "DATA", "JAM", "I", "DI", "IN", "PD"] {
        for r in series(u, pre, n) {
            if r.len() == n && r.iter().all(|k| !avoid.contains(k)) {
                return Some(r);
            }
        }
    }
    None
}

fn skip_pin(n: &str) -> bool {
    matches!(role(n), Role::Supply | Role::Ground) || is_nc_name(n)
}

// ------------------------------------------------------------------------------------------------------ pin readings

/// Every reading of the pin names as a counter or a shift register (empty when neither).
pub fn reg_pins(names: &[String]) -> Vec<RegPins> {
    // a package listed as one unit with the unit number in every name (`1CLK 1CLR 1QA ..`): the names without it
    let signals: Vec<usize> = (0..names.len()).filter(|&k| !skip_pin(&names[k])).collect();
    if signals.len() >= 3 && signals.iter().all(|&k| names[k].starts_with('1') && names[k].len() > 1) {
        let stripped: Vec<String> = names.iter().enumerate().map(|(k, n)| if signals.contains(&k) { n[1..].to_string() } else { n.clone() }).collect();
        return reg_pins(&stripped);
    }
    // the same with a unit letter at the end (`CPA MRA Q0A ..`, `CLKA ENAA RSTA Q1A ..`)
    if signals.len() >= 3 && signals.iter().all(|&k| names[k].len() > 2 && names[k].to_ascii_uppercase().ends_with('A') && names[k][..names[k].len() - 1].chars().all(|c| c.is_ascii_alphanumeric())) && !signals.iter().any(|&k| names[k].eq_ignore_ascii_case("QA")) {
        let stripped: Vec<String> = names.iter().enumerate().map(|(k, n)| if signals.contains(&k) { n[..n.len() - 1].to_string() } else { n.clone() }).collect();
        return reg_pins(&stripped);
    }
    let mut v = vec![];
    if let Some(c) = cnt_reading(names, false) {
        v.push(c);
    }
    if let Some(c) = cnt_reading(names, true) {
        v.push(c);
    }
    // a latched register has one or two serial outputs (QS / QS', QS1 / QS2): the first one the pins name is tried first
    for pick in 0..serial_outs(names).len().max(1) {
        if let Some(s) = sr_reading(names, pick, None) {
            v.push(s);
        } else {
            // a shift register with only its last stage brought out and no parallel data (74LS91: A B CLK QH
            // QHBAR): the pin names do not say how many stages it has, so the bench decides between the common
            // sizes (the same stimulus, replayed on the engine, only matches the real length)
            for n in [8usize, 16, 4, 2] {
                if let Some(s) = sr_reading(names, pick, Some(n)) {
                    v.push(s);
                }
            }
        }
    }
    v
}

fn cnt_reading(names: &[String], dec: bool) -> Option<RegPins> {
    let u: Vec<String> = names.iter().map(|n| norm(n)).collect();
    let qs = out_series(&u)?;
    if qs.len() > 16 || (dec && !(5..=10).contains(&qs.len())) {
        return None;
    }
    // decoded outputs (4017 / 4022): n counter bits behind len() one-hot outputs
    let n = if dec { (usize::BITS - (qs.len() - 1).leading_zeros()) as usize } else { qs.len() };
    let mut roles: Vec<(RR, usize, bool)> = vec![];
    let mut open = vec![];
    let mut data: Vec<usize> = vec![];
    // the data pins first: a series of n names that are not used otherwise
    let has_ld = names.iter().enumerate().any(|(k, nm)| !qs.contains(&k) && !skip_pin(nm) && control(&word(nm).0, false).is_some_and(|c| c.0 == RR::Ld));
    if has_ld {
        if dec {
            return None;
        }
        data = data_series(&u, n, &qs)?;
    }
    for (k, nm) in names.iter().enumerate() {
        if qs.contains(&k) || data.contains(&k) || skip_pin(nm) {
            continue;
        }
        let (w, low) = word(nm);
        if is_carry(&w) {
            open.push(k);
            continue;
        }
        // 74393 / 7493: the clock input is called A when no pin is named like a clock
        let has_clk = names.iter().any(|n| control(&word(n).0, false).is_some_and(|c| c.0 == RR::Clk));
        let (r, l, _) = match control(&w, false) {
            Some(c) => c,
            None if w == "A" && !has_clk => (RR::Clk, false, true),
            None => return None,
        };
        roles.push((r, k, low || l));
    }
    // a counter has no serial input and no mode pins
    if roles.iter().any(|x| matches!(x.0, RR::Ser | RR::Ser2 | RR::Sl | RR::S0 | RR::S1 | RR::Lclk | RR::Lclr | RR::Oe | RR::Kb)) {
        return None;
    }
    let find = |r: RR| -> Vec<(usize, bool)> { roles.iter().filter(|x| x.0 == r).map(|x| (x.1, x.2)).collect() };
    let (clk, dn, ud, en, clr, ld) = (find(RR::Clk), find(RR::Dn), find(RR::Ud), find(RR::En), find(RR::Clr), find(RR::Ld));
    if clk.len() != 1 || dn.len() > 1 || ud.len() > 1 || en.len() > 2 || clr.len() > 1 || ld.len() > 1 || (ud.len() == 1 && dn.len() == 1) {
        return None;
    }
    if (ld.len() == 1) != has_ld {
        return None;
    }
    let spec = CntSpec { n: n as u32, dn: dn.len() == 1, ud: ud.len() == 1, en: en.len() as u32, clr: clr.len() == 1, ld: ld.len() == 1, dec: if dec { qs.len() as u32 } else { 0 } };
    if dec && (spec.dn || spec.ud) {
        return None;
    }
    let mut ins = vec![RIn { role: RR::Clk, pin: clk[0].0, low: clk[0].1 }];
    for (r, v) in [(RR::Dn, &dn), (RR::Ud, &ud)] {
        if let Some(&(p, l)) = v.first() {
            ins.push(RIn { role: r, pin: p, low: l });
        }
    }
    for (i, &(p, l)) in en.iter().enumerate() {
        ins.push(RIn { role: if i == 0 { RR::En } else { RR::En2 }, pin: p, low: l });
    }
    for (r, v) in [(RR::Clr, &clr), (RR::Ld, &ld)] {
        if let Some(&(p, l)) = v.first() {
            ins.push(RIn { role: r, pin: p, low: l });
        }
    }
    for &p in &data {
        ins.push(RIn { role: RR::Data, pin: p, low: false });
    }
    Some(RegPins { spec: RegSpec::Cnt(spec), ins, outs: qs, open, hi: None })
}

/// The serial-output pins of a latched register (QS, QHS, SQH, Q7S, QS1 / QS2, QS-prime).
fn serial_outs(names: &[String]) -> Vec<usize> {
    names.iter().enumerate().filter(|(_, n)| !skip_pin(n) && matches!(word(n).0.as_str(), "QS" | "QHS" | "SQH" | "Q7S" | "QS1" | "QSPRIME" | "QS2" | "QSS")).map(|(k, _)| k).collect()
}

/// `pick`: which of the serial outputs is the unit's `qs` (the others stay open). `force_n`: the number of stages
/// when the pins do not give it (a last-stage-only register with no data pins).
fn sr_reading(names: &[String], pick: usize, force_n: Option<usize>) -> Option<RegPins> {
    let u: Vec<String> = names.iter().map(|n| norm(n)).collect();
    let words: Vec<(String, bool)> = names.iter().map(|n| word(n)).collect();
    let serial = serial_outs(names);
    // outputs: a series Q.. (>= 2 stages), or the last stage alone (QH / Q7 with a complement)
    let mut open = vec![];
    let (mut outs, last) = match out_series(&u) {
        Some(q) => (q, false),
        None => {
            let mut found = None;
            for a in ["QH", "Q7", "Q8", "Q", "QS"] {
                let cmp_b = format!("{a}B");
                let hits: Vec<(usize, bool)> = (0..names.len())
                    .filter(|&k| !skip_pin(&names[k]))
                    .filter_map(|k| {
                        let (w, low) = &words[k];
                        if w == a {
                            Some((k, *low))
                        } else if *w == cmp_b || *w == format!("{a}N") {
                            Some((k, true))
                        } else {
                            None
                        }
                    })
                    .collect();
                if hits.len() == 2 && hits[0].1 != hits[1].1 {
                    let (q, qn) = if hits[0].1 { (hits[1].0, hits[0].0) } else { (hits[0].0, hits[1].0) };
                    found = Some(vec![q, qn]);
                    break;
                }
                // 166: the last stage only
                if hits.len() == 1 && !hits[0].1 {
                    found = Some(vec![hits[0].0]);
                    break;
                }
            }
            (found?, true)
        }
    };
    let has_mode = names.iter().any(|n| matches!(word(n).0.as_str(), "S0" | "S1"));
    let stage_pins: Vec<usize> = outs.clone();
    let mut roles: Vec<(RR, usize, bool)> = vec![];
    let mut data_n = if last { None } else { Some(outs.len()) };
    // data pins: n of them (last-stage registers: 8 by the size of the series A..H)
    let mut data: Vec<usize> = vec![];
    let has_role = |r: RR| names.iter().enumerate().any(|(k, nm)| !stage_pins.contains(&k) && !skip_pin(nm) && control(&word(nm).0, true).is_some_and(|c| c.0 == r));
    let has_ld = has_role(RR::Ld);
    let has_lclk = has_role(RR::Lclk);
    // a last-stage register with a storage clock and no load pin: the parallel data go into the input register (597)
    if has_ld || has_mode || (last && has_lclk) {
        if last {
            data_n = [8usize, 4, 16].into_iter().find(|&n| data_series(&u, n, &stage_pins).is_some());
        }
        if let Some(n) = data_n {
            data = data_series(&u, n, &stage_pins).unwrap_or_default();
        }
        if data.is_empty() {
            return None;
        }
    }
    let n_stage = if last {
        match force_n {
            Some(n) => n,
            // a last-stage-only register with serial inputs and no parallel data: its length is not in the names
            None if data.is_empty() && !has_ld && !has_mode && !has_lclk => 0,
            None => data.len(),
        }
    } else {
        outs.len()
    };
    if n_stage < 2 {
        return None;
    }
    // the serial output of a latched register (the register's last stage, ahead of the storage register)
    let mut qs_pin = None;
    if !last && has_lclk && !serial.is_empty() {
        qs_pin = Some(serial[pick.min(serial.len() - 1)]);
    }
    for (k, nm) in names.iter().enumerate() {
        if stage_pins.contains(&k) || data.contains(&k) || skip_pin(nm) || qs_pin == Some(k) {
            continue;
        }
        let (w, low) = &words[k];
        if is_carry(w) || serial.contains(&k) || (!last && stage_pins.last().is_some_and(|&q| (*low && words[q].0 == *w) || *w == format!("{}B", words[q].0) || *w == format!("{}N", words[q].0))) {
            open.push(k);
            continue;
        }
        // 164: A and B are the serial inputs (no parallel data); DSA / DSB likewise; 4094: D is the serial input
        if data.is_empty() && (w == "A" || w == "B" || w == "D") {
            roles.push((if w == "B" { RR::Ser2 } else { RR::Ser }, k, false));
            continue;
        }
        let (r, l, _) = control(w, has_mode)?;
        roles.push((r, k, *low || l));
    }
    if roles.iter().any(|x| matches!(x.0, RR::Dn | RR::Ud | RR::En2)) {
        return None;
    }
    let find = |r: RR| -> Vec<(usize, bool)> { roles.iter().filter(|x| x.0 == r).map(|x| (x.1, x.2)).collect() };
    let (clk, en, ser, ser2, sl, s0, s1, clr, ld) = (find(RR::Clk), find(RR::En), find(RR::Ser), find(RR::Ser2), find(RR::Sl), find(RR::S0), find(RR::S1), find(RR::Clr), find(RR::Ld));
    let (lclk, lclr, oe, kb) = (find(RR::Lclk), find(RR::Lclr), find(RR::Oe), find(RR::Kb));
    // a counter-like part (no serial input) is not a shift register
    if ser.len() != 1 || clk.len() != 1 || en.len() > 1 || ser2.len() > 1 || sl.len() > 1 || s0.len() != s1.len() || s0.len() > 1 || clr.len() > 1 || ld.len() > 1 {
        return None;
    }
    if lclk.len() > 1 || lclr.len() > 1 || oe.len() > 1 || kb.len() > 1 || (kb.len() == 1 && (ser2.len() == 1 || sl.len() == 1 || s0.len() == 1)) {
        return None;
    }
    // storage register: output side (series outputs) or input side (last stage only, with data pins)
    let (lat, il) = (lclk.len() == 1 && !last, lclk.len() == 1 && last);
    if (lclr.len() == 1 || oe.len() == 1) && !lat {
        return None;
    }
    if il && data.is_empty() {
        return None;
    }
    if s0.len() == 1 && sl.is_empty() && ld.is_empty() && data.is_empty() {
        return None;
    }
    if lat && (ld.len() == 1 || s0.len() == 1) {
        return None;
    }
    let spec = SrSpec {
        n: n_stage as u32,
        ser2: ser2.len() == 1,
        sl: sl.len() == 1,
        m2: s0.len() == 1,
        en: en.len() == 1,
        clr: clr.len() == 1,
        ld: ld.len() == 1,
        last,
        nq: last && outs.len() == 1,
        kb: kb.len() == 1,
        lat,
        il,
        lclr: lclr.len() == 1,
        oe: oe.len() == 1,
        qs: lat && qs_pin.is_some(),
    };
    if ((spec.ld || spec.m2 || spec.il) && data.len() != n_stage) || (spec.n < 2) {
        return None;
    }
    let mut ins = vec![RIn { role: RR::Clk, pin: clk[0].0, low: clk[0].1 }];
    let mut push = |r: RR, v: &Vec<(usize, bool)>| {
        if let Some(&(p, l)) = v.first() {
            ins.push(RIn { role: r, pin: p, low: l });
        }
    };
    push(RR::En, &en);
    push(RR::Ser, &ser);
    push(RR::Ser2, &ser2);
    push(RR::Sl, &sl);
    push(RR::Kb, &kb);
    push(RR::S0, &s0);
    push(RR::S1, &s1);
    push(RR::Clr, &clr);
    push(RR::Ld, &ld);
    push(RR::Lclk, &lclk);
    push(RR::Lclr, &lclr);
    push(RR::Oe, &oe);
    if spec.ld || spec.m2 || spec.il {
        for &p in &data {
            ins.push(RIn { role: RR::Data, pin: p, low: false });
        }
    }
    if spec.qs {
        outs.push(qs_pin.unwrap());
    }
    for &k in &serial {
        if Some(k) != qs_pin && !open.contains(&k) && !stage_pins.contains(&k) {
            open.push(k);
        }
    }
    Some(RegPins { spec: RegSpec::Sr(spec), ins, outs, open, hi: None })
}

// ------------------------------------------------------------------------------------------------------ the bench

const SLOT: f64 = 2e-6;
const NSLOT: usize = 72;
const TR: f64 = 2e-9;

/// A small deterministic generator (xorshift).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x >> 11
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The stimulus of one run: for every slot the physical level of every input pin (engine input order, the clocks' idle level at
/// 0 / 1), and the clock that pulses.
struct Stim {
    levels: Vec<Vec<bool>>,
    /// 0 = the first clock, 1 = the second clock (dual-clock counters)
    pulse: Vec<usize>,
    /// storage clock of a latched register: 0 = none, 1 = a pulse before the shift clock, 2 = after it, 3 = together with it
    lmode: Vec<u8>,
}

/// Is a control's guessed idle level high? Reset / load: the opposite of the active level; enable: the enabling level.
fn guess_idle(x: &RIn) -> bool {
    match x.role {
        RR::En | RR::En2 | RR::Oe => !x.low,
        _ => x.low,
    }
}

/// The controls whose idle level the bench may have to flip (reset, load, enables).
fn flippable(rp: &RegPins) -> Vec<usize> {
    rp.ins.iter().enumerate().filter(|(_, x)| matches!(x.role, RR::Clr | RR::Ld | RR::En | RR::En2 | RR::Oe | RR::Lclr)).map(|(k, _)| k).collect()
}

fn make_stim(rp: &RegPins, idle: &[bool], seed: u64) -> Stim {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
    let nd = rp.ins.iter().filter(|x| x.role == RR::Data).count();
    let n_out = rp.outs.len();
    let dual = rp.clock_count() == 2;
    let idle_hi = rp.idle_high();
    let has_l = rp.ins.iter().any(|x| x.role == RR::Lclk);
    let lim: u64 = match rp.spec {
        RegSpec::Cnt(_) if n_out == 4 => 10,
        _ => 1u64 << nd.min(16),
    };
    let mut levels = vec![];
    let mut pulse = vec![];
    let mut lmode = vec![];
    for s in 0..NSLOT {
        let mut row = vec![false; rp.ins.len()];
        let dv = rng.below(lim.max(2));
        let mode = rng.below(6);
        let mut kd = 0;
        for (k, x) in rp.ins.iter().enumerate() {
            row[k] = match x.role {
                RR::Clk | RR::Dn => idle_hi,
                RR::Lclk => false,
                RR::Kb => rng.below(2) == 1,
                RR::Clr | RR::Lclr => {
                    // not in the first slots (the warm-up), rarely afterwards
                    let act = s >= 2 && rng.below(10) == 0;
                    if act { !idle[k] } else { idle[k] }
                }
                RR::Ld => {
                    let act = s >= 2 && rng.below(4) == 0;
                    if act { !idle[k] } else { idle[k] }
                }
                RR::En | RR::En2 | RR::Oe => {
                    let off = s >= 2 && rng.below(8) == 0;
                    if off { !idle[k] } else { idle[k] }
                }
                RR::Ud => rng.below(2) == 1,
                RR::Ser | RR::Sl => rng.below(2) == 1,
                RR::Ser2 => rng.below(4) != 0,
                RR::S0 => matches!(mode, 1 | 2 | 5),
                RR::S1 => matches!(mode, 3 | 4 | 5),
                RR::Data => {
                    kd += 1;
                    (dv >> (kd - 1)) & 1 == 1
                }
            };
        }
        // a shift register whose controls are idle most of the time still gets clocked
        levels.push(row);
        pulse.push(if dual { rng.below(2) as usize } else { 0 });
        lmode.push(if has_l { [0u8, 1, 1, 2, 2, 3, 3, 3][rng.below(8) as usize] } else { 0 });
    }
    Stim { levels, pulse, lmode }
}

/// Inputs that change before the controls of a slot.
fn is_data(r: RR) -> bool {
    matches!(r, RR::Data | RR::Ser | RR::Ser2 | RR::Sl | RR::Kb)
}

fn run_bench(rig: &mut PinRig, names: &[String], rp: &RegPins, vdd: f64, st: &Stim) -> Result<Plot, NgFail> {
    let nin = rp.ins.len();
    let dual = rp.clock_count() == 2;
    let idle_hi = rp.idle_high();
    set_nodes(rig, names, &|k| {
        if let Some(i) = rp.ins.iter().position(|x| x.pin == k) {
            return Some(format!("i{i}"));
        }
        if let Some(i) = rp.outs.iter().position(|&p| p == k) {
            return Some(format!("q{i}"));
        }
        if rp.open.contains(&k) {
            return Some(format!("x{k}"));
        }
        None
    });
    let v = |b: bool| if b { vdd } else { 0.0 };
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    for k in 0..nin {
        let is_clk = matches!(rp.ins[k].role, RR::Clk | RR::Dn);
        let mut w: Vec<(f64, f64)> = vec![(0.0, v(st.levels[0][k]))];
        let push = |w: &mut Vec<(f64, f64)>, t: f64, x: f64| {
            let last = *w.last().unwrap();
            if (last.1 - x).abs() < 1e-12 {
                return;
            }
            w.push((t, last.1));
            w.push((t + TR, x));
        };
        for s in 0..NSLOT {
            let t0 = s as f64 * SLOT;
            if rp.ins[k].role == RR::Lclk {
                // a high pulse of the storage clock: before the shift clock (0.6 - 0.8 us), after it (1.6 - 1.8 us) or with it
                let (t_up, t_dn) = match st.lmode[s] {
                    1 => (0.6e-6, 0.8e-6),
                    2 => (1.6e-6, 1.8e-6),
                    3 => (1.0e-6, 1.5e-6),
                    _ => continue,
                };
                push(&mut w, t0 + t_up, vdd);
                push(&mut w, t0 + t_dn, 0.0);
                continue;
            }
            if is_clk {
                let me = if rp.ins[k].role == RR::Clk { 0 } else { 1 };
                if st.pulse[s] == me || !dual {
                    if idle_hi {
                        // idle high: low pulse, rising edge at the end
                        push(&mut w, t0 + 1.0e-6, 0.0);
                        push(&mut w, t0 + 1.5e-6, vdd);
                    } else {
                        push(&mut w, t0 + 1.0e-6, vdd);
                        push(&mut w, t0 + 1.5e-6, 0.0);
                    }
                }
            } else {
                // data first (0.05 us), the controls 0.35 us later: a load released in this slot sees the new data while it is still active
                push(&mut w, t0 + if is_data(rp.ins[k].role) { 0.05e-6 } else { 0.4e-6 }, v(st.levels[s][k]));
            }
        }
        src.push(format!("VI{k} i{k} 0 {}", pwl(&w)));
    }
    for i in 0..rp.outs.len() {
        src.push(format!("RQ{i} q{i} 0 1Meg"));
        src.push(format!("CQ{i} q{i} 0 1p"));
    }
    for &k in &rp.open {
        src.push(format!("RX{k} x{k} 0 1Meg"));
    }
    let stop = NSLOT as f64 * SLOT;
    rig.run("counter / shift-register bench", &src, &format!(".tran 4n {stop:e}"))
}

/// The outputs sampled before the clock pulse of every slot (S1), between its two edges (mid) and after it (S2): bit k = output k.
/// None when a level is undefined.
fn samples(p: &Plot, n_out: usize, vdd: f64) -> Option<Vec<(u64, u64, u64)>> {
    let qs: Vec<&Vec<f64>> = (0..n_out).filter_map(|i| p.get(&format!("v(q{i})"))).collect();
    if qs.len() != n_out {
        return None;
    }
    let read = |t: f64| -> Option<u64> {
        let mut v = 0;
        for (i, w) in qs.iter().enumerate() {
            if level(at(&p.x, w, t)?, vdd)? {
                v |= 1 << i;
            }
        }
        Some(v)
    };
    let mut out = vec![];
    for s in 0..NSLOT {
        let t0 = s as f64 * SLOT;
        out.push((read(t0 + 0.95e-6)?, read(t0 + 1.25e-6)?, read(t0 + 1.95e-6)?));
    }
    Some(out)
}

/// One reading of the unit's behaviour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cfg {
    pub neg: bool,
    pub modulus: u32,
    pub inv: u32,
    pub sclr: bool,
    pub sld: bool,
    /// shift registers: a simultaneous shift and storage clock stores the shifted value
    pub lpost: bool,
    /// the storage register follows while its clock is active
    pub ltrans: bool,
    /// the clock inhibit does not stop a parallel load
    pub inhl: bool,
}

/// A register with state the outputs do not show (the stages of a last-stage-only register, the shift register behind a storage
/// register, the storage register of an input-latched one): the replay runs from two initial states and compares the samples both agree on.
fn hidden_state(rp: &RegPins) -> bool {
    matches!(rp.spec, RegSpec::Sr(r) if r.last || r.lat || r.il)
}

/// The two initial states of a replay (equal when the outputs show the whole state): the visible bits as observed, the hidden ones all 0 / all 1.
fn init_states(rp: &RegPins, obs: u64) -> (u64, u64) {
    if let RegSpec::Cnt(c) = rp.spec {
        if c.dec > 0 {
            let k = if obs == 0 { 0 } else { obs.trailing_zeros() as u64 };
            return (k, k);
        }
    }
    let RegSpec::Sr(r) = rp.spec else { return (obs, obs) };
    if !hidden_state(rp) {
        return (obs, obs);
    }
    let n = r.n;
    let m = (1u64 << n) - 1;
    let (total, vis_mask, vis_val) = if r.lat {
        // the storage register shows (bits n ..), the serial output the last stage
        let mut vm = m << n;
        let mut vv = (obs & m) << n;
        if r.qs {
            vm |= 1 << (n - 1);
            vv |= (obs >> n & 1) << (n - 1);
        }
        (m | m << n, vm, vv)
    } else {
        // last-stage register: q shows the last stage; an input register (597) stays hidden
        (if r.il { m | m << n } else { m }, 1u64 << (n - 1), (obs & 1) << (n - 1))
    };
    (vis_val, vis_val | (total & !vis_mask))
}

/// What the engine unit gives for every slot of the stimulus, from the initial state `init`: (before the shift clock, between its
/// edges, after it), and how often the state changed.
fn engine_run(rp: &RegPins, cfg: &Cfg, st: &Stim, init: u64) -> (Vec<(u64, u64, u64)>, u32, Vec<u64>) {
    let nin = rp.ins.len();
    let dual = rp.clock_count() == 2;
    let idle_hi = rp.idle_high();
    let lbit: u64 = rp.ins.iter().position(|x| x.role == RR::Lclk).map_or(0, |k| 1 << k);
    let bits = |row: &Vec<bool>, clk_active: Option<usize>| -> u64 {
        let mut x = 0u64;
        for k in 0..nin {
            let mut b = row[k];
            if let Some(c) = clk_active {
                // single clock: the clock input is high during the pulse; dual: the pulsing clock is low
                let me = match rp.ins[k].role {
                    RR::Clk => Some(0),
                    RR::Dn => Some(1),
                    _ => None,
                };
                if let Some(me) = me {
                    if dual {
                        b = me != c;
                    } else {
                        b = !idle_hi;
                    }
                }
            } else if matches!(rp.ins[k].role, RR::Clk | RR::Dn) {
                b = idle_hi;
            }
            if b {
                x |= 1 << k;
            }
        }
        x
    };
    let mut state: u64 = init;
    let mut prev = bits(&st.levels[0], None);
    let mut act = 0u32;
    let mut res = vec![(0u64, 0u64, 0u64); NSLOT];
    // the output bits that count in a slot: a disabled storage register is high-impedance, and a vendor model does not show that
    // as a level the bench can read (the bridge keeps the last one), so those bits are not compared
    let mut care = vec![u64::MAX; NSLOT];
    let step = |state: &mut u64, i: u64, p: u64| -> u64 {
        match rp.spec {
            RegSpec::Cnt(s) => cnt_step(&s, &CntCfg { neg: cfg.neg, modulus: cfg.modulus, inv: cfg.inv, sclr: cfg.sclr, sld: cfg.sld }, state, i, p),
            RegSpec::Sr(s) => sr_step(&s, &SrCfg { neg: cfg.neg, inv: cfg.inv, sclr: cfg.sclr, sld: cfg.sld, lpost: cfg.lpost, ltrans: cfg.ltrans, inhl: cfg.inhl }, state, i, p),
        }
    };
    for s in 1..NSLOT {
        let i1 = bits(&st.levels[s], None);
        // the data change first, with the controls of the previous slot still applied
        let mixed: Vec<bool> = (0..nin).map(|k| if is_data(rp.ins[k].role) { st.levels[s][k] } else { st.levels[s - 1][k] }).collect();
        let ia = bits(&mixed, None);
        step(&mut state, ia, prev);
        let mut o1 = step(&mut state, i1, ia);
        let lm = st.lmode[s];
        if lm == 1 {
            // the storage clock pulses before the shift clock
            step(&mut state, i1 | lbit, i1);
            o1 = step(&mut state, i1, i1 | lbit);
        }
        let before = state;
        let i2 = bits(&st.levels[s], Some(st.pulse[s])) | if lm == 3 { lbit } else { 0 };
        // between the two edges of the pulse: tells a rising-edge part from a falling-edge one
        let om = step(&mut state, i2, i1);
        let mut o3 = step(&mut state, i1, i2);
        if lm == 2 {
            step(&mut state, i1 | lbit, i1);
            o3 = step(&mut state, i1, i1 | lbit);
        }
        if state != before {
            act += 1;
        }
        res[s] = (o1, om, o3);
        if let RegSpec::Sr(r) = rp.spec {
            let c = SrCfg { neg: cfg.neg, inv: cfg.inv, sclr: cfg.sclr, sld: cfg.sld, lpost: cfg.lpost, ltrans: cfg.ltrans, inhl: cfg.inhl };
            if r.lat && !sr_oe(&r, &c, i1) {
                care[s] = !((1u64 << r.n) - 1);
            }
        }
        prev = i1;
    }
    (res, act, care)
}

/// Replay the stimulus on the engine's step function with `cfg`; Ok(activity) when every sample matches (those the two initial
/// states of a hidden-state part agree on), otherwise where it failed: (slot, inputs, engine, vendor, phase).
fn replay(rp: &RegPins, cfg: &Cfg, st: &Stim, smp: &[(u64, u64, u64)]) -> Result<u32, (usize, u64, u64, u64, u64)> {
    let (ia, ib) = init_states(rp, smp[0].2);
    let (ea, act, care) = engine_run(rp, cfg, st, ia);
    let eb = (ia != ib).then(|| engine_run(rp, cfg, st, ib).0);
    let mut compared = 0usize;
    for s in 1..NSLOT {
        let want = [ea[s].0, ea[s].1, ea[s].2];
        let got = [smp[s].0, smp[s].1, smp[s].2];
        let other = eb.as_ref().map(|e| [e[s].0, e[s].1, e[s].2]);
        // the phase codes of the report: 1 = before the shift clock, 3 = between its edges, 2 = after it
        for (ph, code) in [(0usize, 1u64), (1, 3), (2, 2)] {
            if other.is_some_and(|o| o[ph] != want[ph]) {
                continue;
            }
            compared += 1;
            if (want[ph] ^ got[ph]) & care[s] != 0 {
                let i1 = (0..rp.ins.len()).fold(0u64, |x, k| x | (st.levels[s][k] as u64) << k);
                return Err((s, i1, want[ph], got[ph], code));
            }
        }
    }
    // a hidden-state part must have been compared on most samples
    if compared * 2 < (NSLOT - 1) * 3 {
        return Err((NSLOT, 0, 0, 0, 4));
    }
    Ok(act)
}

/// Candidate readings, cheapest first: the cost counts how far a reading is from what the names suggest.
fn candidates(rp: &RegPins) -> Vec<(u32, Cfg)> {
    let mut out = vec![];
    // control order of the inv mask (counters: ud en en2 clr ld; registers: en clr ld lclr oe kb lclk)
    let ctl_roles: Vec<RR> = match rp.spec {
        RegSpec::Cnt(_) => vec![RR::Ud, RR::En, RR::En2, RR::Clr, RR::Ld],
        RegSpec::Sr(_) => vec![RR::En, RR::Clr, RR::Ld, RR::Lclr, RR::Oe, RR::Kb, RR::Lclk],
    };
    // a pin named K-bar is read as K-bar (bit clear), a plain K sets the bit (the pin is K, not K-bar)
    let guess: u32 = ctl_roles.iter().enumerate().map(|(b, r)| rp.ins.iter().find(|x| x.role == *r && *r != RR::Ud).map_or(0, |x| ((if *r == RR::Kb { !x.low } else { x.low }) as u32) << b)).sum();
    let present: u32 = ctl_roles.iter().enumerate().map(|(b, r)| if rp.ins.iter().any(|x| x.role == *r) { 1 << b } else { 0 }).sum();
    let mods: Vec<u32> = match rp.spec {
        RegSpec::Cnt(s) if s.dec > 0 => vec![s.dec],
        RegSpec::Cnt(s) => {
            let full = 1u32 << s.n;
            let mut m = vec![full];
            if s.n == 4 {
                m.push(10);
            }
            if s.n == 3 {
                m.push(6);
            }
            m
        }
        RegSpec::Sr(_) => vec![0],
    };
    let has_clr = rp.ins.iter().any(|x| x.role == RR::Clr);
    let has_ld = rp.ins.iter().any(|x| x.role == RR::Ld);
    let has_l = rp.ins.iter().any(|x| x.role == RR::Lclk);
    let lat = matches!(rp.spec, RegSpec::Sr(r) if r.lat);
    let inh_ld = matches!(rp.spec, RegSpec::Sr(r) if r.en && r.ld);
    for inv in 0..128u32 {
        if inv & !present != 0 {
            continue;
        }
        for neg in [false, true] {
            for &modulus in &mods {
                for sclr in [false, true] {
                    if sclr && !has_clr {
                        continue;
                    }
                    for sld in [false, true] {
                        if sld && !has_ld {
                            continue;
                        }
                        for lpost in [false, true] {
                            if lpost && !lat {
                                continue;
                            }
                            for ltrans in [false, true] {
                                if ltrans && !has_l {
                                    continue;
                                }
                                for inhl in [false, true] {
                                    if inhl && !inh_ld {
                                        continue;
                                    }
                                    let cost = (inv ^ guess).count_ones() * 4 + neg as u32 * 2 + sclr as u32 + sld as u32 + (modulus != mods[0]) as u32 + lpost as u32 + ltrans as u32 * 3 + inhl as u32;
                                    out.push((cost, Cfg { neg, modulus, inv, sclr, sld, lpost, ltrans, inhl }));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort_by_key(|c| c.0);
    out
}

/// Result of the bench: the matching reading, the idle levels the controls were held at, and the clock-to-output delay.
#[derive(Clone, Debug)]
pub struct RegCheck {
    pub cfg: Cfg,
    pub tpd: Option<f64>,
}

/// Measure a counter or shift register. Ok(Err(why)) when no reading of the pins reproduces the vendor model.
pub fn measure_reg(rig: &mut PinRig, names: &[String], rp: &RegPins, vdd: f64) -> Result<Result<RegCheck, FitError>, NgFail> {
    // the clock idles at the level its controls need (see `idle_high`); a part the bench cannot read that way is tried the other way
    let first = rp.idle_high();
    let mut last = Err(FitError::default());
    for hi in if rp.clock_count() == 2 { vec![true] } else { vec![first, !first] } {
        let mut r2 = rp.clone();
        r2.hi = Some(hi);
        last = measure_reg_at(rig, names, &r2, vdd)?;
        if last.is_ok() {
            break;
        }
    }
    Ok(last)
}

fn measure_reg_at(rig: &mut PinRig, names: &[String], rp: &RegPins, vdd: f64) -> Result<Result<RegCheck, FitError>, NgFail> {
    let flip = flippable(rp);
    let guess: Vec<bool> = flip.iter().map(|&k| guess_idle(&rp.ins[k])).collect();
    let cands = candidates(rp);
    let mut best_activity = 0;
    let mut late = false;
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    for (round, combo) in level_combos(&guess, 6).into_iter().enumerate() {
        let mut idle: Vec<bool> = rp.ins.iter().map(guess_idle).collect();
        for (i, &k) in flip.iter().enumerate() {
            idle[k] = combo[i];
        }
        let st = make_stim(rp, &idle, round as u64);
        let p = run_bench(rig, names, rp, vdd, &st)?;
        let Some(smp) = samples(&p, rp.outs.len(), vdd) else {
            if dbg {
                eprintln!("reg bench: an output is not a logic level, idle {idle:?}");
            }
            continue;
        };
        let mut far: Option<(usize, Cfg, u64, u64, u64, u64)> = None;
        for (_, cfg) in &cands {
            let r = replay(rp, cfg, &st, &smp);
            if let Err((slot, i1, want, got, ph)) = r {
                if far.as_ref().is_none_or(|f| slot > f.0) {
                    far = Some((slot, *cfg, i1, want, got, ph));
                }
            }
            if let Ok(act) = r {
                best_activity = best_activity.max(act);
                // the run must have exercised the unit
                if act >= 12 {
                    let tpd = delay(&p, rp, cfg, &st, vdd);
                    // storage registers and decoded counters are read from samples 0.3 us after the edges: a model whose delay is not
                    // measurable there (slower than 400 ns, or not found) is not trusted to have matched for the right reason
                    let needs_tpd = match rp.spec {
                        RegSpec::Sr(r) => r.lat || r.il || r.kb,
                        RegSpec::Cnt(c) => c.dec > 0,
                    };
                    if needs_tpd && tpd.is_none() {
                        late = true;
                        continue;
                    }
                    return Ok(Ok(RegCheck { cfg: *cfg, tpd }));
                }
            }
        }
        if dbg {
            let o: Vec<String> = smp.iter().take(12).map(|s| format!("{:x}/{:x}/{:x}", s.0, s.1, s.2)).collect();
            eprintln!("reg bench: no reading matches, idle {idle:?}, first samples {}", o.join(" "));
            if let Some((slot, cfg, i1, want, got, ph)) = far {
                eprintln!("reg bench: the best reading {cfg:?} holds to slot {slot} of {NSLOT}: inputs {i1:#b}, sample {ph} engine {want:#x} vendor {got:#x}");
                if std::env::var_os("BSPICE_EQUIV_DEBUG_SLOTS").is_some() {
                    let (ia, _) = init_states(rp, smp[0].2);
                    let (eng, _, _) = engine_run(rp, &cfg, &st, ia);
                    for k in 0..=slot.min(NSLOT - 1) {
                        let row: Vec<u8> = st.levels[k].iter().map(|&b| b as u8).collect();
                        eprintln!("  slot {k}: inputs {row:?} storage clock mode {} vendor S1 {:#x} mid {:#x} S2 {:#x} engine {:#x} {:#x} {:#x}", st.lmode[k], smp[k].0, smp[k].1, smp[k].2, eng[k].0, eng[k].1, eng[k].2);
                    }
                }
            }
        }
    }
    Ok(Err(if late {
        "a reading matches but the model's clock-to-output delay is not measurable within 400 ns, too slow for the 0.3 us sampling of the bench".into()
    } else if best_activity > 0 {
        format!("a reading matches but the pseudo-random run changed the state only {best_activity} times, too few to decide").into()
    } else {
        "no reading (clock edge, modulus, synchronous or asynchronous clear / load, polarity of the controls) reproduces the outputs of the vendor model over 70 pseudo-random clock slots".into()
    }))
}

/// Median clock-to-output delay over the slots where an output changes at the clock edge.
fn delay(p: &Plot, rp: &RegPins, cfg: &Cfg, st: &Stim, vdd: f64) -> Option<f64> {
    let mut ds = vec![];
    let qs: Vec<&Vec<f64>> = (0..rp.outs.len()).filter_map(|i| p.get(&format!("v(q{i})"))).collect();
    let smp = samples(p, rp.outs.len(), vdd)?;
    let lat = matches!(rp.spec, RegSpec::Sr(r) if r.lat);
    let nstage = match rp.spec {
        RegSpec::Sr(r) => r.n,
        RegSpec::Cnt(_) => 0,
    };
    for s in 1..NSLOT {
        if smp[s].0 == smp[s].2 || (lat && st.lmode[s] != 2) {
            continue;
        }
        let mut ch = smp[s].0 ^ smp[s].2;
        // the edge that counts: rising edge of the pulse (1.0 us single clock, 1.5 us for a falling-edge or dual-clock part)
        let mut t_edge = s as f64 * SLOT + if cfg.neg != rp.idle_high() { 1.5e-6 } else { 1.0e-6 };
        if lat {
            // the storage register changes at its own clock (a pulse at 1.6 us, 1.8 us): the stage outputs only
            ch &= (1u64 << nstage) - 1;
            t_edge = s as f64 * SLOT + if cfg.inv >> 6 & 1 == 1 { 1.8e-6 } else { 1.6e-6 };
        }
        for (k, w) in qs.iter().enumerate() {
            if ch >> k & 1 == 1 {
                if let Some(tc) = cross_after(&p.x, w, t_edge - 5e-9, vdd) {
                    ds.push(tc - (t_edge + 0.5 * TR));
                }
            }
        }
        if ds.len() >= 40 {
            break;
        }
    }
    median(&mut ds).filter(|&d| d > 0.0 && d <= 400e-9)
}

// ------------------------------------------------------------------------------------------------------ record

pub fn variant_of(rp: &RegPins, powered: bool) -> String {
    let mut s = match rp.spec {
        RegSpec::Cnt(c) => {
            let mut s = format!("cnt{}", c.n);
            if c.dec > 0 {
                s.push_str(&format!("_dec{}", c.dec));
            }
            if c.dn {
                s.push_str("_dn");
            }
            if c.ud {
                s.push_str("_ud");
            }
            if c.en >= 1 {
                s.push_str("_en");
            }
            if c.en >= 2 {
                s.push_str("_en2");
            }
            if c.clr {
                s.push_str("_clr");
            }
            if c.ld {
                s.push_str("_ld");
            }
            s
        }
        RegSpec::Sr(r) => {
            let mut s = format!("sr{}", r.n);
            for (on, t) in [(r.ser2, "_ser2"), (r.sl, "_sl"), (r.kb, "_jk"), (r.m2, "_m2"), (r.en, "_en"), (r.clr, "_clr"), (r.ld, "_ld"), (r.lat, "_lat"), (r.il, "_il"), (r.lclr, "_lclr"), (r.oe, "_oe"), (r.last, "_last"), (r.nq, "_nq"), (r.qs, "_qs")] {
                if on {
                    s.push_str(t);
                }
            }
            s
        }
    };
    if powered {
        s.push_str("_p");
    }
    s
}

pub fn reg_record(job: &EquivJob, rp: &RegPins, c: &RegCheck, names: &[String], vdd: f64, family: &str, vcc: Option<usize>, gnd: Option<usize>) -> EquivOut {
    let powered = vcc.is_some() && gnd.is_some();
    let variant = variant_of(rp, powered);
    let mut p = Map::new();
    p.insert("family".into(), json!(family));
    if !powered {
        p.insert("vcc".into(), json!(vdd));
    }
    if let Some(d) = c.tpd {
        p.insert("tpd".into(), json!(sig(d)));
    }
    if c.cfg.neg {
        p.insert("neg".into(), json!(1));
    }
    if let RegSpec::Cnt(s) = rp.spec {
        if c.cfg.modulus != 1 << s.n {
            p.insert("mod".into(), json!(c.cfg.modulus));
        }
    }
    if c.cfg.inv != 0 {
        p.insert("inv".into(), json!(c.cfg.inv));
    }
    if c.cfg.sclr {
        p.insert("sclr".into(), json!(1));
    }
    if c.cfg.sld {
        p.insert("sld".into(), json!(1));
    }
    for (on, key) in [(c.cfg.lpost, "lpost"), (c.cfg.ltrans, "ltrans"), (c.cfg.inhl, "inhl")] {
        if on {
            p.insert(key.into(), json!(1));
        }
    }
    let mut pins: Vec<usize> = rp.ins.iter().map(|x| x.pin).collect();
    pins.extend(rp.outs.iter().copied());
    if powered {
        pins.push(vcc.unwrap());
        pins.push(gnd.unwrap());
    }
    let equiv = json!({ "type": "gate", "variant": variant, "p": p, "pins": pins });
    let what = match rp.spec {
        RegSpec::Cnt(s) => {
            let dir = if s.dn { "up / down on two clocks" } else if s.ud { "up / down" } else if s.dec > 0 { "up with one of its decoded outputs high" } else { "up" };
            let m = if s.n == 4 && c.cfg.modulus == 10 { "decade (0 to 9)".to_string() } else if c.cfg.modulus == 1 << s.n { "binary".to_string() } else { format!("modulo {}", c.cfg.modulus) };
            format!("{n}-bit {m} counter counting {dir}", n = s.n)
        }
        RegSpec::Sr(r) => {
            let kind = if r.m2 { "universal (hold / right / left / load)" } else if r.ld { "parallel-load" } else if r.il { "parallel-in (input register)" } else { "serial-in" };
            let extra = [(r.kb, "JK first stage"), (r.lat, "storage register on the outputs"), (r.il, "input storage register"), (r.oe, "output enable"), (r.lclr, "separate storage clear"), (r.qs, "serial output")];
            let extra: Vec<&str> = extra.iter().filter(|e| e.0).map(|e| e.1).collect();
            format!("{n}-bit {kind} shift register{last}{ex}", n = r.n, last = if r.last { " with the last stage as output" } else { "" }, ex = if extra.is_empty() { String::new() } else { format!(" ({})", extra.join(", ")) })
        }
    };
    // the same without the brackets: the user text joins the parts with words (`how`); the long text keeps the old form
    let what_plain = match rp.spec {
        RegSpec::Cnt(s) => {
            let dir = if s.dn { "up / down on two clocks" } else if s.ud { "up / down" } else if s.dec > 0 { "up with one of its decoded outputs high" } else { "up" };
            let m = if s.n == 4 && c.cfg.modulus == 10 { "decade".to_string() } else if c.cfg.modulus == 1 << s.n { "binary".to_string() } else { format!("modulo {}", c.cfg.modulus) };
            format!("{n}-bit {m} counter counting {dir}", n = s.n)
        }
        RegSpec::Sr(r) => {
            let kind = if r.m2 { "universal" } else if r.ld { "parallel-load" } else if r.il { "parallel-in" } else { "serial-in" };
            let extra = [(r.kb, "JK first stage"), (r.lat, "storage register on the outputs"), (r.il, "input storage register"), (r.oe, "output enable"), (r.lclr, "separate storage clear"), (r.qs, "serial output")];
            let extra: Vec<&str> = extra.iter().filter(|e| e.0).map(|e| e.1).collect();
            let with = match extra.len() {
                0 => String::new(),
                1 => format!(" with {}", extra[0]),
                n => format!(" with {} and {}", extra[..n - 1].join(", "), extra[n - 1]),
            };
            format!("{n}-bit {kind} shift register{last}{with}", n = r.n, last = if r.last { " with the last stage as output" } else { "" })
        }
    };
    let edge = if c.cfg.neg { "falling" } else { "rising" };
    let mut notes = vec![];
    if c.cfg.sclr {
        notes.push("clear on the clock edge".to_string());
    } else if rp.ins.iter().any(|x| x.role == RR::Clr) {
        notes.push("asynchronous clear".to_string());
    }
    if let RegSpec::Sr(r) = rp.spec {
        if r.lat || r.il {
            notes.push(if c.cfg.ltrans { "storage register follows while its clock is active".to_string() } else { "storage register on the clock edge".to_string() });
            if r.lat && !c.cfg.ltrans {
                notes.push(if c.cfg.lpost { "a simultaneous shift is stored".to_string() } else { "a simultaneous shift is not yet stored".to_string() });
            }
        }
        if c.cfg.inhl {
            notes.push("the clock inhibit does not stop a load".to_string());
        }
    }
    if rp.ins.iter().any(|x| x.role == RR::Ld) {
        notes.push(if c.cfg.sld { "load on the clock edge".to_string() } else { "asynchronous load".to_string() });
    }
    let open: Vec<&str> = rp.open.iter().map(|&k| names[k].as_str()).collect();
    let detail = format!(
        "{what}: the vendor model reproduces the engine unit on every clock slot of a 70-slot pseudo-random run (random controls and data, outputs sampled before and after each clock pulse) in ngspice at {vdd} V, {edge} clock edge{}. Live block `gate` {variant}, family {family}, delay {}.{}",
        if notes.is_empty() { String::new() } else { format!(", {}", notes.join(", ")) },
        match c.tpd {
            Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
            None => "the family's default".to_string(),
        },
        if open.is_empty() { String::new() } else { format!(" The live block has no {}: they stay open.", open.join(" / ")) },
    );
    // the edge, clear and load lines go in the user text; the storage timing and the other notes stay in `detail`
    let key_notes: Vec<&str> = notes
        .iter()
        .filter(|n| n.starts_with("clear") || n.starts_with("asynchronous") || n.starts_with("load") || n.starts_with("the clock inhibit"))
        .map(String::as_str)
        .collect();
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(what_plain);
    match c.tpd {
        Some(d) => {
            ht.figure(format!("delay {} measured", ns_of(d)));
        },
        None => {
            ht.assumed("delay the family value");
        }
    }
    ht.figure(format!("{edge} clock edge{}", if key_notes.is_empty() { String::new() } else { format!(", {}", key_notes.join(", ")) }));
    if !open.is_empty() {
        ht.not_modelled("the output pins left open");
    }
    EquivOut { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), status: "fit".into(), family: "seq".into(), equiv: Some(equiv), err: 0.0, max: 0.0, band: (0.0, 0.0), how: ht.how(), detail, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_last_stage_only_shift_register_tries_the_common_lengths() {
        // 74LS91: A B CLK QH QHBAR: no parallel data pins, so the names do not give the length; 8 stages first
        let v = reg_pins(&names("A B CLK QH QHBAR"));
        let ns: Vec<u32> = v
            .iter()
            .filter_map(|r| match &r.spec {
                RegSpec::Sr(s) if s.last => Some(s.n),
                _ => None,
            })
            .collect();
        assert_eq!(ns, vec![8, 16, 4, 2], "{ns:?}");
        let s = &v[0];
        assert!(matches!(s.spec, RegSpec::Sr(ref x) if x.ser2 && x.last && !x.nq), "{:?}", s.spec);
        // the serial inputs A and B (ANDed) are the first two inputs, then the clock
        assert_eq!(s.ins.iter().map(|x| x.role).collect::<Vec<_>>(), vec![RR::Clk, RR::Ser, RR::Ser2]);
        // a last-stage register with parallel data pins (166 style: a load pin and A..H) keeps its length from the names
        let v = reg_pins(&names("LD CLK SER A B C D E F G H QH QHBAR"));
        let ns: Vec<u32> = v
            .iter()
            .filter_map(|r| match &r.spec {
                RegSpec::Sr(s) if s.last => Some(s.n),
                _ => None,
            })
            .collect();
        assert_eq!(ns, vec![8], "{ns:?}");
    }
}
