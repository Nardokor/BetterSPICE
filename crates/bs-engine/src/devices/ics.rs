//! Analog IC macromodels (approximate class): opamp, comparator, vref,
//! reg power blocks and the 555 timer.

use crate::math::CrMath as _;
use crate::num::ClampF;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, Edge, FdBlock, G2};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::{pos, sourced, powered, sclamp, sigmoid, smax, smin, softplus};
use crate::devices::curve::Curve;

// ---------------------------------------------------------------- opamp

/// The datasheet parameters beyond the macromodel's gain, bandwidth, slew rate and swing; every one is off (and the
/// model is the plain macromodel, bit for bit) until the part sets it.
#[derive(Clone, Copy, Default)]
struct OpampX {
    /// input bias current (into each input) and offset between the two: in+ takes ib + ios / 2, in- ib - ios / 2
    ibp: f64,
    ibn: f64,
    /// 10^(-CMRR/20) (offset per volt of input common mode from mid-supply) and 10^(-PSRR/20) per volt of supply from `vs_nom`
    cm: f64,
    ps: f64,
    vs_nom: f64,
    /// output short-circuit current (infinite: none)
    isc: f64,
    /// input common-mode range, distance from each rail (None: rail to rail)
    icmr_hi: Option<f64>,
    icmr_lo: Option<f64>,
    /// noise: white voltage density (V/rtHz), its 1/f corner (Hz), current density per input (A/rtHz)
    en: f64,
    en_fc: f64,
    inn: f64,
}

/// Op-amp macromodel: slew-limited transconductance into a dominant-pole
/// node (gain, gbw, slew), anti-windup clamp, output clamped smoothly to the
/// rails minus `rail`, output resistance `rout`, supply current `iq` plus the
/// load current drawn from the rail that sources it.
/// An op-amp's macro model as the Faust export's rail-clipping port reads it ([`Opamp::dk`]).
#[derive(Clone, Debug)]
pub struct OpampDk {
    pub gain: f64,
    /// the output's headroom to each rail (V)
    pub rail_hi: f64,
    pub rail_lo: f64,
    pub rout: f64,
    /// the pole capacitor on the 1-ohm pole node (F)
    pub cpole: f64,
    /// the input stage's current limit (slew times cpole), before it is raised to reach the rails
    pub ilim: f64,
    /// the second pole (Hz), when the part has a phase margin
    pub fp2: Option<f64>,
    /// second pole over its zero (`fz2`): the share of the first pole node that passes the second pole unfiltered
    pub z2: f64,
    pub cin: f64,
    /// a 3-pin part, with rails at +-15 V
    pub rails_internal: bool,
    /// bias currents, offset current, CMRR, PSRR, output current limit, input range or noise are set
    pub extras: bool,
    /// the shutdown variant
    pub sd: bool,
}

pub struct Opamp {
    pins: Vec<usize>,
    ni: usize,
    /// second pole node (the phase margin, parameter `pm`) and the capacitors on the inputs (`cin`)
    ni2: usize,
    two: bool,
    fp2: f64,
    /// fp2 / fz2, the zero beside the second pole: (1 + s/z) / (1 + s/p) = p/z + (1 - p/z) / (1 + s/p). 0: no zero
    z2: f64,
    cin: f64,
    gain: f64,
    vos: f64,
    rail_hi: f64,
    rail_lo: f64,
    iq: f64,
    rout: f64,
    cpole: f64,
    ilim: f64,
    rails_internal: bool,
    sd: bool,
    x: Option<OpampX>,
    fd: FdBlock,
    cap: Cap2,
    cap2: Cap2,
    cin_p: Cap2,
    cin_n: Cap2,
    /// the anti-windup clamp at the last load: pole node voltage, current, slope
    clamp: (f64, f64, f64),
}

/// Knee of the anti-windup clamp on the pole node (V).
const WINDUP_KNEE: f64 = 0.01;

/// The op-amp's second pole and its zero: (present, pole in Hz, pole / zero). The pole is `fp2`, else the one the phase
/// margin `pm` asks for: gbw / tan(90 - pm), so that the loop of a follower has PM degrees where a single pole crosses
/// unity. `fz2` puts a zero beside it (negative: in the right half plane, which takes phase without taking gain), so an
/// amplifier's gain-bandwidth, crossing and phase margin can all three be met. A zero without a second pole is not used.
pub fn opamp_pole2(p: &Part, gbw: f64) -> (bool, f64, f64) {
    let pm = p.num("pm", 90.0);
    let fp2 = match p.num("fp2", 0.0) {
        f if f > 0.0 => f,
        _ if p.has("pm") && pm > 0.0 && pm < 89.9 => gbw / (90.0 - pm).to_radians().cr_tan(),
        _ => return (false, 0.0, 0.0),
    };
    let fz2 = p.num("fz2", 0.0);
    (true, fp2, if fz2 != 0.0 { fp2 / fz2 } else { 0.0 })
}

impl Opamp {
    pub fn new(p: &Part) -> Opamp {
        let gain = p.num("gain", 1e5);
        let gbw = p.num("gbw", 1e6);
        let slew = p.num("slew", 1e6);
        let cpole = gain / (2.0 * std::f64::consts::PI * gbw);
        let mut vos = p.num("vos", 0.0);
        if p.has("vos_tc") {
            vos += p.num("vos_tc", 0.0) * 1e-6 * (p.num("temp", 25.0) - p.num("tnom", 25.0));
        }
        let rail = p.num("rail", 0.0);
        let any_x = ["ib", "ios", "cmrr_db", "psrr_db", "isc", "icmr_hi", "icmr_lo", "en", "inoise"].iter().any(|k| p.has(k));
        let x = if any_x {
            let (ib, ios) = (p.num("ib", 0.0), p.num("ios", 0.0));
            let db = |k: &str| if p.has(k) { 10f64.cr_powf(-p.num(k, 0.0) / 20.0) } else { 0.0 };
            Some(OpampX {
                ibp: ib + 0.5 * ios,
                ibn: ib - 0.5 * ios,
                cm: db("cmrr_db"),
                ps: db("psrr_db"),
                vs_nom: p.num("vs_nom", 5.0),
                isc: if p.has("isc") { p.num("isc", f64::INFINITY).max(1e-9) } else { f64::INFINITY },
                icmr_hi: p.has("icmr_hi").then(|| p.num("icmr_hi", 0.0)),
                icmr_lo: p.has("icmr_lo").then(|| p.num("icmr_lo", 0.0)),
                en: p.num("en", 0.0).abs() * 1e-9,
                en_fc: p.num("en_fc", 0.0).max(0.0),
                inn: p.num("inoise", 0.0).abs() * 1e-12,
            })
        } else {
            None
        };
        // second pole from the phase margin: a unity-gain buffer pole at gbw / tan(90 - PM), so the loop of a follower
        // has PM degrees at the unity-gain crossing (a single pole is 90)
        let (two, fp2, z2) = opamp_pole2(p, gbw);
        Opamp {
            pins: p.nets.clone(),
            ni: 0,
            ni2: 0,
            two,
            fp2,
            z2,
            cin: if p.has("cin") { p.num("cin", 0.0).max(0.0) } else { 0.0 },
            gain,
            vos,
            rail_hi: if p.has("rail_hi") { p.num("rail_hi", rail) } else { rail },
            rail_lo: if p.has("rail_lo") { p.num("rail_lo", rail) } else { rail },
            iq: p.num("iq", 1e-3),
            rout: p.num("rout", 50.0).max(1e-3),
            cpole,
            ilim: slew * cpole,
            rails_internal: p.nets.len() < 5,
            sd: p.variant.as_deref() == Some("sd") && p.nets.len() >= 6,
            x,
            fd: FdBlock::default(),
            cap: Cap2::default(),
            cap2: Cap2::default(),
            cin_p: Cap2::default(),
            cin_n: Cap2::default(),
            clamp: (0.0, 0.0, 0.0),
        }
    }

