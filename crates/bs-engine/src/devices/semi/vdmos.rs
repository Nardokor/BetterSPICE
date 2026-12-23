//! Vertical power MOSFET, ngspice VDMOS (src/spicelib/devices/vdmos:
//! vdmosset.c defaults, vdmostemp.c `VDMOStempUpdate`, vdmosload.c
//! `VDMOSload`, vdmosconv.c, `DevCapVDMOS` in devsup.c; BSD-3, Copyright 1990
//! Regents of the University of California, T. Quarles; VDMOS 2018 H. Vogt,
//! 2020 D. Warning). This is the LTspice-compatible VDMOS that most vendor
//! power-MOSFET `.model ... VDMOS` cards are written for.
//!
//! Implemented: VTO/KP/LAMBDA/THETA/MTRIODE, KSUBTHRES/SUBSHIFT weak inversion,
//! RD/RS/RG (internal nodes), RDS, RQ/VQ quasi-saturation, CGS/CGDMIN/CGDMAX/A
//! gate charges (integrated the ngspice way), the body diode (IS, N, RB, CJO,
//! VJ, M, FC, TT, BV/IBV/NBV, EG, XTI, TM1/TM2, TTT1/TTT2, TRB1/TRB2), the
//! temperature model (MU/BEX, TCVTH/VTOTC, TEXP0/TEXP1, TRD1/2, TRS1/2, TRG1/2,
//! TKSUBTHRES1/2), instance `mult` and TEMP/DTEMP, TNOM.
//! Self-heating is not in this model but wraps it (devices/selfheat.rs); the export writes ngspice's `thermal` network
//! (RTHJC/CTHJ). Not implemented: the body diode soft reverse recovery VP.

use crate::math::CrMath as _;
use super::{Pr, BOLTZ, CHARGE, CTOK, E, EPSMIN, KOQ, REFTEMP, ROOT2};
use crate::circuit::Part;
use crate::device::Device;
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::{fetlim, limvds, pnjlim};

#[derive(Clone, Debug)]
pub struct VdmosModel {
    pub pmos: bool,
    pub vto: Option<f64>,
    pub kp: Option<f64>,
    pub phi: f64,
    pub lambda: f64,
    pub theta: f64,
    pub rd: f64,
    pub rs: f64,
    pub rg: f64,
    pub rds: Option<f64>,
    pub rq: Option<f64>,
    pub vq: Option<f64>,
    pub mtriode: f64,
    pub subshift: f64,
    pub ksubthres: f64,
    pub cgdmin: f64,
    pub cgdmax: f64,
    pub a: f64,
    pub cgs: f64,
    // body diode
    pub is: f64,
    pub n: f64,
    pub rb: f64,
    pub cjo: f64,
    pub vj: f64,
    pub mj: f64,
    pub fc: f64,
    pub tt: f64,
    pub bv: Option<f64>,
    pub ibv: f64,
    pub nbv: f64,
    pub eg: f64,
    pub xti: f64,
    // temperature
    pub mu: f64,
    pub tcvth: f64,
    pub texp0: Option<f64>,
    pub texp1: f64,
    pub trd1: f64,
    pub trd2: f64,
    pub trg1: f64,
    pub trg2: f64,
    pub trs1: f64,
    pub trs2: f64,
    pub trb1: f64,
    pub trb2: f64,
    pub tksubthres1: f64,
    pub tksubthres2: f64,
    pub tm1: f64,
    pub tm2: f64,
    pub ttt1: f64,
    pub ttt2: f64,
    pub mult: f64,
    pub tnom: Option<f64>,
    pub temp: Option<f64>,
    pub dtemp: f64,
    /// Export only: (RTHJC, CTHJ) for ngspice's thermal network (the engine's own self-heating is devices/selfheat.rs).
    pub rthjc: Option<(f64, f64)>,
}

