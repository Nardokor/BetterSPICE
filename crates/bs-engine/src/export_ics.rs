//! ngspice export of the comparator, the 555 / 556 timers and the power block `reg` (devices/ics.rs).
//!
//! The comparator and the 555 are event models in the engine: a threshold crossing starts an output edge of a fixed
//! shape (C1 smoothstep over `tpd`), and the hysteresis and the latch have a memory. They go out the way the logic gates
//! do (export_logic.rs): analog differences into adc_bridge blocks, a d_dlatch with ic = 0 as the memory, a dac_bridge
//! ramp of the edge time, and a B source that maps the ramp through the engine's smoothstep, so the edge has the
//! engine's shape and not only its timing. A sentinel (a 1 pF capacitor charged to tanh of the comparison) makes
//! ngspice's step control land on the crossing, the same trick as the gates.
//!
//! The power block is a continuous model: the same expressions as `Reg::currents`, written as B sources between the
//! pins, with the lag node (`tau`) as an RC, the input low-pass of the PSRR as an RC, and the loop poles as RCs.
//! Not exported: the ripple of the switching kinds (the engine adds it only when the run's maximum step is below a tenth
//! of the switching period, so it is not a property of the circuit), the 1/f part of the noise, the `tpd_od` curve of
//! the comparator (the engine looks the delay up at the overdrive of the accepted step, which ngspice has no equivalent
//! of: the export uses no delay).

use super::{comment_text, elem, num, sp_sourced, sp_v};
use crate::circuit::Part;
use crate::math::CrMath as _;

/// One stage of digital delay (XSPICE needs a delay above zero): small next to any edge time (>= 100 ps).
const EPS: f64 = 1e-12;

/// A number inside an expression (negative ones in brackets).
fn q(x: f64) -> String {
    if x < 0.0 {
        format!("({})", num(x))
    } else {
        num(x)
    }
}

/// Engine smoothstep (num.rs) of the expression `x`.
fn ss(x: &str) -> String {
    let u = format!("min(max({x},0),1)");
    format!("({u}*{u}*(3-2*{u}))")
}

/// num.rs `smax(a, b, w)` / `smin(a, b, w)` as expressions.
fn smax(a: &str, b: &str, w: f64) -> String {
    format!("(0.5*(({a}) + ({b}) + sqrt((({a}) - ({b}))*(({a}) - ({b})) + {w}*{w})))", w = num(w))
}
fn smin(a: &str, b: &str, w: f64) -> String {
    format!("(0.5*(({a}) + ({b}) - sqrt((({a}) - ({b}))*(({a}) - ({b})) + {w}*{w})))", w = num(w))
}

/// The edge machinery shared by the comparator and the 555: `conds` are the analog comparison nodes (each reads high when
/// its node is above 0, `strict` ones when above 1e-15), `enable` and `data` the digital latch inputs built by the caller.
struct Digital<'a> {
    /// element name base ("AU1"), node prefix (lower case)
    a: &'a str,
}
impl Digital<'_> {
    fn d(&self, s: &str) -> String {
        format!("{}_{s}", self.a.to_ascii_lowercase())
    }
    fn m(&self, s: &str) -> String {
        format!("{}_{s}", self.a)
    }
}

/// The sentinel of one comparison node: a capacitor charged to tanh(x / w) by a B source.
fn sentinel(id: &str, tag: &str, node: &str, x: &str, out: &mut String) {
    let s = format!("{}_s{tag}", elem(id, 'X').to_ascii_lowercase());
    out.push_str(&format!("{} {s} 0 V = {x}\n", elem(&format!("{id}_s{tag}"), 'B')));
    out.push_str(&format!("{} {s} 0 1e-12\n", elem(&format!("{id}_s{tag}"), 'C')));
    let _ = node;
}

// ------------------------------------------------------------------------------------------------ comparator

