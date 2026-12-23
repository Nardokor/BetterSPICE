//! The families that grew up inside `equiv_multi.rs` (vendor network, power MOSFET, logic gate, wide gate, D flip-flop,
//! sequential, counter, register, tri-state buffer, IGBT, measured truth table), each behind the [`Family`] interface.
//!
//! The measurement and fit code stays in `../equiv_multi.rs` and in the family files; these are the thin adapters that
//! say when a family applies and hand its record back, so `models equiv --family multi` and `models generic` try every
//! family the same way.

use crate::equiv::{EquivJob, EquivOut};
use crate::ng::NgFail;

use super::family::Family;
use super::*;

/// The mode a job works in: its own (`nport`, a forced family name), or for `multi` the family `classify` gives the part.
fn mode_of(job: &EquivJob, pins: &[String]) -> String {
    if job.mode == "multi" && job.kind == "igbt" {
        "igbt".into()
    } else if job.mode == "multi" {
        classify(&job.mpn, pins).to_string()
    } else {
        job.mode.clone()
    }
}

/// `logic-run` and the like: the short message a failed bench leaves in `why`.
fn run_reason(title: &str, f: &NgFail) -> String {
    format!("{title}: {}", f.message.chars().take(160).collect::<String>())
}

/// The vendor's own network of engine primitives (`network.rs`): tried for every multi-pin job except the N-port retry.
pub struct NetworkFamily;

impl Family for NetworkFamily {
    fn name(&self) -> &'static str {
        "network"
    }

    fn applies(&self, job: &EquivJob, _pins: &[String]) -> bool {
        job.mode != "nport"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        // the network record carries its own normalised limit (1.0 on the bench) and over_limit; an over-limit record
        // is a real candidate the automatic run keeps and flags
        network::try_network(job, rig, pins, why)
    }

    /// The vendor's own network is exact: a block fit is taken instead when this network fits as well.
    fn yields_to_network(&self) -> bool {
        true
    }
}

/// Power MOSFETs (`mos`): an engine `nmos` / `pmos` fitted to Id(Vgs), Id(Vds), Ciss / Crss / Coss and the body diode.
pub struct MosFamily;

impl Family for MosFamily {
    fn name(&self) -> &'static str {
        "mos"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) == "mos"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some((nodes, d, g, s, thermal)) = mos_nodes(pins) else {
            *why = Some("mos-pins: the pins are not a drain, a gate and a source".into());
            return Ok(None);
        };
        rig.nodes = nodes;
        match measure_mos(rig, thermal) {
            Ok(data) => match fit_mos(&data.curves) {
                Some(f) => {
                    let kelvin: Vec<(usize, usize)> = (0..pins.len()).filter(|&k| role(&pins[k]) == Role::SourceAlias).map(|k| (k, s)).collect();
                    let o = mos_pair::with_leads(mos_record_any(job, &data, &f, [d, g, s]), &kelvin);
                    if let Some(m) = mos_fit_problem(&f) {
                        *why = Some(m);
                    }
                    Ok(Some(o))
                }
                None => {
                    *why = Some("mos-no-fit: no level-1 fit could be started from the measured curves".into());
                    Ok(None)
                }
            },
            Err(f) => {
                if f.fatal || rig.dead {
                    return Err(f);
                }
                *why = Some(run_reason("mos-run", &f));
                Ok(None)
            }
        }
    }
}

/// Logic gates (`logic`): the 74/54 (or generic AND2 ...) function the name gives, truth table checked.
pub struct LogicFamily;

impl Family for LogicFamily {
    fn name(&self) -> &'static str {
        "logic"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) == "logic"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some(g) = gate_of(&job.mpn, pins) else {
            *why = Some("logic-pins: the part number gives no gate function or the pins are not A / B / Y (+ supply)".into());
            return Ok(None);
        };
        let gp = gate_pins(pins, g.inputs).unwrap();
        rig.nodes = vec!["0".into(); pins.len()];
        match measure_gate(rig, pins, &g, &gp) {
            Ok((ok, rows)) if ok == rows => {
                let tpd = measure_tpd(rig, pins, &g, &gp);
                Ok(Some(gate_record(job, &g, &gp, tpd, pins)))
            }
            Ok((ok, rows)) => {
                *why = Some(format!("logic-mismatch: the vendor model gives the {} truth table in {ok} of {rows} rows", g.kind));
                Ok(None)
            }
            Err(f) => {
                if f.fatal || rig.dead {
                    return Err(f);
                }
                *why = Some(run_reason("logic-run", &f));
                Ok(None)
            }
        }
    }
}