    /// The figures the Faust export's rail-clipping port takes (`export_faust::dk`): the same as [`Opamp::currents`].
    pub fn dk(&self) -> OpampDk {
        OpampDk {
            gain: self.gain,
            rail_hi: self.rail_hi,
            rail_lo: self.rail_lo,
            rout: self.rout,
            cpole: self.cpole,
            ilim: self.ilim,
            fp2: self.two.then_some(self.fp2),
            z2: self.z2,
            cin: self.cin,
            rails_internal: self.rails_internal,
            extras: self.x.is_some(),
            sd: self.sd,
        }
    }

    /// The input stage's current limit at these supplies.
    fn stage_limit(&self, vpos: f64, vneg: f64) -> f64 {
        self.ilim.max(1.05 * vpos.abs().max(vneg.abs()))
    }

    /// The anti-windup clamp's current at the pole node and its slope.
    fn windup(&self, x: &[f64]) -> (f64, f64) {
        let (vpos, vneg) = if self.rails_internal { (15.0, -15.0) } else { (x[self.pins[3]], x[self.pins[4]]) };
        let (s, ilim) = (WINDUP_KNEE, self.stage_limit(vpos, vneg));
        let (up, down) = ((x[self.ni] - (vpos - self.rail_hi + 0.2)) / s, (vneg + self.rail_lo - 0.2 - x[self.ni]) / s);
        (ilim * (softplus(up) - softplus(down)), ilim / s * (sigmoid(up) + sigmoid(down)))
    }

    /// Currents into [in+, in-, out, v+, v-, (en), ni, (ni2)] for voltages v (same order).
    fn currents(&self, v: &[f64], i: &mut [f64]) {
        let (vp, vn, vo) = (v[0], v[1], v[2]);
        let (vpos, vneg) = if self.rails_internal { (15.0, -15.0) } else { (v[3], v[4]) };
        let k = if self.two { v.len() - 2 } else { v.len() - 1 }; // ni
        let vni = v[k];
        let mut vd = vp - vn + self.vos;
        let mut gate = 1.0;
        if let Some(x) = &self.x {
            if x.cm != 0.0 {
                vd += (0.5 * (vp + vn) - 0.5 * (vpos + vneg)) * x.cm;
            }
            if x.ps != 0.0 && !self.rails_internal {
                vd += (vpos - vneg - x.vs_nom) * x.ps;
            }
            // input stage out of its common-mode range: the gain collapses
            let vcm = 0.5 * (vp + vn);
            if let Some(h) = x.icmr_hi {
                gate *= sigmoid((vpos - h - vcm) / 0.05);
            }
            if let Some(l) = x.icmr_lo {
                gate *= sigmoid((vcm - vneg - l) / 0.05);
            }
        }
        // input stage: slew-limited gm into the pole node (R = 1 ohm)
        // (the stage's current limit is the pole node's swing limit too, as the node has 1 ohm: a low gain beside a small
        // slew/gbw (gain 10, gbw 1 MHz, slew 1 V/us: 1.6 V) kept the output far below the rails, so the limit is raised
        // to what reaches them; that part then slews faster than its slew spec)
        let ilim = self.stage_limit(vpos, vneg);
        let mut drive = ilim * (self.gain * vd / ilim).cr_tanh();
        if gate != 1.0 {
            drive *= gate;
        }
        let hi = vpos - self.rail_hi;
        let lo = vneg + self.rail_lo;
        // anti-windup: strong soft clamp a little beyond the output range (0.2 V out, 10 mV knee: its tail inside the
        // range is e^-20 of full drive; 0.1 V / 20 mV leaked ~0.5 mV of input error near the rails)
        let s = WINDUP_KNEE;
        let gcl = ilim / s;
        let over = s * softplus((vni - (hi + 0.2)) / s) - s * softplus(((lo - 0.2) - vni) / s);
        i[k] = vni - drive + gcl * over;
        // output stage
        // the output rounds into its swing limit over half the rail headroom (1 mV for a rail-to-rail part, at most
        // 2 % of the supply span): a fixed 2 % (100 mV on 5 V) kept a TLV906x buffer of 8 mV at 26 mV
        let w = (0.5 * 0.5 * (self.rail_hi + self.rail_lo)).clampf(1e-3, 0.02 * (hi - lo).abs().max(0.1));
        let vout_stage = match (self.two, self.z2) {
            (false, _) => vni,
            (true, z) if z == 0.0 => v[k + 1],
            (true, z) => z * vni + (1.0 - z) * v[k + 1],
        };
        let vt = sclamp(vout_stage, lo, hi, w);
        let mut g = 1.0 / self.rout;
        if self.sd {
            let ven = v[5];
            g *= sigmoid((ven - (vneg + 0.8)) / 0.05);
            g += 1e-9;
            i[5] = 0.0;
        }
        let mut iout = g * (vo - vt); // into the out pin
        if let Some(x) = &self.x {
            if x.isc.is_finite() {
                let r = iout / x.isc;
                iout /= (1.0 + r * r * r * r).sqrt().sqrt();
            }
        }
        i[2] = iout;
        i[0] = 0.0;
        i[1] = 0.0;
        if self.two {
            i[k + 1] = v[k + 1] - vni;
        }
        let mut ibsum = 0.0;
        if let Some(x) = &self.x {
            i[0] = x.ibp;
            i[1] = x.ibn;
            ibsum = x.ibp + x.ibn;
        }
        if !self.rails_internal {
            let isrc = -iout;
            let wq = 1e-6;
            // quiescent current only while the rails are up (none from a dead supply)
            let iq = self.iq * powered(vpos - vneg, 1.5, 1.0);
            let up = sourced(isrc, wq);
            i[3] = iq + up;
            i[4] = -(iq + up - isrc);
            if ibsum != 0.0 {
                // the bias currents flow in at the inputs and out of the negative rail
                i[4] -= ibsum;
            }
        }
    }

    fn block_nodes(&self) -> Vec<usize> {
        let mut n: Vec<usize> = if self.rails_internal { self.pins[..3].to_vec() } else { self.pins[..5].to_vec() };
        if self.sd {
            n.push(self.pins[5]);
        }
        n.push(self.ni);
        if self.two {
            n.push(self.ni2);
        }
        n
    }
    /// the negative-rail node the input capacitors return to (ground for a 3-pin part)
    fn vneg_node(&self) -> usize {
        if self.rails_internal {
            0
        } else {
            self.pins[4]
        }
    }
}