impl VdmosModel {
    pub fn from_part(p: &Part) -> VdmosModel {
        let r = Pr::new(p);
        let pmos = p.kind == "pmos";
        VdmosModel {
            pmos,
            vto: r.get(&["vto", "vth0"]),
            kp: r.get(&["kp"]),
            phi: r.or(&["phi"], 0.6),
            lambda: r.or(&["lambda"], 0.0),
            theta: r.or(&["theta"], 0.0),
            rd: r.or(&["rd"], 0.0),
            rs: r.or(&["rs"], 0.0),
            rg: r.or(&["rg"], 0.0),
            rds: r.get(&["rds"]),
            rq: r.get(&["rq"]),
            vq: r.get(&["vq"]),
            mtriode: r.or(&["mtriode"], 1.0),
            subshift: r.or(&["subshift"], 0.0),
            ksubthres: r.or(&["ksubthres"], 0.1),
            cgdmin: r.or(&["cgdmin"], 2e-11),
            cgdmax: r.or(&["cgdmax"], 2e-9),
            a: r.or(&["a"], 1.0),
            cgs: r.or(&["cgs"], 1.4e-9),
            is: r.or(&["is"], 1e-14).max(EPSMIN),
            n: r.or(&["n"], 1.0),
            rb: r.or(&["rb"], 0.0),
            cjo: r.or(&["cjo", "cj0", "cj"], 5e-10),
            vj: r.or(&["vj"], 0.8),
            mj: r.or(&["m", "mj"], 0.5),
            fc: r.or(&["fc"], 0.5).min(0.95),
            tt: r.or(&["tt"], 0.0),
            bv: r.get(&["bv"]),
            ibv: r.or(&["ibv"], 1e-10),
            nbv: r.or(&["nbv"], 1.0),
            eg: r.or(&["eg"], 1.11).max(0.1),
            xti: r.or(&["xti"], 3.0),
            mu: r.or(&["mu", "bex"], -1.5),
            tcvth: r.or(&["tcvth", "vtotc"], 0.0),
            texp0: r.get(&["texp0"]),
            texp1: r.or(&["texp1"], 0.3),
            trd1: r.or(&["trd1"], 0.0),
            trd2: r.or(&["trd2"], 0.0),
            trg1: r.or(&["trg1"], 0.0),
            trg2: r.or(&["trg2"], 0.0),
            trs1: r.or(&["trs1"], 0.0),
            trs2: r.or(&["trs2"], 0.0),
            trb1: r.or(&["trb1"], 0.0),
            trb2: r.or(&["trb2"], 0.0),
            tksubthres1: r.or(&["tksubthres1"], 0.0),
            tksubthres2: r.or(&["tksubthres2"], 0.0),
            tm1: r.or(&["tm1"], 0.0),
            tm2: r.or(&["tm2"], 0.0),
            ttt1: r.or(&["ttt1"], 0.0),
            ttt2: r.or(&["ttt2"], 0.0),
            mult: r.or(&["mult"], 1.0),
            tnom: r.get(&["tnom", "tref"]).map(|t| t + CTOK),
            temp: r.get(&["temp"]).map(|t| t + CTOK),
            dtemp: r.or(&["dtemp"], 0.0),
            rthjc: None,
        }
    }

    fn ty(&self) -> f64 {
        if self.pmos {
            -1.0
        } else {
            1.0
        }
    }

    fn qs(&self) -> bool {
        self.rq.is_some() && self.vq.is_some()
    }

    /// ngspice `.model ... VDMOS(...)` parameters.
    pub fn spice_params(&self) -> String {
        let f = crate::export::num;
        let mut s = String::new();
        if self.pmos {
            s.push_str("pchan ");
        }
        let ty = self.ty();
        if let Some((r, c)) = self.rthjc {
            s.push_str(&format!("RTHJC={} CTHJ={} ", f(r), f(c)));
        }
        s.push_str(&format!("VTO={} KP={}", f(self.vto.unwrap_or(3.0 * ty)), f(self.kp.unwrap_or(15.0 + 5.0 * ty))));
        let mut add = |k: &str, v: f64| s.push_str(&format!(" {k}={}", f(v)));
        for (k, v) in [
            ("PHI", self.phi),
            ("LAMBDA", self.lambda),
            ("THETA", self.theta),
            ("RD", self.rd),
            ("RS", self.rs),
            ("RG", self.rg),
            ("MTRIODE", self.mtriode),
            ("SUBSHIFT", self.subshift),
            ("KSUBTHRES", self.ksubthres),
            ("CGDMIN", self.cgdmin),
            ("CGDMAX", self.cgdmax),
            ("A", self.a),
            ("CGS", self.cgs),
            ("IS", self.is),
            ("N", self.n),
            ("RB", self.rb),
            ("CJO", self.cjo),
            ("VJ", self.vj),
            ("M", self.mj),
            ("FC", self.fc),
            ("TT", self.tt),
            ("IBV", self.ibv),
            ("NBV", self.nbv),
            ("EG", self.eg),
            ("XTI", self.xti),
            ("MU", self.mu),
            ("TCVTH", self.tcvth),
            ("TEXP1", self.texp1),
            ("TRD1", self.trd1),
            ("TRD2", self.trd2),
            ("TRG1", self.trg1),
            ("TRG2", self.trg2),
            ("TRS1", self.trs1),
            ("TRS2", self.trs2),
            ("TRB1", self.trb1),
            ("TRB2", self.trb2),
            ("TKSUBTHRES1", self.tksubthres1),
            ("TKSUBTHRES2", self.tksubthres2),
            ("TM1", self.tm1),
            ("TM2", self.tm2),
            ("TTT1", self.ttt1),
            ("TTT2", self.ttt2),
        ] {
            add(k, v);
        }
        for (k, v) in [("RDS", self.rds), ("RQ", self.rq), ("VQ", self.vq), ("BV", self.bv), ("TEXP0", self.texp0)] {
            if let Some(v) = v {
                add(k, v);
            }
        }
        if let Some(t) = self.tnom {
            add("TNOM", t - CTOK);
        }
        s
    }

