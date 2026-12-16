//! Rebuild the user text of stored live-view records (`how`, at most 240 characters) and the long bench sentence
//! (`detail`) from the stored record itself, without running the bench again.
//!
//! An older record carries the long bench sentence in `how` and no `detail`; the current builders write the short
//! user sentence to `how` and the long sentence to `detail`. The record already holds the fitted values (the truth
//! table, the delay, the error, the family), so the short sentence can be rebuilt with the same wording as the
//! builders. `BSPICE_RETEXT=<records.jsonl>` and `BSPICE_RETEXT_OUT=<out.jsonl>` run the rebuild in the test below;
//! each input line is `{"id": "...", "record": {...}}`, each output line `{"id": "...", "how": "...", "detail": "..."}`.
//! The vendor-network and N-port families are not rebuilt here: their text is written by their own code.

use super::comb::MAX_DELAY_ERR;
use super::*;
use serde_json::Value;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

/// The number right before `marker` (`... in ngspice at 5 V ...`).
fn num_after(text: &str, marker: &str) -> Option<f64> {
    let i = text.find(marker)? + marker.len();
    let rest = &text[i..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The text between `marker` and `end` in the long sentence: the figure the bench printed (`2.19 ns`, `26.1`).
fn printed_after<'a>(text: &'a str, marker: &str, end: &str) -> Option<&'a str> {
    let i = text.find(marker)? + marker.len();
    let rest = &text[i..];
    Some(&rest[..rest.find(end)?])
}

/// A unit figure the long sentence printed (`2.83 n`) as the user sentence writes it (`2.83 ns`).
fn printed_ns(text: &str) -> String {
    format!("{}s", text.trim())
}

fn family_tpd(fam: &str, vdd: f64) -> f64 {
    bs_engine::devices::ext::common::Family::parse(fam).map_or(10e-9, |f| f.tpd(vdd))
}

/// One stored record's rebuilt text: the short user sentence and the long sentence.
pub fn rebuild(rec: &Value) -> Option<(String, String)> {
    let e = rec.get("equiv")?;
    let t = s(e, "type");
    let v = s(e, "variant");
    let long = {
        let d = s(rec, "detail");
        if d.is_empty() {
            s(rec, "how")
        } else {
            d
        }
    };
    if long.is_empty() {
        return None;
    }
    if t == "gate" && v.starts_with("lut") {
        return comb_text(rec, e, v, long);
    }
    if t == "gate" && v.starts_with("tri_") {
        return tri_text(rec, e, v, long);
    }
    if t == "gate" && (v.starts_with("cnt") || v.starts_with("sr")) {
        return reg_text(rec, e, long);
    }
    if t == "gate" && (v.starts_with("ff") || v.starts_with("latch")) {
        return seq_text(rec, e, long);
    }
    if t == "dff" {
        return dff_text(rec, e, long);
    }
    if t == "counter4" {
        return counter_text(rec, e, long);
    }
    if t == "multi" {
        let units = e.get("units")?.as_array()?;
        let first = units.first()?;
        if s(first, "type") == "gate" {
            return seq_text(rec, e, long);
        }
        return None;
    }
    if t == "gate" && is_wide(v) {
        return wide_text(rec, e, v, long);
    }
    if t == "gate" {
        return gate_text(rec, e, v, long);
    }
    // a gate without supply pins is stored as its engine kind (`and`, `nand`, `or`, `nor`, `xor`, `not`, `buf`)
    if matches!(t, "not" | "buf" | "and" | "nand" | "or" | "nor" | "xor") {
        return gate_text(rec, e, t, long);
    }
    None
}

/// A wide-gate variant (`and3`, `nand4_p`, ...): a function code and a block size of 3, 4 or 8; the 2-input powered
/// gates (`and2_p`, `nand2_p`, `inv_p`, ...) belong to the gate builder.
fn is_wide(v: &str) -> bool {
    let b = v.strip_suffix("_p").unwrap_or(v);
    let Some(d) = b.chars().last() else { return false };
    d.is_ascii_digit() && d >= '3' && ["and", "nand", "or", "nor", "xor"].iter().any(|k| b.starts_with(k))
}

