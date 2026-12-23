//! Power ICs with real pins (DEVICES_EXT B5 `ldo`, `buckic`; B3 `loadsw`)
//! and the `ws2812` addressable LED (B6).
//!
//! LDO: the pass element regulates V(OUT) (fixed: against GND, adj3:
//! V(OUT) - V(ADJ) = vref) with output resistance rout, limited by the
//! dropout (vdo at ilim) and the current limit with smooth min / max, so
//! the regulator moves continuously between regulation, dropout and
//! current limit. Built as an FdBlock: KCL holds (iq IN -> GND).
//!
//! buckic: averaged switch model. The SW pin is driven to D V(IN) behind
//! ron, D an internal state integrating vref - V(FB) (so the external
//! divider sets Vout exactly as in the datasheet), clamped to 0 .. dmax;
//! the input current is D times the switch current. Soft start ramps vref
//! over ss_time after EN rises; PG is open drain at 0.92 vref.
//!
//! loadsw: pass MOSFET whose conductance ramps over t_rise when ON / EN
//! rises; the enable is a comparator at von with hysteresis von_hys and an
//! optional active-low input (`en_low`); with `von_ref` = 1 the comparator
//! measures ON against VIN instead of GND (a gate input that must stand above
//! the supply rail, the high-side switch of a half-bridge power stage); the
//! plain switch limits its current at `ilim` when the part sets it; efuse adds the current limit
//! k_ilim / R_ILIM (ILIM pin held at 1 V, its current measured) and a
//! thermal shutdown after t_flt in limit; ideal_diode conducts while
//! V(IN) > V(OUT) + 20 mV.
//!
//! ws2812: decodes DIN high times (> t_th = 1), keeps the first 24 (GRB)
//! or 32 bits, then repeats DIN on DOUT, latches after a low longer than
//! t_reset; draws idd + sum(colour) i_led / 255 from VDD.

use crate::math::CrMath as _;
use crate::num::ClampF;
use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, Edge, FdBlock, G2};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::{sigmoid, smax, smin, smoothstep};

pub const LDO_VARIANTS: &[&str] = &["fixed3", "adj3", "en5", "en_pg", "neg3", "ams1117", "adj5"];
pub const BUCK_VARIANTS: &[&str] = &["async", "sync", "module"];
pub const LSW_VARIANTS: &[&str] = &["loadsw", "efuse", "ideal_diode", "hiside"];
pub const WS_VARIANTS: &[&str] = &["ws2812b", "sk6812_rgbw"];

const P_FIX3: &[&str] = &["IN", "GND", "OUT"];
const P_ADJ3: &[&str] = &["ADJ", "OUT", "IN"];
const P_EN5: &[&str] = &["IN", "GND", "EN", "NC", "OUT"];
const P_ENPG: &[&str] = &["IN", "OUT", "EN", "PG", "GND"];
const P_NEG3: &[&str] = &["GND", "IN", "OUT"];
const P_1117: &[&str] = &["GND", "OUT", "IN"];
/// MIC2975x / COS2975x TO-247-5 / TO-263-5 adjustable with enable: ADJ is referenced to GND
const P_ADJ5: &[&str] = &["EN", "IN", "GND", "OUT", "ADJ"];
const P_BUCK: &[&str] = &["VIN", "SW", "GND", "FB", "EN", "BST"];
const P_BUCK_PG: &[&str] = &["VIN", "SW", "GND", "FB", "EN", "BST", "PG"];
const P_LSW: &[&str] = &["VIN", "VOUT", "ON", "GND"];
const P_EFUSE: &[&str] = &["VIN", "VOUT", "EN", "ILIM", "GND"];
const P_IDEAL: &[&str] = &["IN", "OUT", "CE", "GND"];
const P_HIS: &[&str] = &["IN", "OUT", "ON", "GND"];
const P_WS: &[&str] = &["VDD", "DOUT", "GND", "DIN"];

pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    Some(match (kind, variant) {
        ("ldo", Some("adj3")) => P_ADJ3,
        ("ldo", Some("en5")) => P_EN5,
        ("ldo", Some("en_pg")) => P_ENPG,
        ("ldo", Some("neg3")) => P_NEG3,
        ("ldo", Some("ams1117")) => P_1117,
        ("ldo", Some("adj5")) => P_ADJ5,
        ("ldo", _) => P_FIX3,
        ("buckic", Some("sync")) => P_BUCK_PG,
        ("buckic", _) => P_BUCK,
        ("loadsw", Some("efuse")) => P_EFUSE,
        ("loadsw", Some("ideal_diode")) => P_IDEAL,
        ("loadsw", Some("hiside")) => P_HIS,
        ("loadsw", _) => P_LSW,
        ("ws2812", _) => P_WS,
        _ => return None,
    })
}

pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    Some(match pin_names(kind, variant)?.len() {
        3 => &[3],
        4 => &[4],
        5 => &[5],
        6 => &[6],
        _ => &[7],
    })
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    Some(match kind {
        "ldo" => vec![
            any("vset"), ge0("vdo"), ge0("vdo0"), gt0("ilim"), ge0("iq"), gt0("vref"), ge0("iadj"), ge0("ven_on"), ge0("psrr_db"), gt0("psrr_fc"), gt0("rout"), gt0("gm"),
            any("lnr"), any("vin_nom"), any("tc"), any("tc2"), range("temp", -273.0, 1000.0), range("tnom", -273.0, 1000.0), ge0("en"), ge0("en_fc"),
            gt0("rdis"), gt0("ren"), range("lnr_dc", 0.0, 1.0), ge0("tss"), ge0("ifold"), gt0("fu"), gt0("rol"), gt0("fp2"), ge0("neg"),
        ],
        "buckic" => vec![gt0("vref"), gt0("fsw"), gt0("ilim"), gt0("ron_hs"), gt0("ron_ls"), ge0("ss_time"), range("dmax", 0.05, 1.0), ge0("ven_on"), ge0("iq"), range("ripple", 0.0, 1.0), gt0("kp"), ge0("deadtime"), ge0("ilim_neg")],
        "loadsw" => vec![gt0("ron"), gt0("t_rise"), gt0("ilim"), gt0("k_ilim"), ge0("von"), ge0("von_hys"), range("en_low", 0.0, 1.0), range("von_ref", 0.0, 1.0), ge0("iq"), range("qod", 0.0, 1.0), gt0("t_flt")],
        "ws2812" => vec![ge0("i_led"), gt0("t_th"), gt0("t_reset"), ge0("idd")],
        _ => return None,
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    let allowed = match p.kind.as_str() {
        "ldo" => LDO_VARIANTS,
        "buckic" => BUCK_VARIANTS,
        "loadsw" => LSW_VARIANTS,
        _ => WS_VARIANTS,
    };
    if let Some(v) = p.variant.as_deref() {
        if !allowed.contains(&v) {
            out.push(variant_err(p, allowed));
        }
    }
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    let names = pin_names(&p.kind, p.variant.as_deref())?;
    let n = p.pins.len().min(names.len());
    // BST is tied to SW inside the buck model (1 Mohm), so a bootstrap cap on it has a DC path
    // (ldo NC carries a 1 nS leak to GND: often a bypass / noise cap pin, e.g. RT9193 BP)
    let optional = (0..n).filter(|&k| names[k] == "PG" || names[k] == "NC" && p.kind != "ldo" || names[k] == "BST" && p.kind != "buckic").collect::<Vec<_>>();
    let groups = vec![(0..n).filter(|k| !optional.contains(k)).collect()];
    Some(DcInfo { groups, vbranches: vec![], ibranches: vec![], optional })
}

fn idx(names: &[&str], s: &str) -> Option<usize> {
    names.iter().position(|x| *x == s)
}

// --------------------------------------------------------------------- ldo

#[derive(Clone, Copy, Debug)]
struct LdoP {
    vset: f64,
    vref: f64,
    adj: bool,
    /// adj5: the error amplifier compares V(ADJ) - V(GND) with vref (MIC29752-style); ADJ sits in the PG slot
    gadj: bool,
    /// adj5: error-amplifier transconductance (A per V at ADJ)
    gm: f64,
    neg: bool,
    has_en: bool,
    has_pg: bool,
    ven_on: f64,
    rout: f64,
    /// dropout slope: (vdo - vdo0) / ilim, ohms; the pass element supplies I at (vin - vout) >= vdo0 + I rdo
    rdo: f64,
    /// dropout at zero current (V), 0 unless the part sets `vdo0`: without it the dropout is I rdo (vdo at ilim)
    vdo0: f64,
    ilim: f64,
    iq: f64,
    iadj: f64,
    /// datasheet extras, all off until the part sets them: line regulation (V per V around `vin_nom`), the temperature
    /// factor of the set voltage, PSRR (the output follows the input ripple by this ratio), foldback current, and the
    /// output-capacitor loop (fixed variants only: DC gain a0, poles fp1 and fp2, open-loop output resistance rol)
    lnr: f64,
    /// `lnr_dc`: with a PSRR, the line regulation acts on the averaged input, so a ripple sees the PSRR alone. Both act on
    /// the direct input otherwise, and a 0.02 %/V part of 82 dB then rejects only 64 dB at every frequency.
    lnr_dc: bool,
    vin_nom: f64,
    tf: f64,
    psrr: Option<f64>,
    ifold: Option<f64>,
    lp: Option<LdoLoop>,
    /// OUT to REF inside the part (S, 1 / `rdis`: the feedback divider and the output discharge) and EN to REF (S,
    /// 1 / `ren`: an open EN is low); 1 Mohm each unless set. At 3.3 V the 1 Mohm alone draws 3.3 uA, eight times the
    /// whole supply current of a 0.42 uA regulator.
    gdis: f64,
    gen: f64,
    /// `rdis` is set: the input current of a light load is exact
    low_iq: bool,
}

#[derive(Clone, Copy, Debug)]
struct LdoLoop {
    a0: f64,
    fp1: f64,
    fp2: f64,
    rol: f64,
}

/// adj3: the overvoltage (V) at which the error amplifier sinks its full `isink` into ADJ.
const ADJ_SINK_V: f64 = 0.02;

/// The width (V) of the EN threshold: the enable is a comparator, the output on from `ven_on` + 5 mV (99 %) and off below
/// `ven_on` - 5 mV. It was 50 mV, and since the enable scales the pass current, a light load stayed in regulation with EN
/// 0.4 V below the threshold (at 0.6 V with 33 uA, PG high: a datasheet's LDO is shut down there). The export uses the same.
pub(crate) const LDO_EN_W: f64 = 1e-3;

/// Node order: IN, OUT, REF (GND or ADJ), EN, PG (missing ones are 0), then the two loop pole nodes when there is a loop.
/// `lp_in` is the low-passed input (NaN: none yet), `ss` the soft-start factor 0..1.
fn ldo_i(p: &LdoP, v: &[f64], i: &mut [f64], lp_in: f64, ss: f64) {
    let (vin, vout, vref_n, ven, vpg) = (v[0], v[1], v[2], v[3], v[4]);
    let s = if p.neg { -1.0 } else { 1.0 };
    // work in "positive" coordinates for the negative regulator
    let (vin, vout, vr) = (s * vin, s * vout, s * vref_n);
    // the target is the reference voltage for both adjustable variants (adj3: ADJ pin; adj5: the feedback pin)
    let mut target = if p.adj || p.gadj { p.vref } else { p.vset };
    if p.tf != 1.0 {
        target *= p.tf;
    }
    if p.lnr != 0.0 {
        let vi = if p.lnr_dc && lp_in.is_finite() { lp_in } else { vin - vr };
        target += p.lnr * (vi - p.vin_nom);
    }
    if let Some(ps) = p.psrr {
        if lp_in.is_finite() {
            target += ps * ((vin - vr) - lp_in);
        }
    }
    // power good compares OUT with the final regulated value, not the soft-start ramp (a datasheet's PG stays low until
    // the output is within its window of the set voltage: following 0.92 x the ramp it went high at the start of the ramp)
    let pg_target = target;
    if ss != 1.0 {
        target *= ss;
    }
    // foldback: the limit falls to `ifold` as the output falls to 0 V
    let ilim = match p.ifold {
        Some(f) if target > 0.0 => f + (p.ilim - f) * ((vout - vr) / target).clamp(0.0, 1.0),
        _ => p.ilim,
    };
    let lpl = if v.len() > 5 { p.lp } else { None };
    let en = if p.has_en { sigmoid((ven - vref_n - p.ven_on) / LDO_EN_W) } else { 1.0 };
    let w = 1e-4 * ilim;
    // adj5: the pass current follows the ADJ error (the external divider closes the loop, as in the datasheet)
    let ireg = if p.gadj {
        // adj5: ADJ referenced to GND (a negative part's ADJ sits at -vref: the sign turns it positive). The target holds
        // the part's own line regulation and PSRR terms (the divider turns them into the output's), as in adj3.
        p.gm * (target - s * (vpg - vref_n))
    } else if let Some(l) = lpl {
        (s * (v[6] - vref_n) - (vout - vr)) / l.rol
    } else {
        (target - (vout - vr)) / p.rout
    };
    // the pass element: headroom above the zero-current dropout, over its slope; 0 slope means a plain resistor (vdo at ilim)
    let ido = (vin - vout - p.vdo0) / p.rdo;
    let ip = smin(smin(ireg, ido, w), ilim, w);
    // the pass element only sources, but the error amplifier can pull OUT down by a small
    // isink (output stage / feedback divider): with no DC load (ceramic caps only, a common
    // board case) OUT stays in regulation with slope 1/rout instead of floating up on the
    // smooth-max tail (singular / runaway op)
    // (the window is >> w so the dropout corner, where smin dips w / 2 below zero, stays inside)
    let isink = 1e-3_f64.min(0.05 * p.ilim);
    // above target + 50 mV the output stage also sinks through 100 ohm (overvoltage clamp):
    // OUT is never flat on the high side, so Newton cannot run away upwards
    // (adj5 has no OUT target of its own: ADJ forced above vref just turns the pass element off)
    let ovp = if p.gadj { 0.0 } else { 1e-2 * ramp2(vout - vr - target - 0.05, 0.01).0 };
    let ipr = ip;
    // quiescent current ramps in smoothly over the first volt (no kink at IN = REF, where an
    // unpowered regulator on a floating island sits)
    let iq = p.iq * (ramp2(vin - vr, 0.2).0 - ramp2(vin - vr - 1.0, 0.2).0);
    // internal feedback divider / active discharge: `rdis` (1 Mohm) OUT -> REF, so a disabled or
    // unpowered regulator still defines OUT (LP5907-style output discharge)
    let ipd = p.gdis * (vout - vr);
    // the sourced part comes from IN, the sunk part goes to REF (never back into IN: an
    // unpowered IN on a weak net would otherwise be driven by the sink current)
    // (zero at ip = 0: no phantom current circulating IN -> REF at zero load)
    let wsp = 0.01 * isink;
    let (ip, isrc, isnk) = if p.adj {
        // adj3 (LM317): REF is the ADJ pin, held only by the divider. The sink goes into ADJ with a transconductance of its
        // own (isink at ADJ_SINK_V of overvoltage), not through the pass element's 1 / rout and the split below: with those
        // the KCL of ADJ went from the divider's 2 mS to 50 S within a microvolt, and the split's slope above 1 next to
        // zero gave it three solutions there, so as OUT came down into regulation from above the solution jumped and the
        // step fell to 1e-12 s (D48: lm317-adjustable-regulator with R1 1234.5 ohm, live and Simulate both stalled). In
        // regulation at more than 0.4 mA the currents are the bits they were.
        let s1 = en * smax(ipr, -isink, 0.1 * isink);
        let src = s1 * sigmoid(s1 / wsp);
        let snk = en * (isink * smoothstep((vout - vr - target) / ADJ_SINK_V) + ovp);
        (src - snk, src, 0.0 - snk)
    } else {
        let ip = en * (smax(ipr, -isink, 0.1 * isink) - ovp);
        // a part that sets `rdis` counts its input current in fractions of a microampere: all of a sourced current comes
        // from IN there (the sigmoid leaves up to 3 uA of the first 50 uA to REF)
        let isrc = if p.low_iq { ip * smoothstep(1.0 + ip / wsp) } else { ip * sigmoid(ip / wsp) };
        (ip, isrc, ip - isrc)
    };
    // currents into the part: IN gives isrc + iq, OUT takes ip, REF takes iq - isnk (adj: iadj out of ADJ)
    i[0] = s * (isrc + iq);
    i[1] = -s * ip + s * ipd;
    i[2] = -s * iq + s * isnk - s * ipd;
    if p.adj {
        // LM317: the quiescent current leaves through OUT, iadj out of ADJ. iadj needs ADJ
        // below IN (an open ADJ pin then floats up toward IN and the output goes to
        // dropout, instead of a constant current source into a floating node)
        let iadj = p.iadj * sigmoid((vin - vr) / 0.2);
        i[1] = -s * ip + s * ipd - s * iq + s * iadj;
        i[2] = -s * iadj + s * isnk - s * ipd;
    }
    i[3] = 0.0;
    if p.gadj {
        // ADJ input: bias current is pA; a 1 nS leak to GND keeps an open ADJ defined
        i[4] = 1e-9 * (vpg - vref_n);
        i[2] -= i[4];
    } else if p.has_pg {
        let good = sigmoid(((vout - vr) - 0.92 * pg_target) / 0.01);
        let g = (1.0 - good) / 50.0 + 1e-9;
        i[4] = g * (vpg - vref_n);
        i[2] -= i[4];
    } else {
        i[4] = 0.0;
    }
    if let Some(l) = lpl {
        // the loop's error amplifier (two poles); the drive carries 1 + 1/a0 so the unloaded output is exactly the target
        let (u1, u2) = (s * (v[5] - vref_n), s * (v[6] - vref_n));
        let a = u1 - l.a0 * (target * (1.0 + 1.0 / l.a0) - (vout - vr));
        let b = u2 - u1;
        i[5] = s * a;
        i[6] = s * b;
        i[2] -= s * (a + b);
    }
}

pub struct Ldo {
    p: LdoP,
    pins: [Option<usize>; 5],
    nets: [usize; 5],
    fd: FdLim,
    en_g: G2,
    /// NC pin: 1 nS to the reference so a stub net on it is defined
    nc: Option<(usize, usize, G2)>,
    v: [f64; 5],
    i: [f64; 5],
    /// output noise density (V/rtHz) and its 1/f corner, soft-start time and the state it needs, the low-passed input
    /// for PSRR (what the last solve used and the accepted time), the loop pole nodes and capacitors
    en: f64,
    en_fc: f64,
    tss: f64,
    t_on: f64,
    was_on: bool,
    /// the last accepted point was a DC solve (its soft-start factor is 1)
    acc_dc: bool,
    /// EN above `ven_on` at the last accepted point: a crossing is an event (the step lands on it and the integration
    /// starts again there), since the output switches within a few mV of EN and a step across it rang (trapezoid)
    en_hi: bool,
    /// the PSRR's input average in the AC analysis
    lag: PsrrLag,
    lp_in: f64,
    lp_solve: f64,
    t_acc: f64,
    /// time constant of the PSRR's input average (s): 1 ms, or 1 / (2 pi `psrr_fc`)
    tau_psrr: f64,
    p1: usize,
    p2: usize,
    cap1: Cap2,
    cap2: Cap2,
    /// the mode and soft-start factor of the last load, for `converged`
    dc_solve: bool,
    ss_solve: f64,
    /// every key but the temperature and the self-heating ones, as built (see `update`)
    sig: String,
}

/// The temperature factor of the output voltage (`tc`, `tc2` around `tnom`) at the part's `temp`.
fn ldo_tf(p: &Part) -> f64 {
    let (tc, tc2) = (p.num("tc", 0.0), p.num("tc2", 0.0));
    let dt = p.num("temp", 25.0) - p.num("tnom", 25.0);
    if tc == 0.0 && tc2 == 0.0 { 1.0 } else { 1.0 + 1e-6 * (tc * dt + tc2 * dt * dt) }
}

fn ldo_sig(p: &Part) -> String {
    let mut k: Vec<(&String, &serde_json::Value)> = p.p.iter().filter(|(k, _)| !matches!(k.as_str(), "temp" | "rth_ja" | "rth_jc" | "rth_ca" | "cth" | "tamb")).collect();
    k.sort_by(|a, b| a.0.cmp(b.0));
    format!("{:?}{:?}", p.variant, k)
}

impl Ldo {
    fn fd_nodes(&self) -> Vec<usize> {
        let mut n = self.nets.to_vec();
        if self.p.lp.is_some() {
            n.push(self.p1);
            n.push(self.p2);
        }
        n
    }
    fn en_side(&self, x: &[f64]) -> bool {
        x[self.nets[3]] - x[self.nets[2]] > self.p.ven_on
    }
    /// the soft-start factor at time t (a DC solve is the steady state: 1)
    fn ss(&self, t: f64, dc: bool) -> f64 {
        if self.tss > 0.0 && !dc {
            ((t - self.t_on) / self.tss).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("fixed3");
        if !LDO_VARIANTS.contains(&var) {
            return Err(variant_err(p, LDO_VARIANTS));
        }
        let names = pin_names("ldo", Some(var)).unwrap();
        let adj = var == "adj3";
        let gadj = var == "adj5";
        let pins = [idx(names, "IN"), idx(names, "OUT"), if adj { idx(names, "ADJ") } else { idx(names, "GND") }, idx(names, "EN"), if gadj { idx(names, "ADJ") } else { idx(names, "PG") }];
        let net = |k: Option<usize>| k.map_or(0, |k| p.nets[k]);
        let nets = [net(pins[0]), net(pins[1]), net(pins[2]), net(pins[3]), net(pins[4])];
        let ilim = p.num("ilim", if var == "ams1117" { 1.0 } else { 0.6 });
        let vdo = p.num("vdo", if var == "ams1117" || adj { 1.2 } else { 0.3 });
        // dropout at zero current (`vdo0`): the pass element supplies I at headroom vdo0 + I (vdo - vdo0) / ilim; without
        // it the dropout is I vdo / ilim (the old model)
        let vdo0 = p.num("vdo0", 0.0).max(0.0);
        let neg = var == "neg3" || p.num("neg", 0.0) > 0.5;
        let lp = LdoP {
            vset: p.num("vset", if var == "neg3" { 5.0 } else { 3.3 }).abs(),
            vref: p.num("vref", if gadj { 1.24 } else { 1.25 }),
            adj,
            gadj,
            gm: p.num("gm", 1e4),
            neg,
            has_en: pins[3].is_some(),
            has_pg: pins[4].is_some() && !gadj,
            ven_on: p.num("ven_on", 1.0),
            rout: p.num("rout", 0.02),
            rdo: ((vdo - vdo0) / ilim).max(1e-3),
            vdo0,
            ilim,
            iq: p.num("iq", 50e-6),
            iadj: p.num("iadj", 50e-6),
            lnr: p.num("lnr", 0.0) * 1e-3,
            lnr_dc: p.num("lnr_dc", 0.0) > 0.5 && p.has("psrr_db"),
            vin_nom: p.num("vin_nom", p.num("vset", if var == "neg3" { 5.0 } else { 3.3 }).abs() + vdo + 1.0),
            tf: ldo_tf(p),
            psrr: p.has("psrr_db").then(|| 10f64.cr_powf(-p.num("psrr_db", 60.0) / 20.0)),
            ifold: p.has("ifold").then(|| p.num("ifold", 0.0).max(0.0)),
            gdis: 1.0 / p.num("rdis", 1e6).max(1.0),
            gen: 1.0 / p.num("ren", 1e6).max(1.0),
            low_iq: p.has("rdis"),
            lp: if p.has("fu") && !adj && !gadj {
                let rout = p.num("rout", 0.02);
                let rol = p.num("rol", 100.0).max(rout * 1.0001);
                let a0 = (rol / rout - 1.0).max(1e-3);
                let fu = p.num("fu", 1e6).max(1.0);
                Some(LdoLoop { a0, fp1: fu / a0, fp2: p.num("fp2", 10.0 * fu).max(1.0), rol })
            } else {
                None
            },
        };
        let nc = idx(names, "NC").filter(|&k| k < p.nets.len()).map(|k| (k, p.nets[k], G2::default()));
        let (en, en_fc) = (p.num("en", 0.0).abs() * 1e-9, p.num("en_fc", 0.0).max(0.0));
        let tss = p.num("tss", 0.0).max(0.0);
        let tau_psrr = 1.0 / (2.0 * std::f64::consts::PI * p.num("psrr_fc", crate::devices::ext::common::PSRR_FC).max(1e-9));
        Ok(Box::new(Ldo {
            p: lp,
            pins,
            nets,
            fd: FdLim::default(),
            en_g: G2::default(),
            nc,
            v: [0.0; 5],
            i: [0.0; 5],
            en,
            en_fc,
            tss,
            t_on: f64::NEG_INFINITY,
            was_on: false,
            acc_dc: false,
            en_hi: false,
            lag: PsrrLag::default(),
            lp_in: f64::NAN,
            lp_solve: f64::NAN,
            t_acc: 0.0,
            tau_psrr,
            p1: 0,
            p2: 0,
            cap1: Cap2::default(),
            cap2: Cap2::default(),
            dc_solve: true,
            ss_solve: 1.0,
            sig: ldo_sig(p),
        }))
    }
}

impl Device for Ldo {
    /// Only a new junction temperature (self-heating) is taken in place: any other edit rebuilds, as it always did.
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        if !crate::devices::selfheat::wants(p) || ldo_sig(p) != self.sig {
            return Ok(false);
        }
        self.p.tf = ldo_tf(p);
        Ok(true)
    }
    fn setup(&mut self, s: &mut Setup) {
        // OUT - REF is step-limited: in current limit and in sink limit the output is flat
        // (1 uS), and Newton otherwise bounces between the two (+600 kV / -1 kV)
        if self.p.lp.is_some() {
            self.p1 = s.internal("pole1");
            self.p2 = s.internal("pole2");
            self.cap1 = Cap2::new(s, self.p1, self.nets[2]);
            self.cap2 = Cap2::new(s, self.p2, self.nets[2]);
        }
        let nodes = self.fd_nodes();
        self.fd = FdLim::new(s, &nodes, &[(1, 2), (0, 2)], 1.0).fine();
        if self.p.psrr.is_some() {
            self.lag = PsrrLag::new(s, &nodes, self.nets[0], self.nets[2], self.tau_psrr);
        }
        // EN input: `ren` (1 Mohm) to the reference so an open EN is defined (low)
        self.en_g = G2::new(s, self.nets[3], self.nets[2]);
        if let Some((_, n, g)) = self.nc.as_mut() {
            *g = G2::new(s, *n, self.nets[2]);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let p = self.p;
        // a DC solve is the steady state (input low-pass = input): no ripple term, as for `reg`
        let lp = if cx.mode == crate::engine::Mode::Dc { f64::NAN } else { self.lp_in };
        let ss = self.ss(cx.t, cx.mode == crate::engine::Mode::Dc);
        (self.dc_solve, self.ss_solve) = (cx.mode == crate::engine::Mode::Dc, ss);
        self.fd.load(cx, |v, i| ldo_i(&p, v, i, lp, ss));
        if let Some(l) = p.lp {
            let tp = 2.0 * std::f64::consts::PI;
            self.cap1.load(cx, 1.0 / (tp * l.fp1));
            self.cap2.load(cx, 1.0 / (tp * l.fp2));
        }
        if self.p.has_en {
            self.en_g.conductance(cx, self.p.gen);
        }
        if let Some((_, _, g)) = &self.nc {
            g.conductance(cx, 1e-9);
        }
    }
    /// The currents are settled too: behind the output's 50 S the node voltages alone left the supply current of an unloaded
    /// part microamperes off. To 1 nA for a part that sets `rdis` (its supply current counts in fractions of a microampere),
    /// to 50 nA at the operating point of any other.
    fn converged(&self, x: &[f64]) -> bool {
        if !self.p.low_iq && !self.dc_solve {
            return true;
        }
        let (p, lp, ss) = (self.p, if self.dc_solve { f64::NAN } else { self.lp_in }, self.ss_solve);
        self.fd.settled(x, if self.p.low_iq { 1e-9 } else { 5e-8 }, |v, i| ldo_i(&p, v, i, lp, ss))
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        if self.en > 0.0 && !self.p.gadj {
            // the output's voltage noise as a current across the output resistance (with the loop: into pole 1)
            let (a, k) = match self.p.lp {
                Some(l) => (self.p1, l.a0),
                None => (self.nets[1], 1.0 / self.p.rout),
            };
            let w = (self.en * k) * (self.en * k);
            out.push(crate::noise::NoiseSrc { name: "vldo", a, b: self.nets[2], white: w, flicker: w * self.en_fc, fexp: 1.0 });
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let s = if self.p.neg { -1.0 } else { 1.0 };
        let vin = s * (a.x[self.nets[0]] - a.x[self.nets[2]]);
        self.lp_solve = if a.dc { f64::NAN } else { self.lp_in };
        self.t_acc = a.t;
        self.acc_dc = a.dc;
        let mut changed = false;
        if self.p.has_en {
            let hi = self.en_side(a.x);
            changed = !a.dc && hi != self.en_hi;
            self.en_hi = hi;
        }
        if self.tss > 0.0 {
            // a soft start counts from the moment the input comes up and starts again at every power-up, as the export's
            // timer. While the input is down the target is 0: the factor was 1 until the input first came up, so a
            // transient starting from a dead input had the output follow the input up to 1 V and fall back before the ramp.
            let up = vin >= 1.0;
            if a.dc {
                self.t_on = if up { f64::NEG_INFINITY } else { f64::INFINITY };
            } else if up && !self.was_on {
                self.t_on = a.t;
            } else if !up {
                self.t_on = f64::INFINITY;
            }
            self.was_on = up;
        }
        if self.p.psrr.is_some() {
            if a.dc || !self.lp_in.is_finite() {
                self.lp_in = vin;
            } else {
                let k = ((a.t - a.t_prev) / self.tau_psrr).min(1.0);
                self.lp_in += (vin - self.lp_in) * k;
            }
            if a.dc {
                // the AC analysis's share of the average: d(currents)/d(average) at this operating point
                let nodes = self.fd_nodes();
                let v: Vec<f64> = nodes.iter().map(|&n| a.x[n]).collect();
                let (mut i0, mut i1) = (vec![0.0; nodes.len()], vec![0.0; nodes.len()]);
                // the step keeps a high-gm error amplifier (adj5, gm 1e4, psrr_db 0) inside the pass element's linear region: at
                // 1e-6 V the perturbed pass current hit the -isink clamp, so the lag's derivative was underestimated and the
                // ripple cancellation failed (a 0 dB PSRR parameter read as +1 dB instead of the modelled rejection).
                let d = 1e-9 * self.lp_in.abs().max(1.0);
                ldo_i(&self.p, &v, &mut i0, self.lp_in, 1.0);
                ldo_i(&self.p, &v, &mut i1, self.lp_in + d, 1.0);
                self.lag.set(Some(i0.iter().zip(&i1).map(|(a, b)| s * (b - a) / d).collect()));
            }
        }
        changed
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        self.p.has_en && self.en_side(a.x) != self.en_hi
    }
    fn ac_load(&self, w: f64, m: &mut [crate::num::C64]) {
        self.lag.stamp(w, m);
    }
    fn ac_load_lag(&self) -> bool {
        true
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let nodes = self.fd_nodes();
        let mut v = [0.0; 7];
        let mut i = [0.0; 7];
        for (k, &n) in nodes.iter().enumerate() {
            v[k] = x[n];
        }
        ldo_i(&self.p, &v[..nodes.len()], &mut i[..nodes.len()], self.lp_solve, self.ss(self.t_acc, self.acc_dc));
        if nodes.len() > 5 {
            // the pole nodes' current returns through REF inside the part
            let s = if self.p.neg { -1.0 } else { 1.0 };
            i[2] += s * (i[5] * s + i[6] * s);
        }
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for k in 0..5 {
            if let Some(pin) = self.pins[k] {
                out[pin] += i[k];
            }
        }
        if let (true, Some(e), Some(r)) = (self.p.has_en, self.pins[3], self.pins[2]) {
            let ie = (x[self.nets[3]] - x[self.nets[2]]) * self.p.gen;
            out[e] += ie;
            out[r] -= ie;
        }
        if let (Some((k, n, _)), Some(r)) = (&self.nc, self.pins[2]) {
            let i = (x[*n] - x[self.nets[2]]) * 1e-9;
            out[*k] += i;
            out[r] -= i;
        }
        let _ = (self.v, self.i);
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("vout", x[self.nets[1]] - x[self.nets[2]]));
    }
}

// ------------------------------------------------------------------ buckic

#[derive(Clone, Copy, Debug)]
struct BuckP {
    ron: f64,
    /// on-resistance the inductor current meets while the high side is off, in the averaged form's loss: `ron_ls` for
    /// `sync`, `ron_hs` for the others (whose diode stands outside the part)
    ron_off: f64,
    dmax: f64,
    kp: f64,
    ilim: f64,
    /// forced-PWM negative (sink) current limit, A; 0 = the inductor current never reverses (PFM / diode emulation)
    ineg: f64,
    /// the low-side switch is in the part (`sync`, `module`): its body diode holds SW of a disabled part near ground
    ls_diode: bool,
}

/// Averaged current-mode buck. Nodes: VIN, SW, GND, C (integrator), FB.
/// The switch node sources the inductor current I = clamp(kp e + C, -ineg, ilim)
/// (e = vref - V(FB)) as long as V(SW) stays below dmax V(IN); the input
/// draws I V(SW) / V(IN) (+ I^2 R / V(IN) losses, R = the two switches weighted by the duty), so power balances.
fn buck_core(p: &BuckP, en: f64, vr: f64, v: &[f64]) -> (f64, f64) {
    let (vin, vsw, vg, c, vfb) = (v[0] - v[2], v[1] - v[2], v[2], v[3], v[4] - v[2]);
    let _ = vg;
    let e = vr - vfb;
    let w = 1e-4 * p.ilim;
    let ic = smin(p.kp * e + c, p.ilim, w);
    // compliance: V(SW) cannot exceed dmax V(IN): the headroom acts as a 10 S source
    // impedance (the old sigmoid let a lightly loaded output in dropout rise above VIN)
    let head = 10.0 * (p.dmax * vin - vsw);
    // one smooth floor: a second one here added w / 2 (275 uA at a 5.5 A limit), and a lighter load than that let the
    // output run up to VIN
    let i = en * smax(smin(ic, head, w), -p.ineg, w);
    (i, (vsw / vin.max(0.1)).clamp(0.0, 1.0))
}

fn buck_i(p: &BuckP, en: f64, vr: f64, v: &[f64], i: &mut [f64]) {
    let (isrc, duty) = buck_core(p, en, vr, v);
    let ron = p.ron_off + duty * (p.ron - p.ron_off);
    let vin = (v[0] - v[2]).max(0.1);
    let vsw = v[1] - v[2];
    // 1 uS SW -> GND (switch-node leakage): a disabled buck still defines SW and its output
    // high-side body diode SW -> VIN (0.1 ohm beyond 0.5 V): SW cannot float above VIN
    let vin_raw = v[0] - v[2];
    let ibd = ramp2(vsw - vin_raw - 0.5, 0.05).0 / 0.1;
    // low-side body diode GND -> SW: a load that pulls at a disabled output meets it, not kilovolts below ground
    let ibl = if p.ls_diode { ramp2(-vsw - 0.5, 0.05).0 / 0.1 } else { 0.0 };
    i[1] = -isrc + 1e-6 * vsw + ibd - ibl;
    i[0] = isrc * vsw.max(0.0) / vin + isrc * isrc * ron / vin - ibd;
    i[2] = -(i[0] + i[1]);
    // anti-windup: the integrator state (amps) is held within -0.1 .. 1.1 ilim by 10 S beyond
    // a hyperbolic knee; in dropout (Vout setpoint above dmax VIN) or with no load it used to
    // wind up against the 1 nS leak to ~1e8 and the op did not converge
    let c = v[3];
    let w = 1e-3 * p.ilim;
    let knee = |x: f64| ramp2(x, w).0;
    i[3] = 10.0 * (knee(c - 1.1 * p.ilim) - knee(-0.1 * p.ilim - p.ineg - c));
    i[4] = 0.0;
}

/// Switching (ripple) form, transient only: high side sh / ron_hs from VIN to SW, low side
/// (sync) sl / ron_ls from SW to GND; the duty integrator node keeps its anti-windup.
fn buck_sw_i(p: &BuckP, ron_ls: f64, sync: bool, sh: f64, sl: f64, v: &[f64], i: &mut [f64]) {
    let (vin, vsw) = (v[0] - v[2], v[1] - v[2]);
    let ih = sh / p.ron * (vin - vsw);
    let il = sl / ron_ls * vsw;
    // high-side body diode SW -> VIN
    let ibd = ramp2(vsw - vin - 0.5, 0.05).0 / 0.1;
    // sync: low-side body diode GND -> SW carries the inductor current in the dead time
    let ibl = if sync { ramp2(-vsw - 0.5, 0.05).0 / 0.1 } else { 0.0 };
    i[0] = ih - ibd;
    i[1] = -ih + il + 1e-6 * vsw + ibd - ibl;
    i[2] = -(i[0] + i[1]);
    let c = v[3];
    let w = 1e-3 * p.ilim;
    let knee = |x: f64| ramp2(x, w).0;
    i[3] = 10.0 * (knee(c - 1.1 * p.ilim) - knee(-0.1 * p.ilim - c));
    i[4] = 0.0;
}

pub struct BuckIc {
    id: String,
    nets: Vec<usize>,
    pv: BuckP,
    fd: FdLim,
    dnode: usize,
    st: usize,
    h: [usize; 3],
    pg: Option<(usize, G2)>,
    vref: f64,
    ss: f64,
    ven_on: f64,
    iq: f64,
    sup: G2,
    /// BST -> SW 1 Mohm (bootstrap pin defined)
    bst: Option<G2>,
    /// EN -> VIN 1 Mohm pull-up (an open EN enables, like most buck ICs)
    en_pull: G2,
    en_on: bool,
    t_en: f64,
    en_e: Edge,
    t_acc: f64,
    /// enable factor and reference of the last operating-point load, for `converged`; none after a transient load
    dc_load: Option<(f64, f64)>,
    diags: Vec<Diag>,
    /// switching form in the transient (`ripple` = 1): peak current mode at fsw
    ripple: bool,
    sync: bool,
    t_per: f64,
    ron_ls: f64,
    dt: f64,
    hs: Edge,
    ls: Edge,
    t_tick: f64,
    t_next: f64,
    hs_on: bool,
    tran: bool,
}

impl BuckIc {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("async");
        if !BUCK_VARIANTS.contains(&var) {
            return Err(variant_err(p, BUCK_VARIANTS));
        }
        Ok(Box::new(BuckIc {
            id: p.id.clone(),
            nets: p.nets.clone(),
            pv: BuckP { ron: p.num("ron_hs", 0.1), ron_off: if var == "sync" { p.num("ron_ls", 0.08) } else { p.num("ron_hs", 0.1) }, dmax: p.num("dmax", 0.95), kp: p.num("kp", 2.0), ilim: p.num("ilim", 3.0), ineg: p.num("ilim_neg", 0.0), ls_diode: var != "async" },
            fd: FdLim::default(),
            dnode: 0,
            st: 0,
            h: [0; 3],
            pg: (p.nets.len() > 6).then(|| (p.nets[6], G2::default())),
            vref: p.num("vref", 0.8),
            ss: p.num("ss_time", 1e-3),
            ven_on: p.num("ven_on", 1.2),
            iq: p.num("iq", 0.5e-3),
            sup: G2::default(),
            bst: None,
            en_pull: G2::default(),
            en_on: false,
            t_en: 0.0,
            en_e: Edge::new(0.0, 1e-6),
            t_acc: 0.0,
            dc_load: None,
            diags: Vec::new(),
            ripple: p.num("ripple", 0.0) > 0.5,
            sync: var == "sync",
            t_per: 1.0 / p.num("fsw", 5e5),
            ron_ls: p.num("ron_ls", 0.08),
            dt: p.num("deadtime", 2e-8),
            hs: Edge::new(0.0, 5e-9),
            ls: Edge::new(0.0, 5e-9),
            t_tick: 0.0,
            t_next: 0.0,
            hs_on: false,
            tran: false,
        }))
    }
    /// Peak current command (A): the averaged model's current command kp e + C.
    fn ipk(&self, x: &[f64], t: f64) -> f64 {
        let n = &self.nets;
        let e = self.vref_at(t, false) - (x[n[3]] - x[n[2]]);
        (self.pv.kp * e + x[self.dnode]).clampf(0.0, self.pv.ilim)
    }
    fn peak_reached(&self, x: &[f64], t: f64) -> bool {
        let n = &self.nets;
        let ih = self.hs.value(t) / self.pv.ron * (x[n[0]] - x[n[1]]);
        t >= self.t_tick + 1e-7 && ih > self.ipk(x, t)
    }
    /// Clock, peak-current and max-duty transitions of the switching form.
    fn switching(&mut self, x: &[f64], t: f64) -> bool {
        let eps = 1e-15 + 1e-12 * t.abs();
        if !self.en_on {
            let ch = self.hs_on || self.ls.target > 0.5;
            self.hs_on = false;
            self.hs.go(t, 0.0);
            self.ls.go(t, 0.0);
            return ch;
        }
        let mut ch = false;
        if t >= self.t_next - eps {
            self.t_tick = self.t_next.max(t - self.t_per);
            self.t_next = self.t_tick + self.t_per;
            if self.ipk(x, t) > 1e-3 * self.pv.ilim {
                self.hs_on = true;
                self.ls.go(t, 0.0);
                self.hs.go_delayed(t, if self.sync { self.dt } else { 0.0 }, 1.0);
            }
            ch = true;
        } else if self.hs_on && (t >= self.t_tick + self.pv.dmax * self.t_per - eps || self.peak_reached(x, t)) {
            self.hs_on = false;
            self.hs.go(t, 0.0);
            if self.sync {
                self.ls.go_delayed(t, self.dt, 1.0);
            }
            ch = true;
        }
        ch
    }
    fn vref_at(&self, t: f64, _dc: bool) -> f64 {
        if !self.en_on {
            0.0
        } else if self.ss <= 0.0 {
            self.vref
        } else {
            self.vref * ((t - self.t_en) / self.ss).clamp(0.0, 1.0)
        }
    }
}

impl Device for BuckIc {
    fn setup(&mut self, s: &mut Setup) {
        self.dnode = s.internal("duty");
        let n = &self.nets;
        // SW and the integrator state are step-limited: the switch current is flat at 0 and at
        // ilim, and Newton otherwise jumps the output by kV from either clamp (board op failures)
        self.fd = FdLim::new(s, &[n[0], n[1], n[2], self.dnode, n[3]], &[(1, 2), (3, 2)], 1.0);
        self.st = s.state_charge();
        self.h = [s.entry(self.dnode, self.dnode), s.entry(self.dnode, n[3]), s.entry(self.dnode, n[2])];
        if let Some((pg, g)) = self.pg.as_mut() {
            *g = G2::new(s, *pg, n[2]);
        }
        self.sup = G2::new(s, n[0], n[2]);
        if n.len() > 5 && n[5] != n[1] {
            self.bst = Some(G2::new(s, n[5], n[1]));
        }
        self.en_pull = G2::new(s, n[4], n[0]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        if let Some(b) = &self.bst {
            b.conductance(cx, 1e-6);
        }
        self.en_pull.conductance(cx, 1e-6);
        let en = self.en_e.value(cx.t);
        let p = self.pv;
        let vr = self.vref_at(cx.t, cx.dc());
        self.dc_load = cx.dc().then_some((en, vr));
        if self.ripple && !cx.dc() {
            let (sh, sl, rl, sy) = (self.hs.value(cx.t), self.ls.value(cx.t), self.ron_ls, self.sync);
            self.fd.load(cx, |v, i| buck_sw_i(&p, rl, sy, sh, sl, v, i));
        } else {
            self.fd.load(cx, |v, i| buck_i(&p, en, vr, v, i));
        }
        // duty integrator: tau dD/dt = (vref - V(FB)) * k, plus a tiny leak (well posed when clamped)
        let k = 1.0;
        let d = cx.x[self.dnode];
        // integral corner well below the output pole of typical loads
        // (the switching form regulates the peak, not the average: a faster integral corner
        // takes out the half-ripple offset within a few switching periods)
        let tau = if self.ripple { 5e-5 } else { 5e-4 };
        cx.m[self.h[0]] += 1e-9;
        cx.m[self.h[1]] += k;
        cx.m[self.h[2]] -= k;
        cx.rhs[self.dnode] += k * vr;
        let (cq, ag0) = cx.integrate(self.st, tau * d);
        if ag0 != 0.0 {
            cx.m[self.h[0]] += ag0 * tau;
            cx.rhs[self.dnode] -= cq - ag0 * tau * d;
        }
        if !self.en_on {
            // disabled: discharge the duty state
            cx.m[self.h[0]] += 1.0;
        }
        if let Some((pg, g)) = &self.pg {
            let vfb = cx.x[self.nets[3]] - cx.x[self.nets[2]];
            let good = vfb > 0.92 * self.vref && self.en_on;
            let _ = pg;
            g.conductance(cx, if good { 1e-9 } else { 1.0 / 50.0 });
        }
        let v = self.sup.v(cx.x);
        let th = (v / 0.2).cr_tanh();
        let gq = self.iq * (1.0 - th * th) / 0.2;
        self.sup.conductance(cx, gq);
        self.sup.current(cx, self.iq * th - gq * v);
    }
    /// The operating point ends on settled currents, to 50 nA: the current command moves 2 A per volt of the feedback, so
    /// node voltages settled to 0.1 % left the supply current of an unloaded converter hundreds of microamperes off.
    fn converged(&self, x: &[f64]) -> bool {
        let p = self.pv;
        self.dc_load.map_or(true, |(en, vr)| self.fd.settled(x, 5e-8, |v, i| buck_i(&p, en, vr, v, i)))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        (a.x[self.nets[4]] - a.x[self.nets[2]] > self.ven_on) != self.en_on || self.ripple && self.hs_on && self.peak_reached(a.x, a.t)
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        self.tran = !a.dc;
        let en = a.x[self.nets[4]] - a.x[self.nets[2]] > self.ven_on;
        if self.ripple && !a.dc && en == self.en_on {
            return self.switching(a.x, a.t);
        }
        if self.ripple && a.dc {
            // the operating point is the averaged steady state; switching starts at t = 0
            self.t_next = a.t;
        }
        if en != self.en_on {
            self.en_on = en;
            // enabled at the operating point: soft start already over
            self.t_en = if a.dc { a.t - self.ss } else { a.t };
            let v = en as u8 as f64;
            if a.dc {
                self.en_e = Edge { from: v, target: v, t0: -1.0, tr: 1e-6 };
            } else {
                self.en_e.go(a.t, v);
            }
            return true;
        }
        false
    }
    fn save(&self) -> Vec<f64> {
        // a topology edit must not soft-start the converter again
        let b = |x: bool| x as u8 as f64;
        let mut v = vec![b(self.en_on), self.t_en, self.t_tick, self.t_next, b(self.hs_on), b(self.tran)];
        for e in [&self.en_e, &self.hs, &self.ls] {
            e.save_into(&mut v);
        }
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() < 15 {
            return;
        }
        (self.en_on, self.t_en, self.t_tick, self.t_next, self.hs_on, self.tran) = (s[0] != 0.0, s[1], s[2], s[3], s[4] != 0.0, s[5] != 0.0);
        self.en_e = self.en_e.restored(s, 6);
        self.hs = self.hs.restored(s, 9);
        self.ls = self.ls.restored(s, 12);
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let s = self.t_en + self.ss;
        let mut b = if self.en_on && s > t { s } else { f64::INFINITY };
        b = b.min(self.en_e.next_breakpoint(t));
        if self.ripple {
            b = b.min(self.hs.next_breakpoint(t)).min(self.ls.next_breakpoint(t));
            if self.en_on {
                for x in [self.t_next, self.t_tick + self.pv.dmax * self.t_per, self.t_tick + 1e-7] {
                    if x > t + 1e-15 {
                        b = b.min(x);
                    }
                }
            }
        }
        b
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let n = &self.nets;
        let v = [x[n[0]], x[n[1]], x[n[2]], x[self.dnode], x[n[3]]];
        let mut i = [0.0; 5];
        if self.ripple && self.tran {
            buck_sw_i(&self.pv, self.ron_ls, self.sync, self.hs.value(self.t_acc), self.ls.value(self.t_acc), &v, &mut i);
        } else {
            buck_i(&self.pv, self.en_e.value(self.t_acc), self.vref_at(self.t_acc, false), &v, &mut i);
        }
        out[0] += i[0];
        out[1] += i[1];
        out[2] += i[2];
        let iq = self.iq * (self.sup.v(x) / 0.2).cr_tanh();
        out[0] += iq;
        out[2] -= iq;
        if let Some(b) = &self.bst {
            let i = b.v(x) * 1e-6;
            out[5] += i;
            out[1] -= i;
        }
        let ie = self.en_pull.v(x) * 1e-6;
        out[4] += ie;
        out[0] -= ie;
        if let Some((_, g)) = &self.pg {
            let vfb = x[n[3]] - x[n[2]];
            let good = vfb > 0.92 * self.vref && self.en_on;
            let ip = g.v(x) * if good { 1e-9 } else { 1.0 / 50.0 };
            out[6] += ip;
            out[2] -= ip;
        }
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let n = &self.nets;
        let v = [x[n[0]], x[n[1]], x[n[2]], x[self.dnode], x[n[3]]];
        out.push(("duty", buck_core(&self.pv, 1.0, self.vref_at(self.t_acc, false), &v).1));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        let _ = &self.id;
        std::mem::take(&mut self.diags)
    }
}

// ------------------------------------------------------------------ loadsw

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LswKind {
    Plain,
    Efuse,
    Ideal,
}

#[derive(Clone, Copy, Debug)]
struct LswP {
    kind: LswKind,
    gon: f64,
    k_ilim: f64,
    ilim: f64,
}

/// Nodes: VIN, VOUT, ILIM (0 if none); s = turn-on fraction 0..1 (log ramp of g).
/// Current limit of an eFuse. R_ILIM from the pin voltage (1 V through 1 k into R: V = R / (R + 1k)), smooth:
/// lim = k_ilim / R = k_ilim (1 - V) / (1k V), with V and 1 - V kept positive.
fn lsw_limit(p: &LswP, vr: f64) -> f64 {
    p.k_ilim * smax(1.0 - vr, 0.0, 1e-4) / (1e3 * smax(vr, 1e-3, 1e-4))
}

/// Current of the pass element before any limit.
fn lsw_pass(p: &LswP, s: f64, vin: f64, vout: f64) -> f64 {
    let w0 = 1e-4;
    smax(p.gon * (s * vin - vout), 0.0, w0) - smax(0.0, 0.0, w0) + 1e-9 * (vin - vout)
}

fn lsw_i(p: &LswP, s: f64, v: &[f64], i: &mut [f64]) {
    let (vin, vout, vil) = (v[0], v[1], v[2]);
    // controlled slew: the output follows s V(IN) while turning on (linear voltage ramp),
    // then the switch is ron; no reverse current
    let mut ip = lsw_pass(p, s, vin, vout);
    match p.kind {
        LswKind::Efuse => {
            // ILIM pin held at 1 V through 1 k: its current sets the limit k_ilim / R
            let iil = (vil - 1.0) / 1e3;
            i[2] = iil;
            let lim = lsw_limit(p, vil);
            let w = 1e-3 * lim.max(1e-6);
            ip = smin(ip, lim, w);
        }
        LswKind::Ideal => {
            // conducts only forward (V(IN) > V(OUT) + 20 mV)
            let f = sigmoid((vin - vout - 0.02) / 0.005);
            ip *= f;
            i[2] = 0.0;
        }
        LswKind::Plain => {
            i[2] = 0.0;
            // a plain switch with an internal current limit (`ilim` set; an absent one is 0 = no limit)
            if p.ilim > 0.0 {
                let w = 1e-3 * p.ilim.max(1e-6);
                ip = smin(ip, p.ilim, w);
            }
        }
    }
    i[0] = ip;
    i[1] = -ip;
}

pub struct LoadSw {
    pv: LswP,
    nets: Vec<usize>,
    fd: FdLim,
    pins: [usize; 3],
    ctl: usize,
    gnd: usize,
    edge: Edge,
    von: f64,
    /// enable hysteresis (V): the switch turns on above `von` and off below `von - von_hys`; with `en_low` the input
    /// is inverted (on below `von`, off above `von + von_hys`)
    von_hys: f64,
    en_low: bool,
    /// threshold reference: false = GND (a logic enable), true = VIN (a gate input that must stand above the rail)
    von_ref: bool,
    qod: bool,
    gq: G2,
    t_acc: f64,
    on: bool,
    in_limit_since: Option<f64>,
    t_flt: f64,
    tripped: bool,
    /// drop of the pass element (s V(IN) - V(OUT)) at the last accepted point, and the turn-on fraction of the last load
    drop: f64,
    s_load: f64,
}

impl LoadSw {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("loadsw");
        if !LSW_VARIANTS.contains(&var) {
            return Err(variant_err(p, LSW_VARIANTS));
        }
        let names = pin_names("loadsw", Some(var)).unwrap();
        let kind = match var {
            "efuse" => LswKind::Efuse,
            "ideal_diode" => LswKind::Ideal,
            _ => LswKind::Plain,
        };
        let vin = idx(names, "VIN").or_else(|| idx(names, "IN")).unwrap();
        let vout = idx(names, "VOUT").or_else(|| idx(names, "OUT")).unwrap();
        let ilim = idx(names, "ILIM");
        let ctl = idx(names, "ON").or_else(|| idx(names, "EN")).or_else(|| idx(names, "CE")).unwrap();
        let gnd = idx(names, "GND").unwrap();
        Ok(Box::new(LoadSw {
            // `ilim` on a plain switch is an internal limit only when the part sets it (default 2 A stays for the
            // placed part's Quick tab; an absent key means no limit, as before)
            pv: LswP {
                kind,
                gon: 1.0 / p.num("ron", 0.03),
                k_ilim: p.num("k_ilim", 1e5),
                ilim: if p.has("ilim") { p.num("ilim", 2.0) } else { 0.0 },
            },
            nets: p.nets.clone(),
            fd: FdLim::default(),
            pins: [vin, vout, ilim.unwrap_or(usize::MAX)],
            ctl,
            gnd,
            edge: Edge::new(0.0, p.num("t_rise", 1e-3)),
            von: p.num("von", 1.0),
            von_hys: p.num("von_hys", 0.0),
            en_low: p.num("en_low", 0.0) >= 0.5,
            von_ref: p.num("von_ref", 0.0) >= 0.5,
            qod: p.num("qod", 1.0) >= 0.5 && kind != LswKind::Ideal,
            gq: G2::default(),
            t_acc: 0.0,
            on: false,
            in_limit_since: None,
            t_flt: p.num("t_flt", 1e-3),
            tripped: false,
            drop: 0.0,
            s_load: 0.0,
        }))
    }
    fn node(&self, k: usize) -> usize {
        if k == usize::MAX {
            0
        } else {
            self.nets[k]
        }
    }
    /// The enable comparator: `von` is the turn-on threshold and `von_hys` the hysteresis width (turn-off threshold
    /// `von - von_hys`); an active-low input (`en_low`) turns on below `von` and off above `von + von_hys`. With
    /// `von_ref` = 1 the threshold is measured against the input rail instead of ground: the control pin is a gate
    /// input that turns the switch on when it stands `von` above VIN (a high-side N-FET gate).
    fn on_level(&self, x: &[f64]) -> bool {
        let vref = if self.von_ref { x[self.nets[self.pins[0]]] } else { x[self.nets[self.gnd]] };
        let ve = x[self.nets[self.ctl]] - vref;
        if self.en_low {
            if self.on {
                ve < self.von + self.von_hys
            } else {
                ve < self.von
            }
        } else if self.on {
            ve > self.von - self.von_hys
        } else {
            ve > self.von
        }
    }
    /// The turn-on fraction at `t`. An eFuse ramps its output linearly over t_rise: its dV/dt pin sets a constant
    /// slew (TPS2595 class), so the inrush into C_OUT is C V(IN) / t_rise from start to end. A smoothstep peaked at
    /// 1.5 times that (report aYrpzZMKL5). The other variants keep the smoothstep edge.
    fn ramp(&self, t: f64) -> f64 {
        let e = &self.edge;
        if self.pv.kind != LswKind::Efuse || t <= e.t0 || t >= e.t0 + e.tr {
            return e.value(t);
        }
        e.from + (e.target - e.from) * (t - e.t0) / e.tr
    }
}

impl Device for LoadSw {
    fn setup(&mut self, s: &mut Setup) {
        let nodes = [self.node(self.pins[0]), self.node(self.pins[1]), self.node(self.pins[2])];
        // the fine step: the pass element turns on within 1e-4 A x ron (0.2 uV at 2 mOhm), and on the 1 uV secant Newton
        // found no operating point for a switch below about 5 mOhm
        self.fd = FdLim::new(s, &nodes, &[], 0.0).fine();
        self.gq = G2::new(s, self.nets[self.pins[1]], self.nets[self.gnd]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let s = self.ramp(cx.t);
        let p = self.pv;
        // on the ramp the output follows s V(IN) within a drop of microvolts (12 mA x 2.7 mohm). A step that moves s V(IN) by
        // more began on the flat side of the pass element, so an output without a capacitor took 2 ns steps through a
        // millisecond ramp. Begin at the drop of the last point.
        let from = (!cx.dc() && s != self.s_load && s > 0.0 && s < 1.0 && self.drop > 0.0).then(|| (1, s * cx.x[self.node(self.pins[0])] - self.drop));
        self.s_load = s;
        self.fd.load_from(cx, from, |v, i| lsw_i(&p, s, v, i));
        if self.qod {
            // quick output discharge 100 ohm while off
            self.gq.conductance(cx, (1.0 - s) / 100.0 + 1e-12);
        }
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && self.on_level(a.x) != self.on
    }
    fn save(&self) -> Vec<f64> {
        // an eFuse that tripped stays off across a topology edit
        let mut v = vec![self.on as u8 as f64, self.tripped as u8 as f64, self.in_limit_since.unwrap_or(-1.0)];
        self.edge.save_into(&mut v);
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() >= 6 {
            self.on = s[0] != 0.0;
            self.tripped = s[1] != 0.0;
            self.in_limit_since = (s[2] >= 0.0).then_some(s[2]);
            self.edge = self.edge.restored(s, 3);
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        self.drop = self.ramp(a.t) * a.x[self.node(self.pins[0])] - a.x[self.node(self.pins[1])];
        let lv = self.on_level(a.x);
        let mut ch = false;
        if lv != self.on {
            self.on = lv;
            if !lv {
                self.tripped = false;
            }
            ch = true;
        }
        // efuse thermal shutdown after t_flt in current limit
        if self.pv.kind == LswKind::Efuse && self.on && !self.tripped {
            let s = self.ramp(a.t);
            let v = [a.x[self.node(self.pins[0])], a.x[self.node(self.pins[1])], a.x[self.node(self.pins[2])]];
            // in limit: the pass element would carry more than the limit. Its current against gon * (vin - vout) counted the
            // soft knee of a light load (below about 0.5 mA) as the limit, and the eFuse tripped with almost no current.
            let limiting = 0.95 * lsw_pass(&self.pv, s, v[0], v[1]) > lsw_limit(&self.pv, v[2]) && s > 0.99;
            match (limiting, self.in_limit_since) {
                (true, None) => self.in_limit_since = Some(a.t),
                (true, Some(t0)) if a.t - t0 > self.t_flt => {
                    self.tripped = true;
                    ch = true;
                }
                (false, _) => self.in_limit_since = None,
                _ => {}
            }
        }
        let want = (self.on && !self.tripped) as u8 as f64;
        if self.edge.target != want {
            if a.dc {
                self.edge = Edge { from: want, target: want, t0: -1.0, tr: self.edge.tr };
            } else {
                // continuous from the present fraction (the linear one for an eFuse)
                let now = self.ramp(a.t);
                self.edge.go(a.t, want);
                self.edge.from = now;
            }
            ch = true;
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.edge.next_breakpoint(t)
    }
    fn max_step(&self) -> f64 {
        f64::INFINITY
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let s = self.ramp(self.t_acc);
        let v = [x[self.node(self.pins[0])], x[self.node(self.pins[1])], x[self.node(self.pins[2])]];
        let mut i = [0.0; 3];
        lsw_i(&self.pv, s, &v, &mut i);
        out[self.pins[0]] += i[0];
        out[self.pins[1]] += i[1];
        if self.pins[2] != usize::MAX {
            out[self.pins[2]] += i[2];
        }
        if self.qod {
            let iq = self.gq.v(x) * ((1.0 - s) / 100.0 + 1e-12);
            out[self.pins[1]] += iq;
            out[self.gnd] -= iq;
        }
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("on", self.edge.target));
        out.push(("fault", self.tripped as u8 as f64));
    }
}

// ------------------------------------------------------------------ ws2812

pub struct Ws2812 {
    n: [usize; 4],
    dout: Drive,
    sup: G2,
    lvl: Edge,
    nbits: u32,
    i_led: f64,
    t_th: f64,
    t_reset: f64,
    idd: f64,
    din: bool,
    t_rise: f64,
    t_fall: f64,
    shift: u64,
    count: u32,
    color: u64,
    pass: bool,
    t_acc: f64,
}

impl Ws2812 {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("ws2812b");
        if !WS_VARIANTS.contains(&var) {
            return Err(variant_err(p, WS_VARIANTS));
        }
        let n = [p.nets[0], p.nets[1], p.nets[2], p.nets[3]];
        Ok(Box::new(Ws2812 {
            n,
            dout: Drive::new(n[1], n[0], n[2]),
            sup: G2::default(),
            lvl: Edge::new(0.0, 10e-9),
            nbits: if var == "sk6812_rgbw" { 32 } else { 24 },
            i_led: p.num("i_led", 12e-3),
            t_th: p.num("t_th", 0.6e-6),
            t_reset: p.num("t_reset", 50e-6),
            idd: p.num("idd", 1e-3),
            din: false,
            t_rise: 0.0,
            t_fall: 0.0,
            shift: 0,
            count: 0,
            color: 0,
            pass: false,
            t_acc: 0.0,
        }))
    }
    fn high(&self, x: &[f64]) -> bool {
        x[self.n[3]] - x[self.n[2]] > 0.5 * (x[self.n[0]] - x[self.n[2]])
    }
    fn i_supply(&self) -> f64 {
        let mut s = 0.0;
        for k in 0..(self.nbits / 8) {
            s += ((self.color >> (8 * k)) & 0xff) as f64;
        }
        self.idd + s * self.i_led / 255.0
    }
    /// (r, g, b) 0..255 of the latched colour (GRB order on the wire).
    pub fn rgb(&self) -> (u8, u8, u8) {
        let c = self.color >> (self.nbits - 24);
        (((c >> 8) & 0xff) as u8, ((c >> 16) & 0xff) as u8, (c & 0xff) as u8)
    }
}

impl Device for Ws2812 {
    fn setup(&mut self, s: &mut Setup) {
        self.dout.setup(s);
        self.sup = G2::new(s, self.n[0], self.n[2]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.dout.load(cx, 1.0 / 50.0, self.lvl.value(cx.t), 0.0);
        let v = self.sup.v(cx.x);
        let i = self.i_supply();
        let th = (v / 0.3).cr_tanh();
        let g = i * (1.0 - th * th) / 0.3;
        self.sup.conductance(cx, g);
        self.sup.current(cx, i * th - g * v);
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && self.high(a.x) != self.din
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        self.t_acc = t;
        let h = self.high(a.x);
        let mut ch = false;
        // a long low latches the frame
        if !h && !self.din && self.count > 0 && t - self.t_fall > self.t_reset {
            self.count = 0;
            self.pass = false;
            ch = true;
        }
        if h != self.din {
            let was_pass = self.pass;
            self.din = h;
            if a.dc {
                return false;
            }
            if h {
                if t - self.t_fall > self.t_reset {
                    self.count = 0;
                    self.pass = false;
                }
                self.t_rise = t;
                if self.pass {
                    self.lvl.go(t, 1.0);
                }
            } else {
                self.t_fall = t;
                if was_pass {
                    self.lvl.go(t, 0.0);
                } else {
                    let bit = (t - self.t_rise > self.t_th) as u64;
                    self.shift = (self.shift << 1) | bit;
                    self.count += 1;
                    if self.count == self.nbits {
                        self.color = self.shift & ((1u64 << self.nbits) - 1);
                        self.pass = true;
                    }
                }
            }
            ch = true;
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let r = self.t_fall + self.t_reset;
        let b = if self.count > 0 && !self.din && r > t { r } else { f64::INFINITY };
        b.min(self.lvl.next_breakpoint(t))
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let (i, ih, il) = self.dout.currents(x, 1.0 / 50.0, self.lvl.value(self.t_acc), 0.0);
        let is = self.i_supply() * (self.sup.v(x) / 0.3).cr_tanh();
        out[1] = i;
        out[0] = ih + is;
        out[2] = il - is;
        out[3] = 0.0;
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let (r, g, b) = self.rgb();
        out.push(("r", r as f64));
        out.push(("g", g as f64));
        out.push(("b", b as f64));
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bus("color", self.nbits as u8, self.color));
    }
}