impl Device for Opamp {
    fn setup(&mut self, s: &mut Setup) {
        self.ni = s.internal("pole");
        if self.two {
            self.ni2 = s.internal("pole2");
        }
        let nodes = self.block_nodes();
        self.fd = FdBlock::new(s, &nodes);
        self.cap = Cap2::new(s, self.ni, 0);
        if self.two {
            self.cap2 = Cap2::new(s, self.ni2, 0);
        }
        if self.cin > 0.0 {
            let vn = self.vneg_node();
            self.cin_p = Cap2::new(s, self.pins[0], vn);
            self.cin_n = Cap2::new(s, self.pins[1], vn);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let mut fd = std::mem::take(&mut self.fd);
        let me = &*self;
        fd.load(cx, |v, i| me.currents(v, i));
        self.fd = fd;
        let (i, g) = self.windup(cx.x);
        self.clamp = (cx.x[self.ni], i, g);
        // tiny input conductance keeps the inputs defined
        self.cap.load(cx, self.cpole);
        if self.two {
            self.cap2.load(cx, 1.0 / (2.0 * std::f64::consts::PI * self.fp2));
        }
        if self.cin > 0.0 {
            self.cin_p.load(cx, self.cin);
            self.cin_n.load(cx, self.cin);
        }
    }
    /// The clamp's current at the solution against its line from the last load. A slow part with a fast slew has a clamp of
    /// 1e11 S: Newton leaves it in steps under the voltage tolerance, and stopped there with the output on the wrong rail.
    fn converged(&self, x: &[f64]) -> bool {
        let (v0, i0, g) = self.clamp;
        let i = self.windup(x).0;
        let line = i0 + g * (x[self.ni] - v0);
        (i - line).abs() <= crate::num::conv_tol().0 * i.abs().max(line.abs()) + 1e-6
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        // the pole node's 1 ohm (the SPICE export's R..._pole): the model's only noisy element. Named as inside the
        // part, so a list of generators does not read "pole" as a part of its own
        out.push(crate::noise::NoiseSrc::thermal("internal pole", self.ni, 0, 1.0, crate::noise::T_NOM));
        if let Some(x) = &self.x {
            // input-referred voltage noise: gain times it as a current into the 1 ohm pole node
            if x.en > 0.0 {
                let w = (self.gain * x.en) * (self.gain * x.en);
                out.push(crate::noise::NoiseSrc { name: "en", a: self.ni, b: 0, white: w, flicker: w * x.en_fc, fexp: 1.0 });
            }
            if x.inn > 0.0 {
                let w = x.inn * x.inn;
                out.push(crate::noise::NoiseSrc { name: "inp", a: self.pins[0], b: 0, white: w, flicker: 0.0, fexp: 1.0 });
                out.push(crate::noise::NoiseSrc { name: "inn", a: self.pins[1], b: 0, white: w, flicker: 0.0, fexp: 1.0 });
            }
        }
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let nodes = self.block_nodes();
        let mut vb = [0.0; 9];
        for (k, &n) in nodes.iter().enumerate() {
            vb[k] = x[n];
        }
        let v = &vb[..nodes.len()];
        let mut ib = [0.0; 9];
        let i = &mut ib[..nodes.len()];
        self.currents(v, i);
        for o in out.iter_mut() {
            *o = 0.0;
        }
        let np = if self.rails_internal { 3 } else { 5 };
        out[..np].copy_from_slice(&i[..np]);
        if self.sd {
            out[5] = 0.0;
        }
        if self.cin > 0.0 {
            // the input capacitors' charging current flows in at the input and out of the negative rail
            let (cp, cn) = (self.cin_p.current(st), self.cin_n.current(st));
            out[0] += cp;
            out[1] += cn;
            if !self.rails_internal {
                out[4] -= cp + cn;
            }
        }
        // 3-pin: the output current comes from the internal +-15 V rails;
        // Frame::internal_i reports it (pins do not sum to zero by design).
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let n = Opamp::new(p);
        if n.rails_internal != self.rails_internal || n.sd != self.sd || n.two != self.two || (n.cin > 0.0) != (self.cin > 0.0) {
            return Ok(false);
        }
        *self = Opamp { ni: self.ni, ni2: self.ni2, fd: std::mem::take(&mut self.fd), cap: self.cap, cap2: self.cap2, cin_p: self.cin_p, cin_n: self.cin_n, ..n };
        Ok(true)
    }
}

// ---------------------------------------------------------------- comparator

pub struct Comparator {
    n: [usize; 5],
    hyst: f64,
    tpd: f64,
    /// falling-output transition time (rising uses `tpd`), input offset, output resistance, supply current, input bias
    tpd_f: f64,
    /// propagation delay against input overdrive (`tpd_od`, points of [V, s], log axes): the output starts to move that
    /// long after the input crosses, the delay read at the largest overdrive the input has reached since the crossing
    tpd_od: Option<Curve>,
    /// a crossing whose delay is running (`tpd_od`): (time of the crossing, the output state it leads to, the largest
    /// overdrive since)
    pend: Option<(f64, bool, f64)>,
    vos: f64,
    rout: f64,
    iq: f64,
    ib: f64,
    /// push-pull output levels: how far the high level stays below V+ and the low level above V- (`voh_drop`, `vol`)
    voh_drop: f64,
    vol: f64,
    od: bool,
    high: bool,
    edge: Edge,
    /// last accepted time (the output edge is evaluated there for the pin currents)
    t: f64,
    fd: FdBlock,
}

impl Comparator {
    pub fn new(p: &Part) -> Comparator {
        let tpd = p.num("tpd", 1e-7).max(1e-10);
        Comparator {
            n: [p.nets[0], p.nets[1], p.nets[2], p.nets[3], p.nets[4]],
            hyst: p.num("hyst", 0.0),
            tpd,
            tpd_f: p.num("tpd_f", tpd).max(1e-10),
            tpd_od: Curve::read_axes(p, "tpd_od", true, true),
            pend: None,
            vos: p.num("vos", 0.0)
                + if p.has("vos_tc") { p.num("vos_tc", 0.0) * 1e-6 * (p.num("temp", 25.0) - p.num("tnom", 25.0)) } else { 0.0 },
            rout: p.num("rout", 10.0).max(1e-3),
            iq: p.num("iq", 1e-4),
            ib: p.num("ib", 0.0),
            voh_drop: p.num("voh_drop", 0.0),
            vol: p.num("vol", 0.0),
            od: p.num("opendrain", 0.0) != 0.0,
            high: false,
            edge: Edge::new(0.0, tpd),
            t: 0.0,
            fd: FdBlock::default(),
        }
    }
    /// The overdrive towards output state `w`: how far the difference (with the offset) is past the threshold it crossed.
    fn overdrive(&self, x: &[f64], w: bool) -> f64 {
        let vd = x[self.n[0]] - x[self.n[1]] + self.vos;
        if w {
            vd - 0.5 * self.hyst
        } else {
            -0.5 * self.hyst - vd
        }
    }
    /// When a pending crossing's output starts to move.
    fn fire_at(&self) -> Option<f64> {
        let (t0, _, ov) = self.pend?;
        Some(t0 + self.tpd_od.as_ref()?.at(ov.max(1e-6)))
    }
    fn want(&self, x: &[f64]) -> bool {
        let mut vd = x[self.n[0]] - x[self.n[1]];
        if self.vos != 0.0 {
            vd += self.vos;
        }
        if self.high {
            vd > -0.5 * self.hyst
        } else {
            vd > 0.5 * self.hyst
        }
    }
    fn currents(&self, s: f64, v: &[f64], i: &mut [f64]) {
        let (vo, vpos, vneg) = (v[2], v[3], v[4]);
        let rout = self.rout;
        let iout = if self.od {
            od_sink(vo, vpos, vneg, s, rout)
        } else if self.voh_drop != 0.0 || self.vol != 0.0 {
            // levels off the rails (a TTL-level output): the high level never falls below the low one, and the low level
            // is there only while the part is powered (as its supply current)
            let vol = self.vol * powered(vpos - vneg, 1.5, 1.0);
            let swing = smax(vpos - vneg - self.voh_drop - vol, 0.0, 0.05);
            (vo - (vneg + vol + swing * s)) / rout
        } else {
            let vt = vneg + (vpos - vneg) * s;
            (vo - vt) / rout
        };
        i[0] = 0.0;
        i[1] = 0.0;
        i[2] = iout;
        let isrc = -iout;
        let iq = self.iq * powered(vpos - vneg, 1.5, 1.0);
        let up = sourced(isrc, 1e-6);
        i[3] = iq + up;
        i[4] = -(iq + up - isrc);
        if self.ib != 0.0 {
            // input bias current: in at each input, out of the negative supply
            i[0] = self.ib;
            i[1] = self.ib;
            i[4] -= 2.0 * self.ib;
        }
    }
}

/// The open-drain output's sink current at edge value `s` (1 off, 0 on): the transistor pulls the output down to a target
/// that falls with the edge, v- + (v+ - v-) s / (2 (1 - s)), and does not push it up (a smooth max of 1 uV width) except
/// below v-, where the on channel conducts as the resistor rout it is ((1 - s) of it: smax(x) - smax(-x) = x), plus the
/// 1 nS leak. The target is the push-pull output's at mid edge (v+ + v-) / 2, and out of reach above when off, so an output
/// pulled up through any resistor much larger than rout crosses its mid level when the push-pull output would (half way
/// through the edge, tpd / 2 after it starts) and is off for any pull-up voltage. (V4: the conductance (1 - s) / rout
/// reached a 5 kOhm pull-up's mid level after 0.2 % of the edge: 35.9 ns of a 1.3 us tpd, verify-approx LM393 85 %.)
pub fn od_sink(vo: f64, vpos: f64, vneg: f64, s: f64, rout: f64) -> f64 {
    let vt = vneg + (vpos - vneg) * s / (2.0 * (1.0 - s) + 1e-9);
    let x = vo - vt;
    let y = vneg - vo;
    (0.5 * (x + (x * x + 1e-12).sqrt()) - (1.0 - s) * 0.5 * (y + (y * y + 1e-12).sqrt())) / rout + 1e-9 * (vo - vneg)
}

impl Device for Comparator {
    fn setup(&mut self, s: &mut Setup) {
        self.fd = FdBlock::new(s, &self.n);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let s = self.edge.value(cx.t);
        let mut fd = std::mem::take(&mut self.fd);
        let me = &*self;
        fd.load(cx, |v, i| me.currents(s, v, i));
        self.fd = fd;
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        let w = self.want(a.x);
        match self.pend {
            // a running delay: the input going back is the event (it cancels the crossing)
            Some((_, pw, _)) => w != pw,
            None => w != self.high,
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t = a.t;
        let w = self.want(a.x);
        if a.dc || self.tpd_od.is_none() {
            self.pend = None;
            if w != self.high {
                self.high = w;
                if a.dc {
                    self.edge = Edge::new(w as u8 as f64, self.tpd);
                } else {
                    self.edge.go(a.t, w as u8 as f64);
                    // the rising and the falling output may take different times
                    self.edge.tr = if w { self.tpd } else { self.tpd_f };
                }
                return true;
            }
            return false;
        }
        // tpd_od: the output starts to move the curve's delay after the crossing, read at the largest overdrive the input
        // has reached since (a step's full overdrive, not the few mV of the step that located the crossing); an input
        // that goes back before then cancels it
        match self.pend {
            Some((t0, pw, ov)) if w == pw => self.pend = Some((t0, pw, ov.max(self.overdrive(a.x, pw)))),
            Some(_) => self.pend = None,
            None if w != self.high => self.pend = Some((a.t, w, self.overdrive(a.x, w))),
            None => {}
        }
        if let (Some((_, pw, _)), Some(tf)) = (self.pend, self.fire_at()) {
            if a.t >= tf - 1e-15 * tf.abs().max(1.0) {
                self.pend = None;
                self.high = pw;
                self.edge.go(a.t, pw as u8 as f64);
                self.edge.tr = if pw { self.tpd } else { self.tpd_f };
                return true;
            }
        }
        false
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let e = self.edge.next_breakpoint(t);
        match self.fire_at() {
            Some(f) if f > t => e.min(f),
            _ => e,
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let v = [x[self.n[0]], x[self.n[1]], x[self.n[2]], x[self.n[3]], x[self.n[4]]];
        self.currents(self.edge.value(self.t), &v, out);
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("out", self.high));
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.high as u8 as f64
    }
    fn save(&self) -> Vec<f64> {
        let mut v = vec![self.high as u8 as f64];
        if let Some((t0, w, ov)) = self.pend {
            v.extend([t0, w as u8 as f64, ov]);
        }
        v
    }
    fn restore(&mut self, s: &[f64]) {
        self.high = s.first().copied().unwrap_or(0.0) != 0.0;
        self.edge = Edge::new(self.high as u8 as f64, self.tpd);
        self.pend = (s.len() >= 4).then(|| (s[1], s[2] != 0.0, s[3]));
    }
}

// ---------------------------------------------------------------- vref

/// Output-stage current limit (source and sink): the same smooth limiter as the power blocks, x / (1 + (x / lim)^4)^(1/4).
fn soft_limit(x: f64, lim: f64) -> f64 {
    let r = x / lim;
    x / (1.0 + r * r * r * r).sqrt().sqrt()
}

/// The buffer loop of a series reference (parameter `fu` set): an error amplifier of DC gain `a0` with a first pole at
/// `fp1`, a unity-gain second pole at `fp2` and an output stage of open-loop resistance `rol`. With a load capacitor on
/// the output the loop gain is `a0 / ((1 + s/wp1) (1 + s/wp2) (1 + s rol C))`, the textbook reference that rings or
/// oscillates for some capacitor values and an ESR that is too low.
#[derive(Clone, Copy)]
struct VrefLoop {
    a0: f64,
    fp1: f64,
    fp2: f64,
    rol: f64,
}

pub struct Vref {
    n: Vec<usize>,
    v: f64,
    rout: f64,
    shunt: bool,
    /// temperature factor 1 + tc dT + tc2 dT^2 (exactly 1 when no tempco is set)
    tf: f64,
    /// output current limit (series output, shunt cathode), infinite when not set
    ilim: f64,
    /// output noise: white density (V/rtHz) and the corner where the 1/f part equals it
    en: f64,
    en_fc: f64,
    lp: Option<VrefLoop>,
    /// output voltage against temperature (`vt_curve`, points of [degC, V]): scales the voltage by curve(temp) / curve(tnom)
    vt: Option<Curve>,
    /// shunt: transconductance (A/V), ref-pin current, minimum cathode-anode voltage, poles of the gm stage (0: none)
    gm: f64,
    /// shunt: the cathode current where regulation is complete (the knee of the error amplifier's current, `ikmin`)
    ikmin: f64,
    iref: f64,
    vkmin: f64,
    fgm: f64,
    fgm2: f64,
    p1: usize,
    p2: usize,
    g: G2,
    fd: FdBlock,
    cap1: Cap2,
    cap2: Cap2,
}

impl Vref {
    pub fn new(p: &Part) -> Vref {
        let mut r = Vref {
            n: p.nets.clone(),
            v: 2.5,
            rout: 0.1,
            shunt: p.variant.as_deref() == Some("shunt"),
            tf: 1.0,
            ilim: f64::INFINITY,
            en: 0.0,
            en_fc: 0.0,
            lp: None,
            vt: None,
            gm: 50.0,
            ikmin: 1e-5,
            iref: 0.0,
            vkmin: 1.0,
            fgm: 0.0,
            fgm2: 0.0,
            p1: 0,
            p2: 0,
            g: G2::default(),
            fd: FdBlock::default(),
            cap1: Cap2::default(),
            cap2: Cap2::default(),
        };
        r.read(p);
        r
    }
    /// Read the parameters (new and update): every extra is off unless the part sets it.
    fn read(&mut self, p: &Part) {
        self.v = p.num("v", 2.5);
        self.rout = p.num("rout", 0.1).max(1e-6);
        let (tc, tc2) = (p.num("tc", 0.0), p.num("tc2", 0.0));
        let dt = p.num("temp", 25.0) - p.num("tnom", 25.0);
        self.tf = if tc == 0.0 && tc2 == 0.0 { 1.0 } else { 1.0 + 1e-6 * (tc * dt + tc2 * dt * dt) };
        self.vt = Curve::read(p, "vt_curve");
        if let Some(c) = &self.vt {
            let (a, b) = (c.at(p.num("temp", 25.0)), c.at(p.num("tnom", 25.0)));
            if b != 0.0 && a.is_finite() && b.is_finite() {
                self.tf *= a / b;
            }
        }
        self.ilim = if p.has("ilim") { p.num("ilim", f64::INFINITY).max(1e-12) } else { f64::INFINITY };
        self.en = p.num("en", 0.0).abs() * 1e-9;
        self.en_fc = p.num("en_fc", 0.0).max(0.0);
        if self.shunt {
            self.gm = if p.has("zka") { 1.0 / p.num("zka", 0.02).max(1e-9) } else { 50.0 };
            self.ikmin = p.num("ikmin", 1e-5).max(1e-12);
            self.iref = p.num("iref", 0.0);
            self.vkmin = p.num("vkmin", 1.0);
            self.fgm = if p.has("fgm") { p.num("fgm", 1e6).max(1.0) } else { 0.0 };
            self.fgm2 = p.num("fp2", 1e7).max(1.0);
        } else {
            self.lp = if p.has("fu") {
                let rol = p.num("rol", 100.0).max(self.rout * 1.0001);
                let a0 = (rol / self.rout - 1.0).max(1e-3);
                let fu = p.num("fu", 1e6).max(1.0);
                Some(VrefLoop { a0, fp1: fu / a0, fp2: p.num("fp2", 10.0 * fu).max(1.0), rol })
            } else {
                None
            };
        }
    }
    fn veff(&self) -> f64 {
        if self.tf == 1.0 {
            self.v
        } else {
            self.v * self.tf
        }
    }
    /// A series reference that is not the plain source behind `rout` (current limit or buffer loop).
    fn series_fd(&self) -> bool {
        !self.shunt && (self.lp.is_some() || self.ilim.is_finite())
    }
    fn has_poles(&self) -> bool {
        (self.shunt && self.fgm > 0.0) || self.lp.is_some()
    }
    /// series: nodes [out, gnd (, pole 1, pole 2)]; `vs` is the (source-stepped) reference voltage
    fn series_currents(&self, vs: f64, v: &[f64], i: &mut [f64]) {
        let vd = v[0] - v[1];
        let (raw, a, b) = match self.lp {
            Some(l) => {
                let (u1, u2) = (v[2] - v[1], v[3] - v[1]);
                // the drive carries 1 + 1/a0 so the no-load output is exactly the reference
                (((u2 - vd) / l.rol), u1 - l.a0 * (vs * (1.0 + 1.0 / l.a0) - vd), u2 - u1)
            }
            None => ((vs - vd) / self.rout, 0.0, 0.0),
        };
        let x = if self.ilim.is_finite() { soft_limit(raw, self.ilim) } else { raw };
        i[0] = -x;
        i[1] = x;
        if self.lp.is_some() {
            i[2] = a;
            i[3] = b;
            i[1] -= a + b;
        }
    }
    /// shunt (TL431 style): cathode, anode, ref (, pole 1, pole 2). Current cathode -> anode.
    fn shunt_currents(&self, v: &[f64], i: &mut [f64]) {
        let (vk, va, vr) = (v[0], v[1], v[2]);
        let w = vr - va - self.veff();
        let poles = v.len() > 3;
        let x = if poles { self.gm * (v[4] - va) } else { self.gm * w };
        // needs ~2 V headroom; below that the device only leaks
        let head = sigmoid((vk - va - self.vkmin) / 0.1);
        let mut ika = pos(x, self.ikmin) * head;
        if self.ilim.is_finite() {
            ika = soft_limit(ika, self.ilim);
        }
        ika += 1e-9 * (vk - va);
        // reverse: anode above cathode conducts like a diode
        let rev = 1e-12 * (((va - vk) / 0.0259).min(80.0).cr_exp() - 1.0);
        i[0] = ika - rev;
        i[1] = -ika + rev;
        i[2] = 0.0;
        if self.iref != 0.0 {
            i[2] = self.iref;
            i[1] -= self.iref;
        }
        if poles {
            let (a, b) = (v[3] - va - w, v[4] - v[3]);
            i[3] = a;
            i[4] = b;
            i[1] -= a + b;
        }
    }
    fn nodes(&self) -> Vec<usize> {
        let mut n = self.n.clone();
        if self.has_poles() {
            n.push(self.p1);
            n.push(self.p2);
        }
        n
    }
    fn pole_caps(&self) -> Option<(f64, f64)> {
        let tp = 2.0 * std::f64::consts::PI;
        match self.lp {
            Some(l) => Some((1.0 / (tp * l.fp1), 1.0 / (tp * l.fp2))),
            None if self.shunt && self.fgm > 0.0 => Some((1.0 / (tp * self.fgm), 1.0 / (tp * self.fgm2))),
            None => None,
        }
    }
}

impl Device for Vref {
    fn setup(&mut self, s: &mut Setup) {
        if self.shunt || self.series_fd() {
            if self.has_poles() {
                self.p1 = s.internal("pole1");
                self.p2 = s.internal("pole2");
                self.cap1 = Cap2::new(s, self.p1, self.n[1]);
                self.cap2 = Cap2::new(s, self.p2, self.n[1]);
            }
            let nodes = self.nodes();
            self.fd = FdBlock::new(s, &nodes);
        } else {
            self.g = G2::new(s, self.n[0], self.n[1]);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        if self.shunt || self.series_fd() {
            let vs = self.veff() * cx.srcfact;
            let mut fd = std::mem::take(&mut self.fd);
            let me = &*self;
            if me.shunt {
                fd.load(cx, |v, i| me.shunt_currents(v, i));
            } else {
                fd.load(cx, |v, i| me.series_currents(vs, v, i));
            }
            self.fd = fd;
            if let Some((c1, c2)) = self.pole_caps() {
                self.cap1.load(cx, c1);
                self.cap2.load(cx, c2);
            }
        } else {
            let g = 1.0 / self.rout;
            self.g.conductance(cx, g);
            self.g.current(cx, -g * self.veff() * cx.srcfact);
        }
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        if self.en <= 0.0 || self.shunt {
            return;
        }
        // the reference's voltage noise as a current across the output resistance (plain source) or into the error
        // amplifier's pole node (buffer loop)
        let (a, k) = match self.lp {
            Some(l) => (self.p1, l.a0),
            None => (self.n[0], 1.0 / self.rout),
        };
        let w = (self.en * k) * (self.en * k);
        out.push(crate::noise::NoiseSrc { name: "vref", a, b: self.n[1], white: w, flicker: w * self.en_fc, fexp: 1.0 });
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        if self.shunt {
            let nodes = self.nodes();
            let mut vb = [0.0; 5];
            let mut ib = [0.0; 5];
            for (k, &n) in nodes.iter().enumerate() {
                vb[k] = x[n];
            }
            self.shunt_currents(&vb[..nodes.len()], &mut ib[..nodes.len()]);
            out[..3].copy_from_slice(&ib[..3]);
            if nodes.len() > 3 {
                // the pole nodes' current returns through the anode inside the part
                out[1] += ib[3] + ib[4];
            }
        } else if self.series_fd() {
            let nodes = self.nodes();
            let mut vb = [0.0; 4];
            let mut ib = [0.0; 4];
            for (k, &n) in nodes.iter().enumerate() {
                vb[k] = x[n];
            }
            self.series_currents(self.veff(), &vb[..nodes.len()], &mut ib[..nodes.len()]);
            out[0] = ib[0];
            out[1] = -ib[0];
        } else {
            let i = (self.g.v(x) - self.veff()) / self.rout;
            out[0] = i;
            out[1] = -i;
        }
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let shape = |s: &Vref| (s.has_poles(), s.series_fd());
        let before = shape(self);
        self.read(p);
        // a change of structure (a loop or a limit appearing) needs a new setup
        Ok(shape(self) == before)
    }
    fn set_dc(&mut self, v: f64) -> bool {
        self.v = v;
        true
    }
}

// ---------------------------------------------------------------- reg

#[derive(Clone, Copy, Debug, PartialEq)]
enum RegKind {
    Ldo,
    Buck,
    Boost,
    BuckBoost,
    ChargePump,
    Iso,
    Ref,
}

/// Behavioural power block (fast averaged model with ripple).
pub struct Reg {
    n: [usize; 3],
    /// the fourth pin of the isolated form (kind `iso`, pins in, out, gnd, gnd2): the output return. The output, the lag
    /// node and the loop are referenced to it, the input current returns through gnd, and the two grounds are coupled
    /// only by the barrier `r_iso` in parallel with `c_iso`. None: the three-pin form, whose gnd is both returns.
    g2: Option<usize>,
    r_iso: f64,
    c_iso: f64,
    bar_g: G2,
    bar_c: Cap2,
    nt: usize,
    kind: RegKind,
    vset: f64,
    vdo: f64,
    rout: f64,
    iq: f64,
    ilim: f64,
    psrr: f64,
    /// PSRR is modelled on kind `ldo` always (default 60 dB) and on kind `ref` only when the part sets `psrr_db`
    psrr_on: bool,
    eff: f64,
    fsw: f64,
    ripple: f64,
    tau: f64,
    mult: f64,
    /// line regulation (V of output per V of input around `vin_nom`; 0: none), dropout of a reference (None: none),
    /// output noise density (V/rtHz) and its 1/f corner (Hz)
    lnr: f64,
    vin_nom: f64,
    ref_vdo: Option<f64>,
    en: f64,
    en_fc: f64,
    /// LDO / reference output-capacitor stability (the buffer loop of the voltage reference: `fu`), soft-start time and
    /// foldback current (the limit falls to it as the output falls to 0)
    lp: Option<VrefLoop>,
    p1: usize,
    p2: usize,
    cap1: Cap2,
    cap2: Cap2,
    tss: f64,
    t_on: f64,
    was_on: bool,
    /// the last accepted point was a DC solve (its soft-start factor is 1)
    acc_dc: bool,
    /// the PSRR's input average in the AC analysis (kind ldo)
    lag: crate::devices::ext::common::PsrrLag,
    /// time constant of the PSRR's input average (s): 1 ms, or 1 / (2 pi `psrr_fc`)
    tau_psrr: f64,
    ifold: Option<f64>,
    /// Input voltage above which the block is fully on (below uvlo - 0.5 V: off, no current).
    uvlo: f64,
    vin_lp: f64,
    /// what the last solve used, for the pin currents: the input low-pass before `accept` moved it,
    /// the accepted time and the max step (ripple on/off)
    lp_solve: f64,
    t_acc: f64,
    ms_last: f64,
    /// OUT - GND step-limited: in current limit the output is flat (ilim, 1 nS beyond) and an
    /// unloaded output whose target moves by more than rout * ilim (ripple) jumped to -1 GV
    fd: crate::devices::ext::common::FdLim,
    cap: Cap2,
}

/// The kind of a `reg` block: its `kind` parameter, else its variant (a block placed or imported as variant buck with no
/// `kind` is a buck, D07), else an LDO. The JS engine reads it the same way (ui/src/engine/js/devices.ts, regKind).
pub fn reg_kind(p: &Part) -> &str {
    p.str("kind").map(str::trim).filter(|k| !k.is_empty()).or(p.variant.as_deref()).unwrap_or("ldo")
}

impl Reg {
    pub fn new(p: &Part) -> Reg {
        let kind = match reg_kind(p) {
            "buck" => RegKind::Buck,
            "boost" => RegKind::Boost,
            "buckboost" => RegKind::BuckBoost,
            "chargepump" | "inverter" | "doubler" => RegKind::ChargePump,
            "iso" => RegKind::Iso,
            "ref" => RegKind::Ref,
            _ => RegKind::Ldo,
        };
        let mult_default = if reg_kind(p) == "doubler" { 2.0 } else { -1.0 };
        // temperature drift of the set voltage (the same tc / tc2 / temp / tnom as the voltage reference)
        let (tc, tc2) = (p.num("tc", 0.0), p.num("tc2", 0.0));
        let dt = p.num("temp", 25.0) - p.num("tnom", 25.0);
        let vset = p.num("vset", 5.0);
        let vset = if tc == 0.0 && tc2 == 0.0 { vset } else { vset * (1.0 + 1e-6 * (tc * dt + tc2 * dt * dt)) };
        Reg {
            n: [p.nets[0], p.nets[1], p.nets[2]],
            g2: p.nets.get(3).copied(),
            r_iso: p.num("r_iso", crate::circuit::ISO_R_DEFAULT).max(1e-3),
            c_iso: p.num("c_iso", crate::circuit::ISO_C_DEFAULT).max(0.0),
            bar_g: G2::default(),
            bar_c: Cap2::default(),
            nt: 0,
            kind,
            vset,
            vdo: p.num("vdo", 0.3),
            rout: p.num("rout", 0.05).max(1e-6),
            iq: p.num("iq", 1e-3),
            ilim: p.num("ilim", 1.0).max(1e-9),
            psrr: 10f64.cr_powf(-p.num("psrr_db", 60.0) / 20.0),
            psrr_on: kind == RegKind::Ldo || p.has("psrr_db"),
            eff: p.num("eff", 0.9).clamp(0.01, 1.0),
            fsw: p.num("fsw", 5e5).max(1.0),
            ripple: p.num("ripple", 0.02),
            tau: p.num("tau", 2e-5).max(1e-12),
            mult: p.num("mult", mult_default),
            lnr: p.num("lnr", 0.0) * 1e-3,
            vin_nom: p.num("vin_nom", vset + p.num("vdo", 0.3) + 1.0),
            ref_vdo: if kind == RegKind::Ref && p.has("vdo") { Some(p.num("vdo", 0.3)) } else { None },
            en: p.num("en", 0.0).abs() * 1e-9,
            en_fc: p.num("en_fc", 0.0).max(0.0),
            lp: if p.has("fu") && matches!(kind, RegKind::Ldo | RegKind::Ref) {
                let rout = p.num("rout", 0.05).max(1e-6);
                let rol = p.num("rol", 100.0).max(rout * 1.0001);
                let a0 = (rol / rout - 1.0).max(1e-3);
                let fu = p.num("fu", 1e6).max(1.0);
                Some(VrefLoop { a0, fp1: fu / a0, fp2: p.num("fp2", 10.0 * fu).max(1.0), rol })
            } else {
                None
            },
            p1: 0,
            p2: 0,
            cap1: Cap2::default(),
            cap2: Cap2::default(),
            tss: if p.has("tss") { p.num("tss", 0.0).max(0.0) } else { 0.0 },
            t_on: f64::NEG_INFINITY,
            was_on: false,
            acc_dc: false,
            lag: Default::default(),
            tau_psrr: 1.0 / (2.0 * std::f64::consts::PI * p.num("psrr_fc", crate::devices::ext::common::PSRR_FC).max(1e-9)),
            ifold: if p.has("ifold") { Some(p.num("ifold", 0.0).max(0.0)) } else { None },
            uvlo: p.num("uvlo", 1.0).max(0.5),
            vin_lp: f64::NAN,
            lp_solve: f64::NAN,
            t_acc: 0.0,
            ms_last: f64::INFINITY,
            fd: Default::default(),
            cap: Cap2::default(),
        }
    }