pub(crate) fn export_comparator(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let id = &comment_text(&p.id);
    if p.nets.len() < 5 {
        out.push_str(&format!("* {id} (comparator): {} of 5 pins connected, left out\n", p.nets.len()));
        return;
    }
    let a = elem(id, 'A');
    let dg = Digital { a: &a };
    let (inp, inn, o, vp, vn) = (n(0), n(1), n(2), n(3), n(4));
    let h2 = 0.5 * p.num("hyst", 0.0);
    let vos = p.num("vos", 0.0) + if p.has("vos_tc") { p.num("vos_tc", 0.0) * 1e-6 * (p.num("temp", 25.0) - p.num("tnom", 25.0)) } else { 0.0 };
    let tpd = p.num("tpd", 1e-7).max(1e-10);
    let tpd_f = p.num("tpd_f", tpd).max(1e-10);
    let rout = p.num("rout", 10.0).max(1e-3);
    let (iq, ib) = (p.num("iq", 1e-4), p.num("ib", 0.0));
    let od = p.num("opendrain", 0.0) != 0.0;
    out.push_str(&format!(
        "* {id} (comparator): XSPICE hysteresis latch, hysteresis {} V, offset {} V, output edges over {} s (rising) and {} s (falling) behind {} ohm{}{}\n",
        num(2.0 * h2),
        num(vos),
        num(tpd),
        num(tpd_f),
        num(rout),
        if od { ", open drain" } else { "" },
        if p.has("tpd_od") { "; the delay against overdrive (tpd_od) is not exported" } else { "" }
    ));
    let (vd, set, rst, ds, dr, dd, en, qn, u) = (dg.d("vd"), dg.d("set"), dg.d("rst"), dg.d("ds"), dg.d("dr"), dg.d("dd"), dg.d("en"), dg.d("q"), dg.d("u"));
    let bx = |t: &str| elem(&format!("{id}_{t}"), 'B');
    out.push_str(&format!("{} {vd} 0 V = {} - {} + {}\n", bx("vd"), sp_v(&inp), sp_v(&inn), q(vos)));
    out.push_str(&format!("{} {set} 0 V = V({vd}) - {}\n", bx("set"), q(h2)));
    out.push_str(&format!("{} {rst} 0 V = {} - V({vd})\n", bx("rst"), q(-h2)));
    // set: the difference above +h/2 (strictly), reset: at or below -h/2; in between the latch keeps its state
    out.push_str(&format!("{a}_ADS [{set}] [{ds}] {}\n", dg.m("ads")));
    models.push_str(&format!(".model {} adc_bridge(in_low=0 in_high=1e-15 rise_delay={e} fall_delay={e})\n", dg.m("ads"), e = num(EPS)));
    out.push_str(&format!("{a}_ADR [{rst}] [{dr}] {}\n", dg.m("adr")));
    models.push_str(&format!(".model {} adc_bridge(in_low=0 in_high=0 rise_delay={e} fall_delay={e})\n", dg.m("adr"), e = num(EPS)));
    out.push_str(&format!("{a}_OR [{ds} {dr}] {en} {}\n", dg.m("or")));
    models.push_str(&format!(".model {} d_or(rise_delay={e} fall_delay={e})\n", dg.m("or"), e = num(EPS)));
    // the data follows the set condition, a little later than the enable closes: a falling set condition keeps the 1
    out.push_str(&format!("{a}_BD {ds} {dd} {}\n", dg.m("buf")));
    models.push_str(&format!(".model {} d_buffer(rise_delay={e} fall_delay={e})\n", dg.m("buf"), e = num(2.0 * EPS)));
    let lo = dg.d("lo");
    out.push_str(&format!("{a}_LO {lo} {}\n", dg.m("lo")));
    models.push_str(&format!(".model {} d_pulldown\n", dg.m("lo")));
    out.push_str(&format!("{a}_FF {dd} {en} {lo} {lo} {qn} {} {}\n", dg.d("qb"), dg.m("ff")));
    models.push_str(&format!(
        ".model {} d_dlatch(data_delay={e} enable_delay={e} set_delay={e} reset_delay={e} ic=0 rise_delay={e} fall_delay={e})\n",
        dg.m("ff"),
        e = num(EPS)
    ));
    out.push_str(&format!("{a}_DAC [{qn}] [{u}] {}\n", dg.m("dac")));
    models.push_str(&format!(".model {} dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise={} t_fall={})\n", dg.m("dac"), num(tpd), num(tpd_f)));
    // the sentinels: ngspice finds the crossings of both thresholds
    let w = 1e-3;
    let tn = |x: &str| format!("tanh(({x})/{})", num(w));
    let sx = if h2 != 0.0 { format!("{} + {}", tn(&format!("V({vd}) - {}", q(h2))), tn(&format!("V({vd}) + {}", q(h2)))) } else { tn(&format!("V({vd})")) };
    sentinel(id, "c", &vd, &sx, out);
    // output stage
    let uu = format!("min(max(V({u}),0),1)");
    let s = format!("({uu}*{uu}*(3-2*{uu}))");
    let vpn = format!("({} - {})", sp_v(&vp), sp_v(&vn));
    let isrc;
    if od {
        // ics.rs od_sink: down to a target that falls with the edge, never up, plus 1 nS
        let x = format!("({} - ({} + {vpn}*{s}/(2*(1-{s})+1e-9)))", sp_v(&o), sp_v(&vn));
        let y = format!("({} - {})", sp_v(&vn), sp_v(&o));
        let i = format!("((0.5*({x}+sqrt({x}*{x}+1e-12))-(1-{s})*0.5*({y}+sqrt({y}*{y}+1e-12)))/{}+1e-9*({} - {}))", num(rout), sp_v(&o), sp_v(&vn));
        out.push_str(&format!("{} {o} {vn} I = {i}\n", bx("o")));
        isrc = format!("(-{i})");
    } else {
        let oi = dg.d("oi");
        let (drop, vol) = (p.num("voh_drop", 0.0), p.num("vol", 0.0));
        let vt = if drop != 0.0 || vol != 0.0 {
            let lo = format!("{}*{}", q(vol), ss(&format!("({vpn} - 0.5)/1")));
            format!("{lo} + {}*{s}", smax(&format!("{vpn} - {} - {lo}", q(drop)), "0", 0.05))
        } else {
            format!("{vpn}*{s}")
        };
        out.push_str(&format!("{} {oi} {vn} V = {vt}\n", bx("o")));
        out.push_str(&format!("{} {oi} {o} {}\n", elem(&format!("{id}_o"), 'R'), num(rout)));
        isrc = format!("((V({oi}) - {})/{})", sp_v(&o), num(rout));
    }
    let pw = ss(&format!("({vpn} - 0.5)/1"));
    out.push_str(&format!("{} {vp} {vn} I = {}*{pw} + {}\n", bx("q"), num(iq), sp_sourced(&isrc, 1e-6)));
    if ib != 0.0 {
        out.push_str(&format!("{} {inp} {vn} I = {}\n", bx("ibp"), num(ib)));
        out.push_str(&format!("{} {inn} {vn} I = {}\n", bx("ibn"), num(ib)));
    }
}