// ---------------------------------------------------------------------------------------------------- truth tables

/// The outputs that release to high impedance in a `zt` bitmap (little-endian hex: digit c carries bits 4c .. 4c+3).
fn zt_outputs(zt: &str, ni: usize, no: usize) -> usize {
    if zt.is_empty() || ni == 0 || no == 0 {
        return 0;
    }
    let n = 1usize << ni;
    let bit = |idx: usize| -> bool {
        let c = zt.as_bytes().get(idx / 4).copied().unwrap_or(b'0');
        let d = match c {
            b'0'..=b'9' => (c - b'0') as usize,
            b'a'..=b'f' => (c - b'a' + 10) as usize,
            b'A'..=b'F' => (c - b'A' + 10) as usize,
            _ => 0,
        };
        (d >> (idx % 4)) & 1 == 1
    };
    (0..no).filter(|&o| (0..n).any(|e| bit(e * no + o)) && (0..n).any(|e| !bit(e * no + o))).count()
}

fn comb_text(rec: &Value, e: &Value, v: &str, long: &str) -> Option<(String, String)> {
    let p = e.get("p")?;
    let rest = v.strip_prefix("lut")?;
    let (ni_s, no_s) = rest.strip_suffix("_p").unwrap_or(rest).split_once('x')?;
    let (ni, no): (usize, usize) = (ni_s.parse().ok()?, no_s.parse().ok()?);
    let vdd = num_after(long, "combinational truth table measured in ngspice at ")?;
    let tpd = p.get("tpd").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let err = rec.get("err").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let over = rec.get("over_limit").and_then(|x| x.as_bool()).unwrap_or(false);
    let tri = zt_outputs(s(p, "zt"), ni, no);
    let data = long.contains("measured data edges");
    let slowest = long.contains("fitted to the slowest path");
    let tpd_show = printed_after(long, "and tpd ", " fitted").map(str::to_string).unwrap_or_else(|| ns_of(tpd));
    let err_show = printed_after(long, "fitted edge error ", " %").map(str::to_string).unwrap_or_else(|| format!("{:.1}", err * 100.0));
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(format!("truth table over all {} input patterns", 1u32 << ni));
    ht.figure(format!("{ni} input{} and {no} output{}", if ni == 1 { "" } else { "s" }, if no == 1 { "" } else { "s" }));
    if tri > 0 {
        ht.figure(format!("{tri} output{} release{} to high impedance", if tri == 1 { "" } else { "s" }, if tri == 1 { "s" } else { "" }));
    }
    if over {
        let i = long.find("slowest path measured ")? + "slowest path measured ".len();
        let tail = &long[i..];
        let j = tail.find(", live ")?;
        let tail2 = &tail[j + ", live ".len()..];
        let k = tail2.find(',')?;
        ht.figure(format!(
            "delay {} measured and {} live on the slowest path, error {err_show} % over the 20 % limit",
            printed_ns(&tail[..j]),
            printed_ns(&tail2[..k])
        ));
        ht.not_modelled("the delay within the 20 % limit");
    } else if slowest {
        ht.figure(format!("delay {tpd_show} fitted to the slowest path, error {err_show} % within the 20 % limit"));
        ht.not_modelled("a separate delay for each output");
    } else if err <= MAX_DELAY_ERR {
        ht.figure(format!("delay {tpd_show} fitted, error {err_show} % within the 20 % limit"));
    } else {
        let floor = printed_after(long, "absolute floor ", " (")?;
        let floor = if floor.ends_with('s') { floor.to_string() } else { format!("{floor}s") };
        ht.figure(format!("delay {tpd_show} fitted, error {err_show} % within the {floor} tolerance"));
    }
    if data && tri > 0 {
        ht.not_modelled("a separate delay for the released outputs");
    }
    Some((ht.how(), long.to_string()))
}