    /// Supply factor 0..1 (exactly 0 below uvlo - 0.5 V).
    fn pw(&self, vin: f64) -> f64 {
        powered(vin, self.uvlo, 0.5)
    }

    /// Regulation target from the input voltage.
    fn target(&self, vin: f64) -> f64 {
        let w = 0.02;
        let on = self.pw(vin);
        // line regulation: the set voltage moves with the input
        let vset = if self.lnr != 0.0 { self.vset + self.lnr * (vin - self.vin_nom) } else { self.vset };
        match self.kind {
            RegKind::Ldo => smax(smin(vset, vin - self.vdo, w), 0.0, w) * on,
            RegKind::Buck => smax(smin(vset, 0.95 * vin, w), 0.0, w) * on,
            RegKind::Boost => smax(vset, vin - 0.4, w) * on + (vin - 0.4).max(0.0) * (1.0 - on),
            RegKind::BuckBoost | RegKind::Iso => vset * on,
            RegKind::ChargePump => self.mult * vin * on,
            RegKind::Ref => match self.ref_vdo {
                Some(d) => smax(smin(vset, vin - d, w), 0.0, w) * on,
                None => vset * on,
            },
        }
    }

    fn switcher(&self) -> bool {
        matches!(self.kind, RegKind::Buck | RegKind::Boost | RegKind::BuckBoost | RegKind::Iso)
    }