// ------------------------------------------------------------------------------------------------ 555 / 556

/// One 555 (devices/ics.rs `Timer555`): `idp` names it, `pins` are the SPICE nodes gnd, trig, out, reset, ctrl, thr, dis, vcc.
fn export_555(p: &Part, idp: &str, pins: [String; 8], out: &mut String, models: &mut String) {
    let id = idp;
    let a = elem(id, 'A');
    let dg = Digital { a: &a };
    let [g, trig, o, rst, ctrl, thr, dis, vcc] = pins;
    let (vg, vc) = (sp_v(&g), sp_v(&vcc));
    let rdiv = p.num("rdiv", 5000.0).max(1.0);
    let voh_drop = p.num("voh_drop", 1.7);
    let vol = p.num("vol", 0.1);
    let rout = p.num("rout", 10.0).max(1e-3);
    let rdis = p.num("rdis", 10.0).max(1e-3);
    let iq = p.num("iq", 3e-3);
    let tr = p.num("tpd", 1e-7).max(1e-12);
    let vreset = p.num("vreset", 0.7);
    let (kthr, ktrig) = (p.num("kthr", 1.0), p.num("ktrig", 0.5));
    let (ithr, itrig) = (p.num("ithr", 0.0), p.num("itrig", 0.0));
    out.push_str(&format!(
        "* {id} (555): divider 3 x {} ohm, XSPICE set / reset latch (reset below {} V, trigger below {} x control, threshold above {} x control), output edge over {} s\n",
        num(rdiv),
        num(vreset),
        num(ktrig),
        num(kthr),
        num(tr)
    ));
    out.push_str(&format!("{} {vcc} {ctrl} {}\n", elem(&format!("{id}_r1"), 'R'), num(rdiv)));
    out.push_str(&format!("{} {ctrl} {} {}\n", elem(&format!("{id}_r2"), 'R'), dg.d("mid"), num(rdiv)));
    out.push_str(&format!("{} {} {g} {}\n", elem(&format!("{id}_r3"), 'R'), dg.d("mid"), num(rdiv)));
    if ithr != 0.0 || itrig != 0.0 {
        // the bias currents go in at the pins and out at gnd (devices/ics.rs `Timer555::load`)
        if ithr != 0.0 {
            out.push_str(&format!("{} {thr} {g} DC {}\n", elem(&format!("{id}_ith"), 'I'), num(ithr)));
        }
        if itrig != 0.0 {
            out.push_str(&format!("{} {trig} {g} DC {}\n", elem(&format!("{id}_itr"), 'I'), num(itrig)));
        }
    }
    let bx = |t: &str| elem(&format!("{id}_{t}"), 'B');
    let (cr, ct, ch) = (dg.d("cr"), dg.d("ct"), dg.d("ch"));
    let vctl = format!("({} - {vg})", sp_v(&ctrl));
    out.push_str(&format!("{} {cr} 0 V = {} - ({} - {vg})\n", bx("cr"), q(vreset), sp_v(&rst)));
    out.push_str(&format!("{} {ct} 0 V = {}*{vctl} - ({} - {vg})\n", bx("ct"), q(ktrig), sp_v(&trig)));
    out.push_str(&format!("{} {ch} 0 V = ({} - {vg}) - {}*{vctl}\n", bx("ch"), sp_v(&thr), q(kthr)));
    let (dr, dt, dh, en, dd, qn) = (dg.d("dr"), dg.d("dt"), dg.d("dh"), dg.d("en"), dg.d("dd"), dg.d("q"));
    for (tag, node, d) in [("adr", &cr, &dr), ("adt", &ct, &dt), ("adh", &ch, &dh)] {
        out.push_str(&format!("{a}_{} [{node}] [{d}] {}\n", tag.to_ascii_uppercase(), dg.m(tag)));
        models.push_str(&format!(".model {} adc_bridge(in_low=0 in_high=1e-15 rise_delay={e} fall_delay={e})\n", dg.m(tag), e = num(EPS)));
    }
    // q = reset ? 0 : trigger ? 1 : threshold ? 0 : hold: transparent while any of the three is active, data = trigger & !reset
    out.push_str(&format!("{a}_OR [{dr} {dt} {dh}] {en} {}\n", dg.m("or")));
    models.push_str(&format!(".model {} d_or(rise_delay={e} fall_delay={e})\n", dg.m("or"), e = num(EPS)));
    out.push_str(&format!("{a}_AN [~{dr} {dt}] {} {}\n", dg.d("da"), dg.m("and")));
    models.push_str(&format!(".model {} d_and(rise_delay={e} fall_delay={e})\n", dg.m("and"), e = num(EPS)));
    out.push_str(&format!("{a}_BD {} {dd} {}\n", dg.d("da"), dg.m("buf")));
    models.push_str(&format!(".model {} d_buffer(rise_delay={e} fall_delay={e})\n", dg.m("buf"), e = num(2.0 * EPS)));
    let lo = dg.d("lo");
    out.push_str(&format!("{a}_LO {lo} {}\n", dg.m("lo")));
    models.push_str(&format!(".model {} d_pulldown\n", dg.m("lo")));
    out.push_str(&format!("{a}_FF {dd} {en} {lo} {lo} {qn} {} {}\n", dg.d("qb"), dg.m("ff")));
    models.push_str(&format!(
        ".model {} d_dlatch(data_delay={e} enable_delay={e} set_delay={e} reset_delay={e} ic=0 rise_delay={e} fall_delay={e})\n",
        dg.m("ff"),
        e = num(EPS)
    ));
    let u = dg.d("u");
    out.push_str(&format!("{a}_DAC [{qn}] [{u}] {}\n", dg.m("dac")));
    models.push_str(&format!(".model {} dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise={t} t_fall={t})\n", dg.m("dac"), t = num(tr)));
    // sentinels for the three comparisons
    let tn = |x: &str| format!("tanh(({x})/1e-3)");
    for (tag, node) in [("r", &cr), ("t", &ct), ("h", &ch)] {
        sentinel(id, tag, node, &tn(&format!("V({node})")), out);
    }
    // output stage: vt = gnd + vol + (smax(vcc - gnd - voh_drop, 0, 0.05) - vol) s behind rout; discharge conductance; supply current
    let uu = format!("min(max(V({u}),0),1)");
    let s = format!("({uu}*{uu}*(3-2*{uu}))");
    let oi = dg.d("oi");
    let hi = smax(&format!("{vc} - {vg} - {}", q(voh_drop)), "0", 0.05);
    out.push_str(&format!("{} {oi} {g} V = {} + ({hi} - {})*{s}\n", bx("o"), q(vol), q(vol)));
    out.push_str(&format!("{} {oi} {o} {}\n", elem(&format!("{id}_o"), 'R'), num(rout)));
    out.push_str(&format!("{} {dis} {g} I = ((1-{s})/{} + 1e-9)*({} - {vg})\n", bx("d"), num(rdis), sp_v(&dis)));
    let isrc = format!("((V({oi}) - {})/{})", sp_v(&o), num(rout));
    let pw = ss(&format!("({vc} - {vg} - 1.2)/1"));
    out.push_str(&format!("{} {vcc} {g} I = {}*{pw} + {}\n", bx("q"), num(iq), sp_sourced(&isrc, 1e-6)));
}