// ---------------------------------------------------------------------------------------------------- wide gates

fn wide_text(_rec: &Value, e: &Value, v: &str, long: &str) -> Option<(String, String)> {
    let p = e.get("p")?;
    let fam = s(p, "family");
    let vdd = num_after(long, "was measured in ngspice at ")?;
    let raw_what = long.split_once(": the vendor model's truth table").map(|x| x.0)?;
    // an open-collector gate: the older sentence put the output style before `gate`, the current one after it
    let what = if let Some(w) = raw_what.strip_suffix(" gate with an open-collector output") {
        format!("{w} with an open-collector output gate")
    } else {
        raw_what.to_string()
    };
    let n: usize = what.split_once("-input ").and_then(|x| x.0.parse().ok())?;
    let m = wide_size(n);
    let rows = wide_rows(n).len();
    let powered = v.ends_with("_p");
    let tpd = p.get("tpd").and_then(|x| x.as_f64());
    let fam_default = family_tpd(fam, vdd);
    let detail = format!(
        "{what}: the vendor model's truth table ({rows} input combinations) was measured in ngspice at {vdd} V and matches. Live block `gate` {v}, family {fam}{}, delay {}",
        if m > n { format!(" ({} inputs of the {m}-input block repeat input 1)", m - n) } else { String::new() },
        match tpd {
            Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
            None => "the family's default".to_string(),
        }
    );
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(what);
    if powered {
        ht.figure("powered from the part's supply pins");
    }
    ht.figure(format!("truth table over {rows} input combinations"));
    if let Some(t) = printed_after(long, "delay ", " measured at 1 pF") {
        ht.figure(format!("delay {t} measured"));
    } else {
        ht.assumed(format!("delay {}", ns_of(fam_default)));
    }
    if m > n {
        ht.not_modelled(format!("the {} extra input pins of the {m}-input gate", m - n));
    }
    Some((ht.how(), detail))
}

// ---------------------------------------------------------------------------------------------------- tri-state buffers

fn tri_text(_rec: &Value, e: &Value, v: &str, long: &str) -> Option<(String, String)> {
    let p = e.get("p")?;
    let fam = s(p, "family");
    let vdd = num_after(long, "measured in ngspice at ")?;
    let inverting = long.starts_with("tri-state inverter:");
    // the live block's variant in the long sentence (it carries `_p` for a powered part)
    let start = long.find("Live block `gate` ")?;
    let i = start + "Live block `gate` ".len();
    let j = long[i..].find(", family ")? + i;
    let detail = format!("{}Live block `gate` {v}{}", &long[..start], &long[j..]);
    let fam_default = family_tpd(fam, vdd);
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(if inverting { "tri-state inverter" } else { "tri-state buffer" });
    ht.figure(format!(
        "drives the output as {} while the enable is low and releases it when high",
        if inverting { "the inverse of the input" } else { "the input" }
    ));
    ht.assumed(format!("delay {}", ns_of(fam_default)));
    Some((ht.how(), detail))
}

// ---------------------------------------------------------------------------------------------------- counters, shift registers

fn reg_text(_rec: &Value, _e: &Value, long: &str) -> Option<(String, String)> {
    let vdd = num_after(long, "in ngspice at ")?;
    let what = long.split_once(": the vendor model reproduces the engine unit").map(|x| x.0)?;
    let edge = if long.contains(", falling clock edge") { "falling" } else { "rising" };
    // the notes between the clock edge and ". Live block"
    let i = long.find(" clock edge")? + " clock edge".len();
    let j = long.find(". Live block `gate` ")?;
    let notes: Vec<&str> = long[i..j].strip_prefix(", ").unwrap_or(&long[i..j]).split(", ").filter(|x| !x.is_empty()).collect();
    let key_notes: Vec<&str> = notes
        .iter()
        .copied()
        .filter(|n| n.starts_with("clear") || n.starts_with("asynchronous") || n.starts_with("load") || n.starts_with("the clock inhibit"))
        .collect();
    let open = long.contains(": they stay open.");
    let what_plain = reg_plain(what)?;
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(what_plain);
    if let Some(t) = printed_after(long, "delay ", " measured at 1 pF") {
        ht.figure(format!("delay {t} measured"));
    } else {
        ht.assumed("delay the family value");
    }
    ht.figure(format!("{edge} clock edge{}", if key_notes.is_empty() { String::new() } else { format!(", {}", key_notes.join(", ")) }));
    if open {
        ht.not_modelled("the output pins left open");
    }
    Some((ht.how(), long.to_string()))
}