    /// Index of the output return in the fd node list: gnd (2), or the gnd2 pin of the isolated form (last).
    fn og(&self) -> usize {
        match (self.g2.is_some(), self.lp.is_some()) {
            (false, _) => 2,
            (true, false) => 4,
            (true, true) => 6,
        }
    }

    /// Currents into [in, out, gnd, nt (, p1, p2) (, gnd2)]. The lag node current returns
    /// through the output return (KCL holds at the part's own pins).
    fn currents(&self, t: f64, dc: bool, max_step: f64, lp: f64, v: &[f64], i: &mut [f64]) {
        let og = self.og();
        let (vi, vo, vg, vt) = (v[0], v[1], v[2], v[3]);
        // the output side's reference: gnd, or gnd2 on the isolated form
        let vr = v[og];
        let vin = vi - vg;
        let vout = vo - vr;
        let on = self.pw(vin);
        // lag node (referenced to the output return); a soft start ramps the target up after the input came up (a DC solve
        // is the steady state: fully up)
        i[3] = if self.tss > 0.0 && !dc { (vt - vr) - self.target(vin) * ((t - self.t_on) / self.tss).clamp(0.0, 1.0) } else { (vt - vr) - self.target(vin) };
        let mut tgt = vt - vr;
        if self.switcher() && self.ripple > 0.0 && max_step <= 0.1 / self.fsw {
            let ph = (t * self.fsw).fract();
            let tri = 2.0 * (2.0 * ph - 1.0).abs() - 1.0;
            tgt += self.ripple * tri * on;
        }
        if self.psrr_on && lp.is_finite() {
            tgt += self.psrr * (vin - lp) * on;
        }
        let lpp = if v.len() > 4 + self.g2.is_some() as usize { self.lp } else { None };
        let x = match lpp {
            Some(l) => (v[5] - vr - vout) / l.rol,
            None => (tgt - vout) / self.rout,
        };
        let ilim = match self.ifold {
            Some(f) => f + (self.ilim - f) * (vout / self.vset).clamp(0.0, 1.0),
            None => self.ilim,
        };
        let r = x / ilim;
        let xs = x / (1.0 + r * r * r * r).sqrt().sqrt();
        // an unpowered block cannot sink: the output goes high impedance
        let src = sourced(xs, 1e-6);
        let xs = src + (xs - src) * on + 1e-9 * (tgt - vout);
        let iin = match self.kind {
            RegKind::Ldo | RegKind::Ref => sourced(xs, 1e-6) + self.iq * on,
            _ => {
                let pout = vout * xs;
                sourced(pout, 1e-6) / (self.eff * smax(vin.abs(), 0.5, 0.05)) * on + self.iq * on
            }
        };
        i[0] = iin;
        i[1] = -xs;
        if og == 2 {
            i[2] = -iin + xs - i[3];
        } else {
            // isolated: the input current returns through gnd, the output current and the lag node through gnd2
            i[2] = -iin;
            i[og] = xs - i[3];
        }
        if let Some(l) = lpp {
            let (u1, u2) = (v[4] - vr, v[5] - vr);
            // the drive carries 1 + 1/a0 so the unloaded output is exactly the target
            let a = u1 - l.a0 * (tgt * (1.0 + 1.0 / l.a0) - vout);
            let b = u2 - u1;
            i[4] = a;
            i[5] = b;
            i[og] -= a + b;
        }
    }