pub(crate) fn export_timer555(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let id = comment_text(&p.id);
    if p.nets.len() < 8 {
        out.push_str(&format!("* {id} (timer555): {} of 8 pins connected, left out\n", p.nets.len()));
        return;
    }
    // pin order: gnd, trig, out, reset, ctrl, thr, dis, vcc
    let pins: [String; 8] = std::array::from_fn(n);
    export_555(p, &id, pins, out, models);
}

pub(crate) fn export_timer556(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let id = comment_text(&p.id);
    if p.nets.len() < 14 {
        out.push_str(&format!("* {id} (timer556): {} of 14 pins connected, left out\n", p.nets.len()));
        return;
    }
    // DIS1 THR1 CTRL1 RST1 OUT1 TRIG1 GND TRIG2 OUT2 RST2 CTRL2 THR2 DIS2 VCC (tables.rs)
    let half = |dis: usize, thr: usize, ctrl: usize, rst: usize, o: usize, trig: usize| [n(6), n(trig), n(o), n(rst), n(ctrl), n(thr), n(dis), n(13)];
    export_555(p, &format!("{id}_1"), half(0, 1, 2, 3, 4, 5), out, models);
    export_555(p, &format!("{id}_2"), half(12, 11, 10, 9, 8, 7), out, models);
}

// ------------------------------------------------------------------------------------------------ reg