/// The counter / shift-register description without brackets: the same words as the long sentence, joined with
/// `with ... and ...` instead of a parenthetical list.
fn reg_plain(what: &str) -> Option<String> {
    if let Some((head, rest)) = what.split_once(" shift register") {
        let (n_part, kind0) = head.split_once("-bit ")?;
        let kind = if kind0.contains("universal") {
            "universal"
        } else if kind0.contains("parallel-in") {
            "parallel-in"
        } else {
            kind0
        };
        let mut tail = rest.to_string();
        let mut extra: Vec<String> = vec![];
        if tail.ends_with(')') {
            if let Some(open) = tail.rfind(" (") {
                extra = tail[open + 2..tail.len() - 1].split(", ").map(|x| x.to_string()).collect();
                tail.truncate(open);
            }
        }
        let with = match extra.len() {
            0 => String::new(),
            1 => format!(" with {}", extra[0]),
            n => format!(" with {} and {}", extra[..n - 1].join(", "), extra[n - 1]),
        };
        return Some(format!("{n_part}-bit {kind} shift register{tail}{with}"));
    }
    Some(what.replace(" (0 to 9)", ""))
}

// ---------------------------------------------------------------------------------------------------- flip-flops, latches

fn seq_text(_rec: &Value, _e: &Value, long: &str) -> Option<(String, String)> {
    let k = long.find(": the vendor model is a ")?;
    let mut prefix = long[..k].to_string();
    let after = &long[k + ": the vendor model is a ".len()..];
    let kind_txt = after.split(", ").next()?;
    let vdd = num_after(long, "in ngspice at ")?;
    let mixed = prefix.ends_with(" (set and reset of opposite polarity)");
    if mixed {
        prefix.truncate(prefix.len() - " (set and reset of opposite polarity)".len());
    }
    let (nu, kind_in) = if let Some(rest) = prefix.strip_prefix(|c: char| c.is_ascii_digit()) {
        // "{nu}-unit package of one {kind} each"
        let d: String = prefix.chars().take_while(|c| c.is_ascii_digit()).collect();
        let nu: usize = d.parse().ok()?;
        let inner = rest.strip_prefix("-unit package of one ")?.strip_suffix(" each")?;
        (nu, inner.to_string())
    } else {
        (1usize, prefix.clone())
    };
    let kind_txt = if nu > 1 { kind_in } else { kind_txt.to_string() };
    let kind_plain = kind_txt
        .replace(" (some of them inverted)", " with some inputs inverted")
        .replace(" (inverted J / K inputs)", " with inverted J / K inputs");
    if nu == 1 && prefix != kind_txt {
        return None;
    }
    let edge = if after.contains(", clocked on the rising edge ") {
        "clocked on the rising edge"
    } else if after.contains(", clocked on the falling edge ") {
        "clocked on the falling edge"
    } else if after.contains(", transparent while the enable is high ") {
        "transparent while the enable is high"
    } else if after.contains(", transparent while the enable is low ") {
        "transparent while the enable is low"
    } else {
        return None;
    };
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(if nu > 1 { format!("{nu}-unit package of one {kind_plain} each") } else { kind_plain.clone() });
    ht.figure(format!("{edge}{}", if mixed { ", set and reset of opposite polarity" } else { "" }));
    if let Some(t) = printed_after(long, "delay ", " measured at 1 pF") {
        ht.figure(format!("delay {t} measured"));
    } else {
        ht.assumed("delay the family value");
    }
    if long.contains("The output-enable pin releases the outputs in the live block") {
        ht.not_modelled("the released state of the outputs");
    }
    if long.contains("The live block has no ") {
        ht.not_modelled("the unused control pins");
    }
    if long.contains("did not force the outputs") {
        ht.not_modelled("the set and reset pins");
    }
    Some((ht.how(), long.to_string()))
}