/// Gates with 3 to 8 inputs (`wide`): the measured truth table must be exactly AND, NAND, OR or NOR.
pub struct WideFamily;

impl Family for WideFamily {
    fn name(&self) -> &'static str {
        "wide"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) == "wide"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some(w) = wide_pins(pins) else {
            *why = Some("wide-pins: the pins are not 3 to 8 inputs, one output and optional supply / ground".into());
            return Ok(None);
        };
        let (fam, vdd) = logic_family(&job.mpn);
        rig.nodes = vec!["0".into(); pins.len()];
        match measure_wide(rig, pins, &w, vdd) {
            Ok(Ok((kind, od))) => {
                let tpd = measure_tpd_wide(rig, pins, &w, kind, vdd, od);
                Ok(Some(wide_record(job, &w, kind, vdd, fam, tpd, od)))
            }
            Ok(Err(m)) => {
                *why = Some(format!("wide-mismatch: {m}"));
                Ok(None)
            }
            Err(f) => {
                if f.fatal || rig.dead {
                    return Err(f);
                }
                *why = Some(run_reason("wide-run", &f));
                Ok(None)
            }
        }
    }
}

/// The D flip-flop bench (`dff`), with the sequential bench as its fallback for controls it cannot read.
pub struct DffFamily;

impl Family for DffFamily {
    fn name(&self) -> &'static str {
        "dff"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) == "dff"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let (fam, vdd) = logic_family(&job.mpn);
        if let Some(f) = ff_pins(pins) {
            rig.nodes = vec!["0".into(); pins.len()];
            match measure_dff(rig, pins, &f, vdd) {
                Ok(Ok(c)) => return Ok(Some(dff_record(job, &f, &c, pins, vdd))),
                Ok(Err(m)) => *why = Some(format!("dff-mismatch: {m}")),
                Err(e) => {
                    if e.fatal || rig.dead {
                        return Err(e);
                    }
                    *why = Some(run_reason("dff-run", &e));
                }
            }
        }
        // a flip-flop the plain bench refuses (set / reset pins of the other polarity, enables): the sequential bench
        if let Some(o) = try_seq(job, rig, pins, vdd, fam, why)? {
            return Ok(Some(o));
        }
        Ok(None)
    }
}

/// JK flip-flops, D latches and multi-unit registers (`seq`), with the register bench as the shift-register fallback.
pub struct SeqFamily;

impl Family for SeqFamily {
    fn name(&self) -> &'static str {
        "seq"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) == "seq"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let (fam, vdd) = logic_family(&job.mpn);
        if let Some(o) = try_seq(job, rig, pins, vdd, fam, why)? {
            return Ok(Some(o));
        }
        // a shift register with a JK first stage (195 / 199) reads as a JK flip-flop first: the register bench has the last word
        if !reg::reg_pins(pins).is_empty() {
            if let Some(o) = try_reg(job, rig, pins, vdd, fam, why)? {
                return Ok(Some(o));
            }
        }
        Ok(None)
    }
}

/// Modes that reach the counter / register benches (`counter`, `reg`, or any forced mode not named here).
fn counter_mode(job: &EquivJob, pins: &[String]) -> bool {
    !matches!(mode_of(job, pins).as_str(), "" | "mos" | "logic" | "wide" | "dff" | "seq" | "tri" | "nport")
}

/// 4-bit binary counters (`counter`, `reg`): the plain counter bench first.
pub struct CounterFamily;

impl Family for CounterFamily {
    fn name(&self) -> &'static str {
        "counter"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        counter_mode(job, pins)
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let (_, vdd) = logic_family(&job.mpn);
        let Some(c) = cnt_pins(pins) else { return Ok(None) };
        rig.nodes = vec!["0".into(); pins.len()];
        match measure_counter(rig, pins, &c, vdd) {
            Ok(Ok(k)) => Ok(Some(counter_record(job, &c, &k, pins, vdd))),
            Ok(Err(m)) => {
                *why = Some(format!("counter-mismatch: {m}"));
                Ok(None)
            }
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(run_reason("counter-run", &e));
                Ok(None)
            }
        }
    }
}