/// The power block `reg` (devices/ics.rs `Reg`): pins in, out, gnd, and on the isolated form gnd2 (the output return,
/// tied to gnd only by the barrier r_iso in parallel with c_iso).
pub(crate) fn export_reg(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String) {
    let id = comment_text(&p.id);
    if p.nets.len() < 3 {
        out.push_str(&format!("* {id} (reg): {} of 3 pins connected, left out\n", p.nets.len()));
        return;
    }
    let (pin, pout, pg) = (n(0), n(1), n(2));
    // the output side's return: gnd2 on the four-pin isolated form, else gnd
    let po = if p.nets.len() > 3 { n(3) } else { pg.clone() };
    let pre = elem(&id, 'X').to_ascii_lowercase();
    let nd = |s: &str| format!("{pre}_{s}");
    let bx = |t: &str| elem(&format!("{id}_{t}"), 'B');
    let tp = 2.0 * std::f64::consts::PI;
    let kind = match crate::devices::ics::reg_kind(p) {
        "buck" => "buck",
        "boost" => "boost",
        "buckboost" => "buckboost",
        "chargepump" | "inverter" | "doubler" => "chargepump",
        "iso" => "iso",
        "ref" => "ref",
        _ => "ldo",
    };
    let mult_default = if crate::devices::ics::reg_kind(p) == "doubler" { 2.0 } else { -1.0 };
    let (tc, tc2) = (p.num("tc", 0.0), p.num("tc2", 0.0));
    let dt = p.num("temp", 25.0) - p.num("tnom", 25.0);
    let vset0 = p.num("vset", 5.0);
    let vset = if tc == 0.0 && tc2 == 0.0 { vset0 } else { vset0 * (1.0 + 1e-6 * (tc * dt + tc2 * dt * dt)) };
    let vdo = p.num("vdo", 0.3);
    let rout = p.num("rout", 0.05).max(1e-6);
    let iq = p.num("iq", 1e-3);
    let ilim = p.num("ilim", 1.0).max(1e-9);
    // PSRR: on kind ldo always (default 60 dB), on kind ref only when the part sets psrr_db (as Reg::new)
    let psrr_on = kind == "ldo" || p.has("psrr_db");
    let psrr = 10f64.cr_powf(-p.num("psrr_db", 60.0) / 20.0);
    let eff = p.num("eff", 0.9).clamp(0.01, 1.0);
    let tau = p.num("tau", 2e-5).max(1e-12);
    let mult = p.num("mult", mult_default);
    let lnr = p.num("lnr", 0.0) * 1e-3;
    let vin_nom = p.num("vin_nom", vset + vdo + 1.0);
    let ref_vdo = if kind == "ref" && p.has("vdo") { Some(vdo) } else { None };
    let uvlo = p.num("uvlo", 1.0).max(0.5);
    let tss = if p.has("tss") { p.num("tss", 0.0).max(0.0) } else { 0.0 };
    let ifold = if p.has("ifold") { Some(p.num("ifold", 0.0).max(0.0)) } else { None };
    let en = p.num("en", 0.0).abs() * 1e-9;
    let looped = p.has("fu") && matches!(kind, "ldo" | "ref");
    let switcher = matches!(kind, "buck" | "boost" | "buckboost" | "iso");
    out.push_str(&format!(
        "* {id} (reg, {kind}): behavioural power block, set {} V, dropout {} V, output resistance {} ohm, limit {} A, lag {} s{}\n",
        num(vset),
        num(vdo),
        num(rout),
        num(ilim),
        num(tau),
        if switcher && p.num("ripple", 0.02) > 0.0 { "; the switching ripple is not exported" } else { "" }
    ));
    let vg = sp_v(&pg);
    let vr = sp_v(&po);
    if p.nets.len() > 3 {
        // the isolation barrier between the two grounds
        out.push_str(&format!("{} {pg} {po} {}\n", elem(&format!("{id}_ISO"), 'R'), num(p.num("r_iso", crate::circuit::ISO_R_DEFAULT).max(1e-3))));
        let c = p.num("c_iso", crate::circuit::ISO_C_DEFAULT);
        if c > 0.0 {
            out.push_str(&format!("{} {pg} {po} {}\n", elem(&format!("{id}_ISO"), 'C'), num(c)));
        }
    }
    let (vi, vo, on, tg, nt, tgt, x0, xs, iin) = (nd("vi"), nd("vo"), nd("on"), nd("tg"), nd("nt"), nd("tgt"), nd("x0"), nd("xs"), nd("iin"));
    out.push_str(&format!("{} {vi} 0 V = {} - {vg}\n", bx("vi"), sp_v(&pin)));
    out.push_str(&format!("{} {vo} 0 V = {} - {vr}\n", bx("vo"), sp_v(&pout)));
    out.push_str(&format!("{} {on} 0 V = {}\n", bx("on"), ss(&format!("(V({vi}) - {})/0.5", q(uvlo - 0.5)))));
    // regulation target
    let w = 0.02;
    let vs = if lnr != 0.0 { format!("({} + {}*(V({vi}) - {}))", q(vset), q(lnr), q(vin_nom)) } else { q(vset) };
    let onv = format!("V({on})");
    let vin = format!("V({vi})");
    let ldo = |d: f64| smax(&smin(&vs, &format!("{vin} - {}", q(d)), w), "0", w);
    let target = match kind {
        "ldo" => format!("{}*{onv}", ldo(vdo)),
        "buck" => format!("{}*{onv}", smax(&smin(&vs, &format!("0.95*{vin}"), w), "0", w)),
        "boost" => format!("{}*{onv} + max({vin} - 0.4, 0)*(1 - {onv})", smax(&vs, &format!("{vin} - 0.4"), w)),
        "buckboost" | "iso" => format!("{vs}*{onv}"),
        "chargepump" => format!("{}*{vin}*{onv}", q(mult)),
        _ => match ref_vdo {
            Some(d) => format!("{}*{onv}", ldo(d)),
            None => format!("{vs}*{onv}"),
        },
    };
    // soft start: a timer node that ramps from 0 while the input is up (it restarts at every power-up)
    let sf = if tss > 0.0 {
        let ts = nd("ts");
        let up = ss(&format!("({onv} - 0.45)/0.1"));
        out.push_str(&format!("{} {ts} 0 1e12\n", elem(&format!("{id}_ts"), 'R')));
        out.push_str(&format!("{} {ts} 0 1\n", elem(&format!("{id}_ts"), 'C')));
        let near = ss(&format!("(V({ts}) - 0.999)/0.001"));
        out.push_str(&format!("{} 0 {ts} I = {up}*(1/{})*(1 - {near}) - (1 - {up})*V({ts})*1e6 + {up}*(time < 1e-30 ? (1 - V({ts}))*1e3 : 0)\n", bx("ts"), num(tss)));
        format!("*min(max(V({ts}),0),1)")
    } else {
        String::new()
    };
    out.push_str(&format!("{} {tg} 0 V = {target}{sf}\n", bx("tg")));
    // lag node
    out.push_str(&format!("{} {nt} {po} 1\n", elem(&format!("{id}_nt"), 'R')));
    out.push_str(&format!("{} {nt} {po} {}\n", elem(&format!("{id}_nt"), 'C'), num(tau)));
    out.push_str(&format!("{} {po} {nt} I = V({tg})\n", bx("nt")));
    // the input low-pass of the PSRR (a 1 ms RC)
    let mut tg_e = format!("V({nt}) - {vr}");
    if psrr_on {
        let lp = nd("lp");
        let tau_psrr = 1.0 / (2.0 * std::f64::consts::PI * p.num("psrr_fc", crate::devices::ext::common::PSRR_FC).max(1e-9));
        out.push_str(&format!("{} {lp} 0 1\n", elem(&format!("{id}_lp"), 'R')));
        out.push_str(&format!("{} {lp} 0 {}\n", elem(&format!("{id}_lp"), 'C'), num(tau_psrr)));
        out.push_str(&format!("{} 0 {lp} I = V({vi})\n", bx("lp")));
        tg_e.push_str(&format!(" + {}*(V({vi}) - V({lp}))*{onv}", num(psrr)));
    }
    out.push_str(&format!("{} {tgt} 0 V = {tg_e}\n", bx("tgt")));
    // the requested current: through the output resistance, or from the loop's second pole
    let x = if looped {
        let rol = p.num("rol", 100.0).max(rout * 1.0001);
        let a0 = (rol / rout - 1.0).max(1e-3);
        let fu = p.num("fu", 1e6).max(1.0);
        let (fp1, fp2) = (fu / a0, p.num("fp2", 10.0 * fu).max(1.0));
        let (p1, p2) = (nd("p1"), nd("p2"));
        out.push_str(&format!("{} {p1} {po} 1\n", elem(&format!("{id}_p1"), 'R')));
        out.push_str(&format!("{} {p1} {po} {}\n", elem(&format!("{id}_p1"), 'C'), num(1.0 / (tp * fp1))));
        out.push_str(&format!("{} {po} {p1} I = {a0}*(V({tgt})*(1 + 1/{a0}) - V({vo}))\n", bx("w1"), a0 = num(a0)));
        if en > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            let (nz, k) = super::sp_noise_gen(&id, "e", en * a0, out);
            out.push_str(&format!("{} {po} {p1} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), num(k)));
        }
        out.push_str(&format!("{} {p2} {po} 1\n", elem(&format!("{id}_p2"), 'R')));
        out.push_str(&format!("{} {p2} {po} {}\n", elem(&format!("{id}_p2"), 'C'), num(1.0 / (tp * fp2))));
        out.push_str(&format!("{} {po} {p2} I = V({p1}) - {vr}\n", bx("w2")));
        format!("(V({p2}) - {vr} - V({vo}))/{}", num(rol))
    } else {
        if en > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            let (nz, k) = super::sp_noise_gen(&id, "e", en / rout, out);
            out.push_str(&format!("{} {po} {} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), pout, num(k)));
        }
        format!("(V({tgt}) - V({vo}))/{}", num(rout))
    };
    let il = match ifold {
        Some(f) => format!("({} + ({} - {})*min(max(V({vo})/{},0),1))", q(f), q(ilim), q(f), q(vset)),
        None => q(ilim),
    };
    out.push_str(&format!("{} {x0} 0 V = {x}\n", bx("x0")));
    let r = format!("(V({x0})/{il})");
    let xl = format!("V({x0})/sqrt(sqrt(1 + {r}*{r}*{r}*{r}))");
    let src = sp_sourced(&xl, 1e-6);
    out.push_str(&format!("{} {xs} 0 V = {src} + (({xl}) - {src})*{onv} + 1e-9*(V({tgt}) - V({vo}))\n", bx("xs")));
    let iinx = if matches!(kind, "ldo" | "ref") {
        format!("{} + {}*{onv}", sp_sourced(&format!("V({xs})"), 1e-6), num(iq))
    } else {
        format!("{}/({}*{})*{onv} + {}*{onv}", sp_sourced(&format!("V({vo})*V({xs})"), 1e-6), num(eff), smax(&format!("abs(V({vi}))"), "0.5", 0.05), num(iq))
    };
    out.push_str(&format!("{} {iin} 0 V = {iinx}\n", bx("iin")));
    out.push_str(&format!("{} {pin} {pg} I = V({iin})\n", bx("in")));
    out.push_str(&format!("{} {po} {pout} I = V({xs})\n", bx("out")));
}

// ------------------------------------------------------------------------------------------------ ldo (ext)

/// smin / smax with a corner width that is itself an expression.
fn smin_w(a: &str, b: &str, w: &str) -> String {
    format!("(0.5*(({a}) + ({b}) - sqrt((({a}) - ({b}))*(({a}) - ({b})) + ({w})*({w}))))")
}
fn smax_w(a: &str, b: &str, w: &str) -> String {
    format!("(0.5*(({a}) + ({b}) + sqrt((({a}) - ({b}))*(({a}) - ({b})) + ({w})*({w}))))")
}
/// ext/common.rs `ramp2(x, w).0`
fn ramp2(x: &str, w: f64) -> String {
    format!("(({x}) > 0 ? (({x}) < {w} ? ({x})*({x})/(2*{w}) : ({x}) - 0.5*{w}) : 0)", w = num(w))
}
/// num.rs sigmoid (as a tanh: ngspice limits exp() to arguments below 16, so 1 / (1 + exp(-x)) is wrong beyond +-16)
fn sigmoid(x: &str) -> String {
    format!("(0.5*(1 + tanh(0.5*({x}))))")
}

/// The extension type `ldo` (devices/ext/power.rs `Ldo`), the fixed-output variants (fixed3, en5, en_pg, neg3, ams1117). The
/// adjustable variants adj3 and adj5 are not exported.
pub(crate) fn export_ldo(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String) {
    use crate::devices::ext::power::pin_names;
    let id = comment_text(&p.id);
    let var = p.variant.as_deref().unwrap_or("fixed3");
    if matches!(var, "adj3" | "adj5") {
        out.push_str(&format!("* {id} (ldo, {var}): the adjustable variants are not exported\n"));
        return;
    }
    let Some(names) = pin_names("ldo", Some(var)) else { return };
    if p.nets.len() < names.len() {
        out.push_str(&format!("* {id} (ldo): {} of {} pins connected, left out\n", p.nets.len(), names.len()));
        return;
    }
    let find = |s: &str| names.iter().position(|x| *x == s);
    let node = |s: &str| find(s).map(|k| n(k));
    let (pin, pout, pref) = (node("IN").unwrap(), node("OUT").unwrap(), node("GND").unwrap());
    let (pen, ppg, pnc) = (node("EN"), node("PG"), node("NC"));
    let neg = var == "neg3" || p.num("neg", 0.0) > 0.5;
    let s = if neg { -1.0 } else { 1.0 };
    let pre = elem(&id, 'X').to_ascii_lowercase();
    let nd = |t: &str| format!("{pre}_{t}");
    let bx = |t: &str| elem(&format!("{id}_{t}"), 'B');
    let tp = 2.0 * std::f64::consts::PI;
    let ilim = p.num("ilim", if var == "ams1117" { 1.0 } else { 0.6 });
    let vdo = p.num("vdo", if var == "ams1117" { 1.2 } else { 0.3 });
    let vset = p.num("vset", if neg { 5.0 } else { 3.3 }).abs();
    let rout = p.num("rout", 0.02);
    let vdo0 = p.num("vdo0", 0.0).max(0.0);
    let rdo = ((vdo - vdo0) / ilim).max(1e-3);
    let iq = p.num("iq", 50e-6);
    let lnr = p.num("lnr", 0.0) * 1e-3;
    let vin_nom = p.num("vin_nom", vset + vdo + 1.0);
    let (tc, tc2) = (p.num("tc", 0.0), p.num("tc2", 0.0));
    let dt = p.num("temp", 25.0) - p.num("tnom", 25.0);
    let tf = if tc == 0.0 && tc2 == 0.0 { 1.0 } else { 1.0 + 1e-6 * (tc * dt + tc2 * dt * dt) };
    let psrr = p.has("psrr_db").then(|| 10f64.cr_powf(-p.num("psrr_db", 60.0) / 20.0));
    let ifold = p.has("ifold").then(|| p.num("ifold", 0.0).max(0.0));
    let ven_on = p.num("ven_on", 1.0);
    let tss = p.num("tss", 0.0).max(0.0);
    let en_d = p.num("en", 0.0).abs() * 1e-9;
    let looped = p.has("fu");
    out.push_str(&format!("* {id} (ldo, {var}): behavioural LDO, set {} V, dropout {} V, limit {} A, output resistance {} ohm\n", num(vset), num(vdo), num(ilim), num(rout)));
    let vr = sp_v(&pref);
    // positive-coordinate input and output voltages
    let (vi, vo) = (nd("vi"), nd("vo"));
    out.push_str(&format!("{} {vi} 0 V = {}*({} - {vr})\n", bx("vi"), q(s), sp_v(&pin)));
    out.push_str(&format!("{} {vo} 0 V = {}*({} - {vr})\n", bx("vo"), q(s), sp_v(&pout)));
    // soft start timer (the input counts as up from 1 V)
    let sf = if tss > 0.0 {
        let ts = nd("ts");
        let up = ss(&format!("(V({vi}) - 0.95)/0.1"));
        out.push_str(&format!("{} {ts} 0 1e12\n", elem(&format!("{id}_ts"), 'R')));
        out.push_str(&format!("{} {ts} 0 1\n", elem(&format!("{id}_ts"), 'C')));
        let near = ss(&format!("(V({ts}) - 0.999)/0.001"));
        out.push_str(&format!("{} 0 {ts} I = {up}*(1/{})*(1 - {near}) - (1 - {up})*V({ts})*1e6 + {up}*(time < 1e-30 ? (1 - V({ts}))*1e3 : 0)\n", bx("ts"), num(tss)));
        Some(format!("min(max(V({ts}),0),1)"))
    } else {
        None
    };
    // target
    let mut tg = if tf != 1.0 { format!("{}*{}", q(vset), num(tf)) } else { q(vset) };
    if lnr != 0.0 {
        // lnr_dc: the line regulation acts on the averaged input, as the engine
        let vl = if psrr.is_some() && p.num("lnr_dc", 0.0) > 0.5 { nd("lp") } else { vi.clone() };
        tg.push_str(&format!(" + {}*(V({vl}) - {})", q(lnr), q(vin_nom)));
    }
    if let Some(ps) = psrr {
        let lp = nd("lp");
        let tau_psrr = 1.0 / (2.0 * std::f64::consts::PI * p.num("psrr_fc", crate::devices::ext::common::PSRR_FC).max(1e-9));
        out.push_str(&format!("{} {lp} 0 1\n", elem(&format!("{id}_lp"), 'R')));
        out.push_str(&format!("{} {lp} 0 {}\n", elem(&format!("{id}_lp"), 'C'), num(tau_psrr)));
        out.push_str(&format!("{} 0 {lp} I = V({vi})\n", bx("lp")));
        tg.push_str(&format!(" + {}*(V({vi}) - V({lp}))", num(ps)));
    }
    let tgn = nd("tg");
    match &sf {
        Some(f) => out.push_str(&format!("{} {tgn} 0 V = ({tg})*{f}\n", bx("tg"))),
        None => out.push_str(&format!("{} {tgn} 0 V = {tg}\n", bx("tg"))),
    }
    let target = format!("V({tgn})");
    let il = match ifold {
        Some(f) => format!("(({target}) > 0 ? ({} + ({} - {})*min(max(V({vo})/({target}),0),1)) : {})", q(f), q(ilim), q(f), q(ilim)),
        None => q(ilim),
    };
    let iln = nd("il");
    out.push_str(&format!("{} {iln} 0 V = {il}\n", bx("il")));
    // requested current
    let x = if looped {
        let rol = p.num("rol", 100.0).max(rout * 1.0001);
        let a0 = (rol / rout - 1.0).max(1e-3);
        let fu = p.num("fu", 1e6).max(1.0);
        let (fp1, fp2) = (fu / a0, p.num("fp2", 10.0 * fu).max(1.0));
        let (p1, p2) = (nd("p1"), nd("p2"));
        out.push_str(&format!("{} {p1} {vr} 1\n", elem(&format!("{id}_p1"), 'R')));
        out.push_str(&format!("{} {p1} {vr} {}\n", elem(&format!("{id}_p1"), 'C'), num(1.0 / (tp * fp1))));
        out.push_str(&format!("{} {vr} {p1} I = {}*{a0}*({target}*(1 + 1/{a0}) - V({vo}))\n", bx("w1"), q(s), a0 = num(a0)));
        if en_d > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            let (nz, k) = super::sp_noise_gen(&id, "e", en_d * a0, out);
            out.push_str(&format!("{} {vr} {p1} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), num(k * s)));
        }
        out.push_str(&format!("{} {p2} {vr} 1\n", elem(&format!("{id}_p2"), 'R')));
        out.push_str(&format!("{} {p2} {vr} {}\n", elem(&format!("{id}_p2"), 'C'), num(1.0 / (tp * fp2))));
        out.push_str(&format!("{} {vr} {p2} I = {}*(V({p1}) - {vr})\n", bx("w2"), q(s)));
        // the second pole node is a voltage: u2 = s (V(p2) - ref)
        format!("({}*(V({p2}) - {vr}) - V({vo}))/{}", q(s), num(rol))
    } else {
        if en_d > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            let (nz, k) = super::sp_noise_gen(&id, "e", en_d / rout, out);
            out.push_str(&format!("{} {vr} {} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), pout, num(k)));
        }
        format!("({target} - V({vo}))/{}", num(rout))
    };
    let ireg = nd("ireg");
    out.push_str(&format!("{} {ireg} 0 V = {x}\n", bx("ireg")));
    let w = format!("1e-4*V({iln})");
    let ido = if vdo0 > 0.0 { format!("((V({vi}) - V({vo}) - {})/{})", num(vdo0), num(rdo)) } else { format!("((V({vi}) - V({vo}))/{})", num(rdo)) };
    let ip = smin_w(&smin_w(&format!("V({ireg})"), &ido, &w), &format!("V({iln})"), &w);
    let isink = (1e-3f64).min(0.05 * ilim);
    let ovp = format!("1e-2*{}", ramp2(&format!("V({vo}) - {target} - 0.05"), 0.01));
    let enf = match &pen {
        Some(e) => sigmoid(&format!("({} - {vr} - {})/{}", sp_v(e), q(ven_on), num(crate::devices::ext::power::LDO_EN_W))),
        None => "1".to_string(),
    };
    let ip2 = nd("ip");
    out.push_str(&format!("{} {ip2} 0 V = {enf}*({} - {ovp})\n", bx("ip"), smax_w(&ip, &q(-isink), &num(0.1 * isink))));
    let iqe = format!("{}*({} - {})", num(iq), ramp2(&format!("V({vi})"), 0.2), ramp2(&format!("V({vi}) - 1"), 0.2));
    let ipd = format!("{}*V({vo})", num(1.0 / p.num("rdis", 1e6).max(1.0)));
    // power.rs ldo_i: with `rdis` set all of a sourced current comes from IN
    let isrc = if p.has("rdis") {
        let u = format!("min(max(1 + V({ip2})/{}, 0), 1)", num(0.01 * isink));
        format!("(V({ip2})*{u}*{u}*(3 - 2*{u}))")
    } else {
        format!("(V({ip2})*{})", sigmoid(&format!("V({ip2})/{}", num(0.01 * isink))))
    };
    // currents into IN, OUT and the reference (which returns whatever the two others take)
    out.push_str(&format!("{} {pin} {pref} I = {}*({isrc} + {iqe})\n", bx("in"), q(s)));
    out.push_str(&format!("{} {pout} {pref} I = {}*(-V({ip2}) + {ipd})\n", bx("out"), q(s)));
    if let Some(g) = &ppg {
        // power good against the final regulated value (the target before the soft start), as the engine
        let good = sigmoid(&format!("(V({vo}) - 0.92*({tg}))/0.01"));
        out.push_str(&format!("{} {g} {pref} I = ((1 - {good})/50 + 1e-9)*({} - {vr})\n", bx("pg"), sp_v(g)));
    }
    if let Some(e) = &pen {
        out.push_str(&format!("{} {e} {pref} {}\n", elem(&format!("{id}_en"), 'R'), num(p.num("ren", 1e6).max(1.0))));
    }
    if let Some(c) = &pnc {
        out.push_str(&format!("{} {c} {pref} 1e9\n", elem(&format!("{id}_nc"), 'R')));
    }
}