fn dff_text(_rec: &Value, _e: &Value, long: &str) -> Option<(String, String)> {
    let vdd = num_after(long, "in ngspice at ")?;
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure("D flip-flop, clocked on the rising edge");
    if let Some(t) = printed_after(long, "clock-to-output delay ", " measured at 1 pF") {
        ht.figure(format!("clock-to-output delay {t} measured"));
    } else {
        ht.assumed("delay 10 ns");
    }
    if long.contains("The live block has no ") {
        ht.not_modelled("the asynchronous pins");
    }
    Some((ht.how(), long.to_string()))
}

fn counter_text(_rec: &Value, _e: &Value, long: &str) -> Option<(String, String)> {
    let vdd = num_after(long, "in ngspice at ")?;
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure("4-bit binary counter");
    ht.figure("counts 0 to 15 on the rising clock edge");
    if let Some(t) = printed_after(long, "clock-to-Q0 delay ", " measured at 1 pF") {
        ht.figure(format!("clock-to-output delay {t} measured"));
    } else {
        ht.assumed("delay 10 ns");
    }
    if let Some(i) = long.find("The live block has no ") {
        let rest = &long[i + "The live block has no ".len()..];
        let names = rest.split_once(": they do nothing there.").map(|x| x.0)?;
        ht.not_modelled(format!("the {} pins outside the live view", names.replace(" / ", " and ")));
    }
    Some((ht.how(), long.to_string()))
}

// ---------------------------------------------------------------------------------------------------- two-input gates