/// Decade, up / down, dual-clock and falling-edge counters and shift registers (`reg`): the engine's `cnt<N>` / `sr<N>`.
pub struct RegFamily;

impl Family for RegFamily {
    fn name(&self) -> &'static str {
        "reg"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        counter_mode(job, pins)
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let (fam, vdd) = logic_family(&job.mpn);
        try_reg(job, rig, pins, vdd, fam, why)
    }
}

/// Tri-state buffers and inverters (`tri`): measured with both pulls, enable polarity found.
pub struct TriFamily;

impl Family for TriFamily {
    fn name(&self) -> &'static str {
        "tri"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) == "tri"
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let Some(t) = tri_pins(pins) else {
            *why = Some("tri-pins: the pins are not A / Y / an output enable (+ supply)".into());
            return Ok(None);
        };
        let (fam, vdd) = logic_family(&job.mpn);
        rig.nodes = vec!["0".into(); pins.len()];
        match measure_tri(rig, pins, &t, vdd) {
            Ok(Ok((inv, high))) => Ok(Some(tri_record(job, &t, inv, high, vdd, fam))),
            Ok(Err(m)) => {
                *why = Some(format!("tri-mismatch: {m}"));
                Ok(None)
            }
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(run_reason("tri-run", &e));
                Ok(None)
            }
        }
    }
}

/// IGBTs (`igbt`): three plain pins, and a bench that read an IGBT or a name or path that says so.
pub struct IgbtFamily;

impl Family for IgbtFamily {
    fn name(&self) -> &'static str {
        "igbt"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) != "mos" && igbt::igbt_pins(pins) && (job.kind == "igbt" || igbt_hint(job))
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        match igbt::measure_igbt(rig, pins) {
            Ok(Ok((order, data))) => match igbt::fit_igbt(&data) {
                Some(f) => match igbt::igbt_record(job, order, &f, &data) {
                    Ok(o) => Ok(Some(o)),
                    // a real candidate that misses its limit: the generic run can keep it and flag it
                    Err(m) => {
                        *why = Some(m.into());
                        Ok(Some(igbt::igbt_record_any(job, order, &f, &data)))
                    }
                },
                None => {
                    *why = Some("igbt-no-fit: the sweeps carry no current".into());
                    Ok(None)
                }
            },
            Ok(Err(m)) => {
                *why = Some(m);
                Ok(None)
            }
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(run_reason("igbt-run", &e));
                Ok(None)
            }
        }
    }
}

/// A part that is a pure function of its input pins (`comb`): the measured truth table.
pub struct CombFamily;

impl Family for CombFamily {
    fn name(&self) -> &'static str {
        "comb"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        mode_of(job, pins) != "mos" && (job.kind == "logic" || gate_of(&job.mpn, pins).is_some() || (job.kind == "other" && matches!(supply_pins(pins), (Some(_), Some(_)))))
    }

    /// A measured truth table is the part's function: when only its fitted delay misses the limit the table is kept as
    /// the block (`over_limit`, class functional); a wrong table returns `None` and falls through to the N-port.
    fn keeps_over_limit(&self) -> bool {
        true
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let (fam, vdd) = logic_family(&job.mpn);
        rig.nodes = vec!["0".into(); pins.len()];
        let note = |why: &mut Option<String>, m: String| {
            *why = Some(match why.take() {
                Some(w) => format!("{w}. {m}"),
                None => m,
            });
        };
        let mut vdd = vdd;
        let mut r = comb::measure_comb(rig, pins, vdd, &job.id);
        // a model without supply pins has fixed input thresholds, whatever supply its part number suggests (FOSSEE
        // SN74AUP1G58 is a 1.8 V part that switches at 5 V levels)
        if vdd < 5.0 && supply_pins(pins) == (None, None) && !rig.dead && !matches!(r, Ok(Ok(_))) {
            rig.nodes = vec!["0".into(); pins.len()];
            let at5 = comb::measure_comb(rig, pins, 5.0, &job.id);
            if matches!(at5, Ok(Ok(_))) {
                (vdd, r) = (5.0, at5);
            }
        }
        match r {
            Ok(Ok(t)) => Ok(Some(comb::comb_record(job, &t, pins, vdd, fam))),
            Ok(Err(m)) => {
                note(why, m.into());
                Ok(None)
            }
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                note(why, run_reason("comb-run", &e));
                Ok(None)
            }
        }
    }
}