    fn fd_nodes(&self) -> Vec<usize> {
        let mut n = vec![self.n[0], self.n[1], self.n[2], self.nt];
        if self.lp.is_some() {
            n.push(self.p1);
            n.push(self.p2);
        }
        if let Some(g2) = self.g2 {
            n.push(g2);
        }
        n
    }

    /// The output return's net (gnd2 on the isolated form, else gnd).
    fn ret(&self) -> usize {
        self.g2.unwrap_or(self.n[2])
    }
}

impl Device for Reg {
    fn setup(&mut self, s: &mut Setup) {
        self.nt = s.internal("target");
        let r = self.ret();
        if self.lp.is_some() {
            self.p1 = s.internal("pole1");
            self.p2 = s.internal("pole2");
            self.cap1 = Cap2::new(s, self.p1, r);
            self.cap2 = Cap2::new(s, self.p2, r);
        }
        let nodes = self.fd_nodes();
        self.fd = crate::devices::ext::common::FdLim::new(s, &nodes, &[(1, self.og())], 1.0);
        if self.psrr_on {
            self.lag = crate::devices::ext::common::PsrrLag::new(s, &nodes, self.n[0], self.n[2], self.tau_psrr);
        }
        self.cap = Cap2::new(s, self.nt, r);
        if let Some(g2) = self.g2 {
            // the isolation barrier between the two grounds
            self.bar_g = G2::new(s, self.n[2], g2);
            if self.c_iso > 0.0 {
                self.bar_c = Cap2::new(s, self.n[2], g2);
            }
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        // a DC solve is the steady state, where the input low-pass equals the input: no ripple term (a DC sweep point used
        // to see the previous point's input there, psrr x the sweep step off the operating point)
        let lp = if cx.mode == crate::engine::Mode::Dc { f64::NAN } else { self.vin_lp };
        let (t, ms) = (cx.t, cx.max_step);
        let dc = cx.mode == crate::engine::Mode::Dc;
        self.ms_last = ms;
        let mut fd = std::mem::take(&mut self.fd);
        let me = &*self;
        fd.load(cx, |v, i| me.currents(t, dc, ms, lp, v, i));
        self.fd = fd;
        self.cap.load(cx, self.tau);
        if let Some(l) = self.lp {
            let tp = 2.0 * std::f64::consts::PI;
            self.cap1.load(cx, 1.0 / (tp * l.fp1));
            self.cap2.load(cx, 1.0 / (tp * l.fp2));
        }
        if self.g2.is_some() {
            self.bar_g.conductance(cx, 1.0 / self.r_iso);
            if self.c_iso > 0.0 {
                self.bar_c.load(cx, self.c_iso);
            }
        }
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        if self.en > 0.0 {
            // the output's voltage noise as a current across the output resistance (with the loop: into the error
            // amplifier's pole node)
            let (a, b, k) = match self.lp {
                Some(l) => (self.p1, self.ret(), l.a0),
                None => (self.n[1], self.ret(), 1.0 / self.rout),
            };
            let w = (self.en * k) * (self.en * k);
            out.push(crate::noise::NoiseSrc { name: "vreg", a, b, white: w, flicker: w * self.en_fc, fexp: 1.0 });
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let vin = a.x[self.n[0]] - a.x[self.n[2]];
        self.lp_solve = if a.dc { f64::NAN } else { self.vin_lp };
        self.t_acc = a.t;
        self.acc_dc = a.dc;
        if self.tss > 0.0 {
            // a soft start counts from the moment the input brings the block on and starts again at every power-up, as the
            // export's timer; while the input is down the target is 0 (it was the full target until the input first came
            // up, so a transient from a dead input had the output follow the input before the ramp)
            let up = self.pw(vin) >= 0.5;
            if a.dc {
                self.t_on = if up { f64::NEG_INFINITY } else { f64::INFINITY };
            } else if up && !self.was_on {
                self.t_on = a.t;
            } else if !up {
                self.t_on = f64::INFINITY;
            }
            self.was_on = up;
        }
        if a.dc || !self.vin_lp.is_finite() {
            self.vin_lp = vin;
        } else {
            let k = ((a.t - a.t_prev) / self.tau_psrr).min(1.0);
            self.vin_lp += (vin - self.vin_lp) * k;
        }
        if a.dc && self.psrr_on {
            // the AC analysis's share of the PSRR's input average: d(currents)/d(average) at this operating point
            let nodes = self.fd_nodes();
            let v: Vec<f64> = nodes.iter().map(|&n| a.x[n]).collect();
            let (mut i0, mut i1) = (vec![0.0; nodes.len()], vec![0.0; nodes.len()]);
            let d = 1e-6 * self.vin_lp.abs().max(1.0);
            self.currents(a.t, false, self.ms_last, self.vin_lp, &v, &mut i0);
            self.currents(a.t, false, self.ms_last, self.vin_lp + d, &v, &mut i1);
            self.lag.set(Some(i0.iter().zip(&i1).map(|(a, b)| (b - a) / d).collect()));
        } else if a.dc {
            self.lag.set(None);
        }
        false
    }
    fn ac_load(&self, w: f64, m: &mut [crate::num::C64]) {
        self.lag.stamp(w, m);
    }
    fn ac_load_lag(&self) -> bool {
        true
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let mut v = [0.0; 7];
        let nodes = self.fd_nodes();
        for (k, &n) in nodes.iter().enumerate() {
            v[k] = x[n];
        }
        let mut i = [0.0; 7];
        self.currents(self.t_acc, self.acc_dc, self.ms_last, self.lp_solve, &v[..nodes.len()], &mut i[..nodes.len()]);
        // the lag node (fd current + cap) nets to zero inside the part
        out[0] = i[0];
        out[1] = i[1];
        match self.g2 {
            None => out[2] = -(i[0] + i[1]),
            Some(_) => {
                // the input current returns through gnd, the output current through gnd2; the barrier current flows
                // from gnd to gnd2
                let ib = self.bar_g.v(x) / self.r_iso + if self.c_iso > 0.0 { self.bar_c.current(st) } else { 0.0 };
                out[2] = -i[0] + ib;
                out[3] = -i[1] - ib;
            }
        }
    }
    fn ui_state(&self, x: &[f64]) -> f64 {
        x[self.nt] - x[self.ret()]
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let n = Reg::new(p);
        if n.lp.is_some() != self.lp.is_some() || n.g2 != self.g2 || (n.g2.is_some() && (n.c_iso > 0.0) != (self.c_iso > 0.0)) {
            return Ok(false);
        }
        *self = Reg { nt: self.nt, p1: self.p1, p2: self.p2, cap1: self.cap1, cap2: self.cap2, bar_g: self.bar_g, bar_c: self.bar_c, t_on: self.t_on, was_on: self.was_on, acc_dc: self.acc_dc, lag: std::mem::take(&mut self.lag), fd: std::mem::take(&mut self.fd), cap: self.cap, vin_lp: self.vin_lp, lp_solve: self.lp_solve, t_acc: self.t_acc, ms_last: self.ms_last, ..n };
        Ok(true)
    }
}

// ---------------------------------------------------------------- 555

/// Behavioural 555: comparators at ctrl and ctrl/2, SR latch, discharge switch.
pub struct Timer555 {
    n: [usize; 8], // gnd, trig, out, reset, ctrl, thr, dis, vcc
    mid: usize,
    q: bool,
    edge: Edge,
    /// last accepted time (the output edge is evaluated there for the pin currents)
    t: f64,
    r1: G2,
    r2: G2,
    r3: G2,
    fd: FdBlock,
    /// datasheet values (the defaults are the old fixed ones): divider resistor each, output high drop below vcc and low
    /// level, output and discharge resistance, supply current, output edge time, reset threshold, threshold and trigger
    /// levels as fractions of the control voltage, threshold and trigger pin currents
    rdiv: f64,
    voh_drop: f64,
    vol: f64,
    rout: f64,
    rdis: f64,
    iq: f64,
    tr: f64,
    vreset: f64,
    kthr: f64,
    ktrig: f64,
    ithr: f64,
    itrig: f64,
    /// propagation delay (s) from the comparator trip to the start of the output and discharge edge (`tdelay`, 0)
    tdelay: f64,
    bias: Option<(G2, G2)>,
}

impl Timer555 {
    pub fn new(p: &Part) -> Timer555 {
        let mut n = [0; 8];
        n.copy_from_slice(&p.nets[..8]);
        let tr = p.num("tpd", 1e-7).max(1e-12);
        // `family` (0.8.1): `cmos` (TLC555, LMC555, ICM7555) defaults: rail-to-rail output (no drop, 200 ohm from the TLC555 VOH 4.8 V
        // typ at -1 mA), 100 k divider, 180 uA supply, 10 pA threshold and trigger currents; any key given wins. `bipolar` (NE555)
        // is the default set.
        let cmos = p.str("family").is_some_and(|f| f.eq_ignore_ascii_case("cmos"));
        let d = |bip: f64, cm: f64| if cmos { cm } else { bip };
        Timer555 {
            n,
            mid: 0,
            q: false,
            edge: Edge::new(0.0, tr),
            t: 0.0,
            r1: G2::default(),
            r2: G2::default(),
            r3: G2::default(),
            fd: FdBlock::default(),
            rdiv: p.num("rdiv", d(5000.0, 1e5)).max(1.0),
            voh_drop: p.num("voh_drop", d(1.7, 0.0)),
            vol: p.num("vol", d(0.1, 0.0)),
            rout: p.num("rout", d(10.0, 200.0)).max(1e-3),
            rdis: p.num("rdis", 10.0).max(1e-3),
            iq: p.num("iq", d(3e-3, 180e-6)),
            tr,
            vreset: p.num("vreset", 0.7),
            kthr: p.num("kthr", 1.0),
            ktrig: p.num("ktrig", 0.5),
            ithr: p.num("ithr", d(0.0, 10e-12)),
            itrig: p.num("itrig", d(0.0, 10e-12)),
            tdelay: p.num("tdelay", 0.0).max(0.0),
            bias: None,
        }
    }
    fn want(&self, x: &[f64]) -> bool {
        let g = x[self.n[0]];
        let trig = x[self.n[1]] - g;
        let reset = x[self.n[3]] - g;
        let ctrl = x[self.n[4]] - g;
        let thr = x[self.n[5]] - g;
        if reset < self.vreset {
            return false;
        }
        if trig < self.ktrig * ctrl {
            return true;
        }
        if thr > self.kthr * ctrl {
            return false;
        }
        self.q
    }
    /// currents into [gnd, out, dis, vcc]
    fn currents(&self, s: f64, v: &[f64], i: &mut [f64]) {
        let (vg, vo, vd, vcc) = (v[0], v[1], v[2], v[3]);
        let hi = vg + smax(vcc - vg - self.voh_drop, 0.0, 0.05);
        let lo = vg + self.vol;
        let vt = lo + (hi - lo) * s;
        let iout = (vo - vt) / self.rout;
        let gdis = (1.0 - s) / self.rdis + 1e-9;
        let idis = gdis * (vd - vg);
        let iq = self.iq * powered(vcc - vg, 2.2, 1.0);
        let isrc = -iout;
        i[1] = iout;
        i[2] = idis;
        i[3] = iq + sourced(isrc, 1e-6);
        i[0] = -(i[1] + i[2] + i[3]);
    }
    fn fd_nodes(&self) -> [usize; 4] {
        [self.n[0], self.n[2], self.n[6], self.n[7]]
    }
}

impl Device for Timer555 {
    fn setup(&mut self, s: &mut Setup) {
        self.mid = s.internal("divider");
        self.r1 = G2::new(s, self.n[7], self.n[4]);
        self.r2 = G2::new(s, self.n[4], self.mid);
        self.r3 = G2::new(s, self.mid, self.n[0]);
        let nodes = self.fd_nodes();
        self.fd = FdBlock::new(s, &nodes);
        if self.ithr != 0.0 || self.itrig != 0.0 {
            self.bias = Some((G2::new(s, self.n[5], self.n[0]), G2::new(s, self.n[1], self.n[0])));
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let g = 1.0 / self.rdiv;
        self.r1.conductance(cx, g);
        self.r2.conductance(cx, g);
        self.r3.conductance(cx, g);
        if let Some((a, b)) = &self.bias {
            // the threshold and trigger pins draw their (datasheet) bias current from the circuit
            a.current(cx, self.ithr);
            b.current(cx, self.itrig);
        }
        let s = self.edge.value(cx.t);
        let mut fd = std::mem::take(&mut self.fd);
        let me = &*self;
        fd.load(cx, |v, i| me.currents(s, v, i));
        self.fd = fd;
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        self.want(a.x) != self.q
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t = a.t;
        let w = self.want(a.x);
        if w != self.q {
            self.q = w;
            if a.dc {
                self.edge = Edge::new(w as u8 as f64, self.tr);
            } else if self.tdelay > 0.0 {
                self.edge.go_delayed(a.t, self.tdelay, w as u8 as f64);
            } else {
                self.edge.go(a.t, w as u8 as f64);
            }
            return true;
        }
        false
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.edge.next_breakpoint(t)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let nodes = self.fd_nodes();
        let v = [x[nodes[0]], x[nodes[1]], x[nodes[2]], x[nodes[3]]];
        let mut i = [0.0; 4];
        self.currents(self.edge.value(self.t), &v, &mut i);
        for o in out.iter_mut() {
            *o = 0.0;
        }
        let g = 1.0 / self.rdiv;
        let i1 = self.r1.v(x) * g; // vcc -> ctrl
        let i3 = self.r3.v(x) * g; // mid -> gnd
        out[0] = i[0] - i3;
        out[2] = i[1];
        out[6] = i[2];
        out[7] = i[3] + i1;
        out[4] = -i1 + self.r2.v(x) * g;
        if self.bias.is_some() {
            out[5] += self.ithr;
            out[1] += self.itrig;
            out[0] -= self.ithr + self.itrig;
        }
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("q", self.q));
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.q as u8 as f64
    }
    fn save(&self) -> Vec<f64> {
        vec![self.q as u8 as f64]
    }
    fn restore(&mut self, s: &[f64]) {
        self.q = s.first().copied().unwrap_or(0.0) != 0.0;
        self.edge = Edge::new(self.q as u8 as f64, self.tr);
    }
}