/// A two-input gate record: the powered `inv_p` / `buf_p` / `and2_p` / `or2_p` / `nand2_p` / `nor2_p` / `xor2_p`
/// or the fixed-supply bare kinds. The current long sentence names the threshold text, the optional Schmitt clause
/// and the family supply range; the short sentence carries the same figures in the current order.
fn gate_text(_rec: &Value, e: &Value, v: &str, long: &str) -> Option<(String, String)> {
    let p = e.get("p")?;
    let what = long.split_once(" from the part name, truth table checked against the vendor model at ").map(|x| x.0)?;
    let vdd = num_after(long, "against the vendor model at ")?;
    let tpd = p.get("tpd").and_then(|x| x.as_f64());
    let powered = v.ends_with("_p");
    let mut ht = HowText::new(format!("Built from the part number, truth table checked at {vdd} V"));
    ht.figure(what);
    if !powered {
        // a gate without supply pins: its own fixed supply value and a threshold at half of it
        let delay_txt = long.rsplit_once(", delay ").map(|x| x.1).unwrap_or("10 ns (default)");
        if tpd.is_some() {
            let dshow = delay_txt.strip_suffix(" measured at 1 pF").unwrap_or(delay_txt);
            ht.figure(format!("delay {dshow} measured"));
        } else {
            ht.assumed("delay 10 ns");
        }
        ht.assumed(format!("threshold at half of {vdd} V"));
        ht.not_modelled("the threshold's change with the supply");
        let detail = format!("{what} from the part name, truth table checked against the vendor model at {vdd} V. The live block has its own supply value and a threshold at half of it, delay {delay_txt}");
        return Some((ht.how(), detail));
    }
    let fam = s(p, "family");
    let schmitt = p.get("schmitt").is_some_and(|x| x.as_f64().unwrap_or(0.0) != 0.0 || x.as_bool() == Some(true))
        || what.ends_with(" with a Schmitt-trigger input");
    let threshold = match fam {
        "hc" | "ahc" | "cd4000" => "threshold at half VCC",
        "hct" | "ls" => "TTL threshold 1.4 V",
        _ => "threshold at half VCC below 2.7 V and 1.4 V above",
    };
    let snap = match fam {
        "hc" | "ahc" | "cd4000" => "half of VCC, the family input levels are 0.3 / 0.7 of VCC",
        "hct" | "ls" => "TTL 1.4 V, the family input levels are 0.8 / 2 V",
        _ => "half of VCC below 2.7 V and TTL 1.4 V above",
    };
    let (vlo, vhi) = bs_engine::devices::ext::common::Family::parse(fam).map_or((2.0, 5.5), |f| f.vrange());
    let delay_txt = printed_after(long, "delay ", " (family default ")?.to_string();
    let fam_default = printed_after(long, "(family default ", ")").map(str::to_string).unwrap_or_else(|| eng(family_tpd(fam, vdd)).trim().to_string());
    let (vcc, gnd) = long.split_once("powered from the part's own ")?.1.split_once(" pins:")?.0.split_once(" / ")?;
    if tpd.is_some() {
        let dshow = delay_txt.strip_suffix(" measured at 1 pF").unwrap_or(&delay_txt);
        ht.figure(format!("delay {dshow} measured"));
    } else {
        ht.assumed(format!("delay {}", ns_of(family_tpd(fam, vdd))));
    }
    ht.figure(threshold);
    if schmitt {
        ht.figure("hysteresis 15 % of VCC");
    }
    ht.figure(format!("powered from {vcc} and {gnd}"));
    ht.figure(format!("output levels follow the supply from {} V to {} V", volts(vlo), volts(vhi)));
    let detail = format!(
        "{what} from the part name, truth table checked against the vendor model at {vdd} V. Live block `gate` {v}, family {fam}, powered from the part's own {vcc} / {gnd} pins: its input snaps at the family threshold ({snap}{}) and its output levels follow the supply in the circuit (supply range {} V to {} V); delay {delay_txt} (family default {fam_default})",
        if schmitt { "; the Schmitt-trigger input adds 15 % of VCC of hysteresis" } else { "" },
        volts(vlo),
        volts(vhi),
    );
    Some((ht.how(), detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(rec: &str) -> Value {
        serde_json::from_str(rec).unwrap()
    }

    #[test]
    fn stored_old_records_rebuild_to_the_short_user_text() {
        let Ok(input) = std::env::var("BSPICE_RETEXT") else { return };
        let out = std::env::var("BSPICE_RETEXT_OUT").unwrap_or_default();
        let mut n = 0usize;
        let mut skipped = 0usize;
        let mut by_family = std::collections::BTreeMap::<String, usize>::new();
        let mut rebuilt = String::new();
        for l in std::fs::read_to_string(&input).unwrap().lines().filter(|l| !l.trim().is_empty()) {
            let row: Value = serde_json::from_str(l).unwrap();
            let id = s(&row, "id").to_string();
            let rec = row.get("record").unwrap();
            match rebuild(rec) {
                Some((how, detail)) => {
                    let problems = how_problems(&how);
                    assert!(problems.is_empty(), "{}: {how:?} {problems:?}", id);
                    assert!(how.chars().count() <= HOW_MAX, "{}: {how} ({} chars)", id, how.chars().count());
                    assert!(!detail.is_empty(), "{id}: empty detail");
                    let e = rec.get("equiv").unwrap();
                    let fam = format!("{}/{}", s(e, "type"), s(e, "variant"));
                    *by_family.entry(fam).or_default() += 1;
                    rebuilt.push_str(&serde_json::to_string(&json!({"id": id, "how": how, "detail": detail})).unwrap());
                    rebuilt.push('\n');
                    n += 1;
                },
                None => skipped += 1,
            }
        }
        if !out.is_empty() {
            std::fs::write(&out, rebuilt).unwrap();
        }
        eprintln!("rebuilt {n} texts from {input}, skipped {skipped}");
        for (f, c) in &by_family {
            eprintln!("  {f}: {c}");
        }
        assert!(n > 0);
    }

    /// A few stored old-format records: the long bench sentence is `how` and there is no `detail`; the rebuild
    /// produces the short user sentence and keeps the long sentence in `detail`.
    #[test]
    fn an_old_long_record_gives_its_short_user_text() {
        // a truth table whose delay passes on the absolute floor (26.1 % relative, 2 ns floor)
        let rec = line(r#"{"how":"combinational truth table measured in ngspice at 5 V: all 16 input patterns of 4 input pins (A B C D) against 10 outputs (Y0 Y1 Y2 Y3 Y4 Y5 Y6 Y7 Y8 Y9). Live block `gate` lut4x10, family ls, tr 1.32 ns and tpd 4.99 ns fitted to the 10-90 % edge times and 50 % crossings of 10 measured data edges at 10 kOhm (measured 50 % delay 4.34 n..7.86 n, live 50 % delay 5.35 n..6 n, fitted edge error 26.1 %, limit 20 %, absolute floor 2 ns (more than 5 % of the family's default delay)); the live block's edge and delay reproduce the vendor's data edges; released outputs are not delayed separately.","equiv":{"type":"gate","variant":"lut4x10","p":{"family":"ls","tpd":4.988e-9,"tr":1.316e-9,"tt":"efff","vcc":5.0},"pins":[0,1,2,3,4,5,6,7,8,9,10,11,12,13]},"err":0.2607,"limit":0.2,"max":0.2607,"band":[0.0,0.0]}"#);
        let (how, detail) = rebuild(&rec).expect("truth table");
        assert_eq!(how, "Measured on the vendor model at 5 V. Truth table over all 16 input patterns, 4 inputs and 10 outputs, delay 4.99 ns fitted, error 26.1 % within the 2 ns tolerance.");
        assert!(detail.starts_with("combinational truth table measured in ngspice at 5 V"));
        assert!(how_problems(&how).is_empty());

        // a powered 3-input gate: the long sentence stays, the user sentence names the supply pins
        let rec = line(r#"{"how":"3-input NAND gate: the vendor model's truth table (8 input combinations) was measured in ngspice at 3.3 V and matches. Live block `gate` nand3_p, family lvc, delay 2.19 ns measured at 1 pF","equiv":{"type":"gate","variant":"nand3_p","p":{"family":"lvc","tpd":2.19e-9},"pins":[1,2,3,0,4,5]},"err":0.0,"limit":0.2,"max":0.0,"band":[0.0,0.0]}"#);
        let (how, detail) = rebuild(&rec).expect("powered wide gate");
        assert_eq!(how, "Measured on the vendor model at 3.3 V. 3-input NAND gate, powered from the part's supply pins, truth table over 8 input combinations, delay 2.19 ns measured.");
        assert_eq!(detail, rec["how"].as_str().unwrap());

        // a 4-bit counter: the unused pins move to "Not modelled"
        let rec = line(r#"{"how":"4-bit binary counter: the vendor model counts 0 to 15 on the rising clock edge (20 clocks, count unchanged at the falling edge) in ngspice at 5 V with MR high, PE high, CEP high, CET high held). Live block `counter4`, clock-to-Q0 delay 17.7 ns measured at 1 pF. The live block has no MR / PE / CEP / CET / TC: they do nothing there.","equiv":{"type":"counter4","p":{"tpd":1.771e-8,"vdd":5.0},"pins":[2,3,4,5,6]},"err":0.0,"limit":0.2,"max":0.0,"band":[0.0,0.0]}"#);
        let (how, _) = rebuild(&rec).expect("counter");
        assert_eq!(how, "Measured on the vendor model at 5 V. 4-bit binary counter, counts 0 to 15 on the rising clock edge, clock-to-output delay 17.7 ns measured. Not modelled: the MR and PE and CEP and CET and TC pins outside the live view.");

        // a shift register: the edge and the load go in the user sentence, the storage timing stays in `detail`
        let rec = line(r#"{"how":"4-bit parallel-load shift register (JK first stage): the vendor model reproduces the engine unit on every clock slot of a 70-slot pseudo-random run (random controls and data, outputs sampled before and after each clock pulse) in ngspice at 5 V, rising clock edge, asynchronous clear, load on the clock edge. Live block `gate` sr4_jk_clr_ld, family ls, delay 18.1 ns measured at 1 pF. The live block has no qdb: they stay open.","equiv":{"type":"gate","variant":"sr4_jk_clr_ld","p":{"family":"ls","inv":6,"sld":1,"tpd":1.806e-8,"vcc":5.0},"pins":[2,0,1,3,4,5,6,7,8]},"err":0.0,"limit":0.2,"max":0.0,"band":[0.0,0.0]}"#);
        let (how, _) = rebuild(&rec).expect("shift register");
        assert_eq!(how, "Measured on the vendor model at 5 V. 4-bit parallel-load shift register with JK first stage, delay 18.1 ns measured, rising clock edge, asynchronous clear, load on the clock edge. Not modelled: the output pins left open.");

        // a JK flip-flop: the edge only; the held pins stay in `detail`
        let rec = line(r#"{"how":"JK flip-flop: the vendor model is a JK flip-flop, clocked on the rising edge (16 clocks with pseudo-random data, the set / reset pins were pulsed and force the outputs in ngspice at 5 V with clrbar high held). Live block `gate` ff_jk_r, family ls, delay 11.9 ns measured at 1 pF.","equiv":{"type":"gate","variant":"ff_jk_r","p":{"family":"ls","slow":1,"tpd":1.191e-8,"vcc":5.0},"pins":[0,1,2,3,4,5]},"err":0.0,"limit":0.2,"max":0.0,"band":[0.0,0.0]}"#);
        let (how, _) = rebuild(&rec).expect("flip-flop");
        assert_eq!(how, "Measured on the vendor model at 5 V. JK flip-flop, clocked on the rising edge, delay 11.9 ns measured.");

        // a D flip-flop with asynchronous pins; a D latch has no delay figure
        let rec = line(r#"{"how":"D flip-flop: the vendor model captures D on the rising clock edge and holds it (8 clock edges with the data inverted after each edge, Q and QN complementary) in ngspice at 5 V with clrbar low, prebar low held). Live block `dff`, clock-to-output delay 12.4 ns measured at 1 pF. The live block has no clrbar / prebar: they do nothing there.","equiv":{"type":"dff","p":{"tpd":1.239e-8,"vdd":5.0},"pins":[0,1,2,3]},"err":0.0,"limit":0.2,"max":0.0,"band":[0.0,0.0]}"#);
        let (how, _) = rebuild(&rec).expect("d flip-flop");
        assert_eq!(how, "Measured on the vendor model at 5 V. D flip-flop, clocked on the rising edge, clock-to-output delay 12.4 ns measured. Not modelled: the asynchronous pins.");

        // a tri-state buffer: the delay is the family value
        let rec = line(r#"{"how":"tri-state buffer: the vendor model drives the output as the input when the enable pin is low and leaves it high-impedance when it is high (measured in ngspice at 5 V with a 10 kOhm load to mid-supply). Live block `gate` tri_buf, family ls, the family's default delay","equiv":{"type":"gate","variant":"tri_buf","p":{"family":"ls","vcc":5.0},"pins":[0,1,2]},"err":0.0,"limit":0.2,"max":0.0,"band":[0.0,0.0]}"#);
        let (how, _) = rebuild(&rec).expect("tri-state buffer");
        assert_eq!(how, "Measured on the vendor model at 5 V. Tri-state buffer, drives the output as the input while the enable is low and releases it when high. Assumed: delay 10 ns.");
    }
}