    pub fn spice_instance(&self) -> String {
        let f = crate::export::num;
        let mut s = String::new();
        if self.mult != 1.0 {
            s.push_str(&format!(" M={}", f(self.mult)));
        }
        if let Some(t) = self.temp {
            s.push_str(&format!(" TEMP={}", f(t - CTOK)));
        } else if self.dtemp != 0.0 {
            s.push_str(&format!(" DTEMP={}", f(self.dtemp)));
        }
        s
    }

    /// ngspice vdmostemp.c `VDMOStempUpdate`.
    fn temp_update(&self, reltol: f64) -> VdT {
        let ty = self.ty();
        let m = self.mult;
        let tnom = self.tnom.unwrap_or(REFTEMP);
        let tj = self.temp.unwrap_or(REFTEMP + self.dtemp);
        let fact1 = tnom / REFTEMP;
        let vtnom = tnom * KOQ;
        let kt1 = BOLTZ * tnom;
        let egfet1 = 1.16 - (7.02e-4 * tnom * tnom) / (tnom + 1108.0);
        let arg1 = -egfet1 / (kt1 + kt1) + 1.1150877 / (BOLTZ * (REFTEMP + REFTEMP));
        let pbfact1 = -2.0 * vtnom * (1.5 * fact1.cr_ln() + CHARGE * arg1);
        let xfc = (1.0 - self.fc).cr_ln();
        let dt = tj - tnom;
        let ratio = tj / tnom;
        let kp = self.kp.unwrap_or(15.0 + 5.0 * ty);
        let vth0 = self.vto.unwrap_or(3.0 * ty);
        let beta = kp * m * ratio.cr_powf(self.mu);
        let tvth = vth0 + self.tcvth * dt;
        let tksub = self.ksubthres * (1.0 + self.tksubthres1 * dt + self.tksubthres2 * dt * dt);
        let rd0 = match self.texp0 {
            Some(e) => self.rd / m * ratio.cr_powf(e),
            None => self.rd / m * (1.0 + self.trd1 * dt + self.trd2 * dt * dt),
        };
        let gg = if self.rg > 0.0 { m / self.rg / (1.0 + self.trg1 * dt + self.trg2 * dt * dt) } else { 0.0 };
        let gs = if self.rs > 0.0 { m / self.rs / (1.0 + self.trs1 * dt + self.trs2 * dt * dt) } else { 0.0 };
        let rq = self.rq.map(|r| r / m * ratio.cr_powf(self.texp1)).unwrap_or(0.0);
        let vt = tj * KOQ;
        let fact2 = tj / REFTEMP;
        let kt = tj * BOLTZ;
        let egfet = 1.16 - (7.02e-4 * tj * tj) / (tj + 1108.0);
        let arg = -egfet / (kt + kt) + 1.1150877 / (BOLTZ * (REFTEMP + REFTEMP));
        let pbfact = -2.0 * vt * (1.5 * fact2.cr_ln() + CHARGE * arg);
        // body diode
        let factor = 1.0 + self.tm1 * dt + self.tm2 * dt * dt;
        let tgrad = self.mj * factor;
        let pbo = (self.vj - pbfact1) / fact1;
        let gmaold = (self.vj - pbo) / pbo;
        let mut tcj = m * self.cjo / (1.0 + tgrad * (400e-6 * (tnom - REFTEMP) - gmaold));
        let mut tpot = pbfact + fact2 * pbo;
        let gmanew = (tpot - pbo) / pbo;
        tcj *= 1.0 + tgrad * (400e-6 * (tj - REFTEMP) - gmanew);
        let vte = self.n * vt;
        let a1 = (tj / tnom - 1.0) * self.eg / vte;
        let a2 = self.xti / self.n * (tj / tnom).cr_ln();
        let tsat = m * self.is * (a1 + a2).cr_exp();
        let tf1 = tpot * (1.0 - ((1.0 - tgrad) * xfc).cr_exp()) / (1.0 - tgrad);
        let mut tdepcap = self.fc * tpot;
        let tvcrit = vte * (vte / (ROOT2 * tsat)).cr_ln();
        if tdepcap > 2.5 {
            tpot = 2.5 / self.fc;
            tdepcap = self.fc * tpot;
        }
        let tbv = self.bv.map(|bv| {
            let tbv = bv.abs();
            let cbv = self.ibv;
            if cbv < tsat * tbv / vt {
                tbv
            } else {
                let tol = reltol * cbv;
                let mut xbv = tbv - self.nbv * vt * (1.0 + cbv / tsat).cr_ln();
                for _ in 0..25 {
                    xbv = tbv - self.nbv * vt * (cbv / tsat + 1.0 - xbv / vt).cr_ln();
                    let xcbv = tsat * (((tbv - xbv) / (self.nbv * vt)).cr_exp() - 1.0 + xbv / vt);
                    if (xcbv - cbv).abs() <= tol {
                        break;
                    }
                }
                xbv
            }
        });
        let ttt = self.tt * (1.0 + self.ttt1 * dt + self.ttt2 * dt * dt);
        let gb0 = if self.rb > 0.0 { m / self.rb } else { 0.0 };
        let gbpr = gb0 / (1.0 + self.trb1 * dt + self.trb2 * dt * dt);
        let gds = match self.rds {
            Some(r) if r > 0.0 => m / r,
            _ => 1e-15,
        };
        VdT {
            vt,
            beta,
            tvth,
            tksub,
            rd0,
            rq,
            gg,
            gs,
            gds,
            cgdmin: m * self.cgdmin,
            cgdmax: m * self.cgdmax,
            cgs: m * self.cgs,
            tgrad,
            tcj,
            tpot,
            tsat,
            tf1,
            tdepcap,
            tvcrit,
            tbv,
            ttt,
            gbpr,
            tf2: ((1.0 + tgrad) * xfc).cr_exp(),
            tf3: 1.0 - self.fc * (1.0 + tgrad),
            reltol,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct VdT {
    vt: f64,
    beta: f64,
    tvth: f64,
    tksub: f64,
    rd0: f64,
    rq: f64,
    gg: f64,
    gs: f64,
    gds: f64,
    cgdmin: f64,
    cgdmax: f64,
    cgs: f64,
    tgrad: f64,
    tcj: f64,
    tpot: f64,
    tsat: f64,
    tf1: f64,
    tdepcap: f64,
    tvcrit: f64,
    tbv: Option<f64>,
    ttt: f64,
    gbpr: f64,
    tf2: f64,
    tf3: f64,
    reltol: f64,
}

/// The gate-drain capacitance curve of the VDMOS on its own (`cgdmin`, `cgdmax`, `a`), for the level 1 MOSFET: the
/// capacitance of [`devcap`] and the charge as its closed integral, so a cycle returns the charge it took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CgdCurve {
    pub cmin: f64,
    pub cmax: f64,
    pub a: f64,
}

impl CgdCurve {
    /// Set by `cgdmax`. `cgdmin` is 0 and `a` 1 when not given.
    pub fn from_part(p: &Part) -> Option<CgdCurve> {
        let cmax = p.num("cgdmax", 0.0);
        (cmax > 0.0).then(|| CgdCurve { cmin: p.num("cgdmin", 0.0), cmax, a: p.num("a", 1.0) })
    }
    /// Capacitance at Vgd (n-type sign).
    pub fn cap(&self, vgd: f64) -> f64 {
        2.0 * devcap(vgd, self.cmin, self.cmax, self.a, 0.0).1
    }
    /// Charge at Vgd (n-type sign), 0 at 0 V.
    pub fn charge(&self, vgd: f64) -> f64 {
        super::datasheet::cgd_charge(vgd, 0.0, self.cmin, self.cmax, self.a)
    }
    /// ([`charge`](Self::charge), [`cap`](Self::cap)) at Vgd for the load of every Newton iteration: the same numbers bit
    /// for bit, with one arc tangent instead of two and without the terms of the charge that are 0.
    pub fn charge_and_cap(&self, vgd: f64) -> (f64, f64) {
        let a = self.a;
        let s = (self.cmax - self.cmin) / (1.0 + std::f64::consts::FRAC_PI_2);
        let y = self.cmax - s;
        if vgd > 0.0 {
            let x = a * vgd;
            let lncosh = x + (1.0 + (-2.0 * x).cr_exp()).cr_ln() - std::f64::consts::LN_2;
            (y * vgd + s * lncosh / a, s * x.cr_tanh() + y)
        } else {
            let at = (a * vgd).cr_atan();
            (y * vgd + s * (vgd * at - (1.0 + a * a * vgd * vgd).cr_ln() / (2.0 * a)), s * at + y)
        }
    }
}

/// devsup.c `DevCapVDMOS`: half capacitances (gs, gd).
fn devcap(vgd: f64, cgdmin: f64, cgdmax: f64, a: f64, cgs: f64) -> (f64, f64) {
    let s = (cgdmax - cgdmin) / (1.0 + std::f64::consts::PI / 2.0);
    let y = cgdmax - s;
    let cgd = if vgd > 0.0 { 0.5 * (s * (a * vgd).cr_tanh() + y) } else { 0.5 * (s * (a * vgd).cr_atan() + y) };
    (0.5 * cgs, cgd)
}

// terminals: d g s d' g' s' r' (body diode anode)
const TD: usize = 0;
const TG: usize = 1;
const TS: usize = 2;
const TDP: usize = 3;
const TGP: usize = 4;
const TSP: usize = 5;
const TRP: usize = 6;
const STAMPS: [(usize, usize); 25] = [
    (TD, TD),
    (TG, TG),
    (TS, TS),
    (TDP, TDP),
    (TSP, TSP),
    (TGP, TGP),
    (TG, TGP),
    (TD, TDP),
    (TGP, TG),
    (TGP, TDP),
    (TGP, TSP),
    (TS, TSP),
    (TDP, TD),
    (TDP, TGP),
    (TDP, TSP),
    (TSP, TGP),
    (TSP, TS),
    (TSP, TDP),
    (TD, TS),
    (TS, TD),
    (TRP, TRP),
    (TS, TRP),
    (TD, TRP),
    (TRP, TS),
    (TRP, TD),
];

pub struct Vdmos {
    /// d g s d' g' s' r'
    n: [usize; 7],
    pub md: VdmosModel,
    t: VdT,
    h: [usize; 27],
    st: [usize; 3], // qgs qgd qdiode
    // last load
    vgs: f64,
    vds: f64,
    von: f64,
    cd: f64,
    gm: f64,
    gds: f64,
    mode: f64,
    vd: f64,
    dcd: f64,
    dgd: f64,
    cap: [f64; 2],
    // last accepted
    vgs1: f64,
    vds1: f64,
    cap1: [f64; 2],
    sv: [f64; 27],
    rhs: [f64; 7],
    pins4: bool,
}

impl Vdmos {
    pub fn new(p: &Part) -> Vdmos {
        let md = VdmosModel::from_part(p);
        let t = md.temp_update(crate::num::conv_tol().0);
        let (d, g, s) = (p.nets[0], p.nets[1], p.nets[2]);
        Vdmos {
            n: [d, g, s, d, g, s, s],
            von: md.ty() * t.tvth,
            md,
            t,
            h: [0; 27],
            st: [0; 3],
            vgs: 0.0,
            vds: 0.0,
            cd: 0.0,
            gm: 0.0,
            gds: 0.0,
            mode: 1.0,
            vd: 0.0,
            dcd: 0.0,
            dgd: 0.0,
            cap: [0.0; 2],
            vgs1: 0.0,
            vds1: 0.0,
            cap1: [0.0; 2],
            sv: [0.0; 27],
            rhs: [0.0; 7],
            pins4: p.nets.len() >= 4,
        }
    }

    fn volts(&self, x: &[f64]) -> (f64, f64, f64) {
        let ty = self.md.ty();
        let [d, _, _, dp, gp, sp, rp] = self.n;
        (ty * (x[gp] - x[sp]), ty * (x[dp] - x[sp]), ty * (x[rp] - x[d]))
    }

    fn refresh(&mut self) {
        let rt = crate::num::conv_tol().0;
        if rt != self.t.reltol && self.md.bv.is_some() {
            self.t = self.md.temp_update(rt);
        }
    }
}

impl Device for Vdmos {
    fn setup(&mut self, s: &mut Setup) {
        let [d, g, sn, ..] = self.n;
        self.n[3] = if self.md.rd > 0.0 { s.internal("drain'") } else { d };
        self.n[4] = if self.md.rg > 0.0 { s.internal("gate'") } else { g };
        self.n[5] = if self.md.rs > 0.0 { s.internal("source'") } else { sn };
        self.n[6] = if self.md.rb > 0.0 { s.internal("body diode") } else { sn };
        for (k, &(r, c)) in STAMPS.iter().enumerate() {
            self.h[k] = s.entry(self.n[r], self.n[c]);
        }
        // quasi-saturation small-signal terms: d'-s and d'-d entries
        self.h[25] = s.entry(self.n[TDP], self.n[TS]);
        self.h[26] = s.entry(self.n[TD], self.n[TS]);
        for k in 0..3 {
            self.st[k] = s.state_charge();
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.refresh();
        let ty = self.md.ty();
        let t = &self.t;
        let md = &self.md;
        let (mut vgs, mut vds, mut vd);
        if cx.init {
            vgs = ty * md.vto.unwrap_or(3.0 * ty) + 0.1;
            vds = 0.0;
            vd = t.tvcrit;
        } else {
            let v = self.volts(cx.x);
            vgs = v.0;
            vds = v.1;
            vd = v.2;
            if cx.pred {
                self.vgs = vgs;
                self.vds = vds;
                self.vd = vd;
            }
            let mut vgd = vgs - vds;
            let vgdo = self.vgs - self.vds;
            let von = ty * self.von;
            if self.vds >= 0.0 {
                vgs = fetlim(vgs, self.vgs, von);
                vds = vgs - vgd;
                vds = limvds(vds, self.vds);
            } else {
                vgd = fetlim(vgd, vgdo, von);
                vds = vgs - vgd;
                vds = -limvds(-vds, -self.vds);
                vgs = vgd + vds;
            }
            // body diode limiting
            let vte = md.n * t.vt;
            let vtebrk = md.nbv * t.vt;
            if let Some(bv) = t.tbv.filter(|&bv| md.bv.is_some() && vd < (0.0f64).min(-bv + 10.0 * vtebrk)) {
                let (v2, l) = pnjlim(-(vd + bv), -(self.vd + bv), vtebrk, t.tvcrit);
                vd = -(v2 + bv);
                cx.noncon |= l;
            } else {
                let (v2, l) = pnjlim(vd, self.vd, vte, t.tvcrit);
                vd = v2;
                cx.noncon |= l;
            }
        }
        let vgd = vgs - vds;
        let mode = if vds >= 0.0 { 1.0 } else { -1.0 };
        // drain current (vdmosload.c)
        let von = t.tvth * ty;
        let vgst0 = if mode > 0.0 { vgs } else { vgd } - von;
        let vdsat = vgst0.max(0.0);
        let slope = t.tksub;
        let mtr = md.mtriode;
        let vdss = vds * mtr * mode;
        let t0 = 1.0 + md.lambda * vds;
        let t1 = 1.0 + md.theta * vdsat;
        let beta = t.beta;
        let betap = beta * t0 / t1;
        let dbetapdvgs = -beta * md.theta * t0 / (t1 * t1);
        let dbetapdvds = beta * md.lambda / t1;
        let t2 = ((vgst0 - md.subshift) / slope).cr_exp();
        let vgst = slope * (1.0 + t2).cr_ln();
        let dvgstdvgs = t2 / (t2 + 1.0);
        let (cdrain, gm, gds);
        if vgst <= vdss {
            cdrain = betap * vgst * vgst * 0.5;
            gm = betap * vgst * dvgstdvgs + 0.5 * dbetapdvgs * vgst * vgst;
            gds = 0.5 * dbetapdvds * vgst * vgst;
        } else {
            cdrain = betap * vdss * (vgst - 0.5 * vdss);
            gm = betap * vdss * dvgstdvgs + vdss * dbetapdvgs * (vgst - 0.5 * vdss);
            gds = vdss * dbetapdvds * (vgst - 0.5 * vdss) + betap * mtr * (vgst - 0.5 * vdss) - 0.5 * vdss * betap * mtr;
        }
        let cd = mode * cdrain;
        // drain resistance with quasi saturation
        let [dn, _, sn, ..] = self.n;
        let (mut gdrain, mut gdq) = (0.0, 0.0);
        let vdsx = cx.x[dn] - cx.x[sn];
        let vrd = cx.x[dn] - cx.x[self.n[TDP]];
        if md.qs() && mode == 1.0 {
            let vdsn = ty * vdsx;
            let vqa = md.vq.unwrap().abs();
            let rd = t.rd0 + t.rq * (vdsn / (vdsn + vqa));
            if rd > 0.0 {
                let vqs = vdsn + vqa;
                let drd_dvdsn = t.rq * vqa / (vqs * vqs);
                gdrain = 1.0 / rd + cx.gmin;
                gdq = -ty * vrd * drd_dvdsn / (rd * rd);
            } else {
                gdrain = 1.0 / t.rd0;
            }
        } else if t.rd0 > 0.0 {
            gdrain = 1.0 / t.rd0;
        }
        // gate charges
        let (cgs_h, cgd_h) = devcap(vgd, t.cgdmin, t.cgdmax, md.a, t.cgs);
        self.cap = [cgs_h, cgd_h];
        let dc = cx.dc();
        let caps = if dc { [2.0 * cgs_h, 2.0 * cgd_h] } else { [cgs_h + self.cap1[0], cgd_h + self.cap1[1]] };
        let vs = [vgs, vgd];
        let vs1 = [self.vgs1, self.vgs1 - self.vds1];
        let mut gc = [0.0; 2];
        let mut ceq = [0.0; 2];
        for k in 0..2 {
            let i = self.st[k];
            let q = if dc { vs[k] * caps[k] } else { (vs[k] - vs1[k]) * caps[k] + cx.st.q_prev(i) };
            let (cq, a0) = cx.integrate(i, q);
            gc[k] = a0 * caps[k];
            ceq[k] = cq - gc[k] * vs[k];
        }
        let [gcgs, gcgd] = gc;
        let [ceqgs, ceqgd] = ceq;
        // body diode
        let vte = md.n * t.vt;
        let vtebrk = md.nbv * t.vt;
        let (cdb, gdb) = if vd >= -3.0 * vte {
            let evd = (vd / vte).cr_exp();
            (t.tsat * (evd - 1.0), t.tsat * evd / vte)
        } else if md.bv.is_none() || vd >= -t.tbv.unwrap() {
            let a = 3.0 * vte / (vd * E);
            let a3 = a * a * a;
            (-t.tsat * (1.0 + a3), t.tsat * 3.0 * a / vd)
        } else {
            let evrev = (-(t.tbv.unwrap() + vd) / vtebrk).cr_exp();
            (-t.tsat * evrev, t.tsat * evrev / vtebrk)
        };
        let mut dcd = cdb + cx.gmin * vd;
        let mut dgd = gdb + cx.gmin;
        {
            let czero = t.tcj;
            let (dq, dc_) = if vd < t.tdepcap {
                let arg = 1.0 - vd / t.tpot;
                let sarg = (-t.tgrad * arg.cr_ln()).cr_exp();
                (t.tpot * czero * (1.0 - arg * sarg) / (1.0 - t.tgrad), czero * sarg)
            } else {
                let czof2 = czero / t.tf2;
                (
                    czero * t.tf1 + czof2 * (t.tf3 * (vd - t.tdepcap) + (t.tgrad / (t.tpot + t.tpot)) * (vd * vd - t.tdepcap * t.tdepcap)),
                    czof2 * (t.tf3 + t.tgrad * vd / t.tpot),
                )
            };
            let q = t.ttt * cdb + dq;
            let c = t.ttt * gdb + dc_;
            let (cq, a0) = cx.integrate(self.st[2], q);
            dgd += a0 * c;
            dcd += cq;
        }

        self.vgs = vgs;
        self.vds = vds;
        self.von = ty * von;
        self.cd = cd;
        self.gm = gm;
        self.gds = gds;
        self.mode = mode;
        self.vd = vd;
        self.dcd = dcd;
        self.dgd = dgd;

        let (xnrm, xrev, cdreq) = if mode >= 0.0 { (1.0, 0.0, ty * (cdrain - gds * vds - gm * vgs)) } else { (0.0, 1.0, -ty * (cdrain - gds * (-vds) - gm * vgd)) };
        let mut rhs = [0.0; 7];
        rhs[TGP] -= ty * (ceqgs + ceqgd);
        rhs[TDP] += -cdreq + ty * ceqgd;
        rhs[TSP] += cdreq + ty * ceqgs;
        // quasi-saturation: the d(Ird)/d(vds) term in the Jacobian (ngspice puts it in AC only)
        rhs[TD] += gdq * vdsx;
        rhs[TDP] -= gdq * vdsx;
        let cdeq = ty * (dcd - dgd * vd);
        rhs[TD] += cdeq;
        rhs[TRP] -= cdeq;
        let (gg, gs, gdsr, gb) = (t.gg, t.gs, t.gds, t.gbpr);
        let mut sv = [
            gdrain + gdsr + dgd,
            gg,
            gs + gdsr + gb,
            gdrain + gds + xrev * gm + gcgd,
            gs + gds + xnrm * gm + gcgs,
            gg + gcgd + gcgs,
            -gg,
            -gdrain,
            -gg,
            -gcgd,
            -gcgs,
            -gs,
            -gdrain,
            (xnrm - xrev) * gm - gcgd,
            -gds - xnrm * gm,
            -(xnrm - xrev) * gm - gcgs,
            -gs,
            -gds - xrev * gm,
            -gdsr,
            -gdsr,
            dgd + gb,
            -gb,
            -dgd,
            -gb,
            -dgd,
            0.0,
            0.0,
        ];
        // gdq: Dd += gdq, Ds -= gdq, DPd -= gdq, DPs += gdq
        sv[0] += gdq;
        sv[26] -= gdq;
        sv[12] -= gdq;
        sv[25] += gdq;
        for k in 0..27 {
            cx.m[self.h[k]] += sv[k];
        }
        for (k, v) in rhs.iter().enumerate() {
            cx.rhs[self.n[k]] += v;
        }
        self.sv = sv;
        self.rhs = rhs;
    }
    fn accept(&mut self, _a: &AcceptCtx) -> bool {
        self.vgs1 = self.vgs;
        self.vds1 = self.vds;
        self.cap1 = self.cap;
        false
    }
    fn converged(&self, x: &[f64]) -> bool {
        // ngspice VDMOSconvTest (its MOS term uses -gm*delvgs in both modes)
        let (vgs, vds, vd) = self.volts(x);
        let vgd = vgs - vds;
        let vgdo = self.vgs - self.vds;
        let delvgs = vgs - self.vgs;
        let delvds = vds - self.vds;
        let delvgd = vgd - vgdo;
        let cdhat = if self.mode >= 0.0 { self.cd - self.gm * delvgs + self.gds * delvds } else { self.cd - self.gm * delvgd + self.gds * delvds };
        let (rt, at) = crate::num::conv_tol();
        if (cdhat - self.cd).abs() >= rt * cdhat.abs().max(self.cd.abs()) + at {
            return false;
        }
        let cdh = self.dcd + self.dgd * (vd - self.vd);
        (cdh - self.dcd).abs() <= rt * cdh.abs().max(self.dcd.abs()) + at
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let mut it = [0.0; 7];
        let rows: [(usize, usize); 27] = {
            let mut r = [(0, 0); 27];
            r[..25].copy_from_slice(&STAMPS);
            r[25] = (TDP, TS);
            r[26] = (TD, TS);
            r
        };
        for (k, &(r, c)) in rows.iter().enumerate() {
            it[r] += self.sv[k] * x[self.n[c]];
        }
        for k in 0..7 {
            it[k] -= self.rhs[k];
        }
        let [d, g, s, dp, gp, sp, rp] = self.n;
        let id = it[TD] + if dp == d { it[TDP] } else { 0.0 };
        let ig = it[TG] + if gp == g { it[TGP] } else { 0.0 };
        let is = it[TS] + if sp == s { it[TSP] } else { 0.0 } + if rp == s { it[TRP] } else { 0.0 };
        out[0] = id;
        out[1] = ig;
        out[2] = is;
        if self.pins4 && out.len() >= 4 {
            out[3] = 0.0;
        }
    }
    fn set_temp(&mut self, tc: f64) -> bool {
        self.md.temp = Some(tc + CTOK);
        self.t = self.md.temp_update(crate::num::conv_tol().0);
        true
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let md = VdmosModel::from_part(p);
        if (md.rd > 0.0) != (self.md.rd > 0.0) || (md.rg > 0.0) != (self.md.rg > 0.0) || (md.rs > 0.0) != (self.md.rs > 0.0) || (md.rb > 0.0) != (self.md.rb > 0.0) || md.pmos != self.md.pmos {
            return Ok(false);
        }
        self.t = md.temp_update(crate::num::conv_tol().0);
        self.md = md;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::CgdCurve;
    use crate::math::CrMath;

    #[test]
    fn charge_and_cap_in_one_call_are_the_two_calls_bit_for_bit() {
        for (cmin, cmax, a) in [(5.666e-11, 2.284e-9, 0.5012), (7.249e-11, 1.09e-9, 25.12), (0.0, 1.826e-9, 0.4299), (1.253e-12, 4.599e-9, 100.0), (1.5e-10, 1.5e-10, 1.0)] {
            let c = CgdCurve { cmin, cmax, a };
            let same = |v: f64| {
                let (q, k) = c.charge_and_cap(v);
                assert_eq!((q.to_bits(), k.to_bits()), (c.charge(v).to_bits(), c.cap(v).to_bits()), "{c:?} at {v} V");
            };
            for i in -40_000..=40_000 {
                same(i as f64 * 0.0123457);
            }
            for e in -300..=3 {
                same(10f64.cr_powi(e));
                same(-10f64.cr_powi(e));
            }
            same(-0.0);
        }
    }
}
