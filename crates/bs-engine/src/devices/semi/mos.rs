//! MOSFET levels 1 (Shichman-Hodges), 2 (Grove-Frohman) and 3 (semi-empirical),
//! ported from ngspice (src/spicelib/devices/mos1, mos2, mos3: `MOSxsetup`
//! defaults, `MOSxtemp`, `MOSxload`, `MOSxconvTest`, and `DEVqmeyer` in
//! devsup.c; BSD-3, Copyright 1990 Regents of the University of California,
//! T. Quarles, A. Vladimirescu, S. Liu, K. Kundert).
//!
//! Common to all levels: RD/RS or RSH·NRD/NRS (internal drain'/source'), or the per-width RDW/RSW (RD = RDW / W at
//! the part's W, so a W changed after placement follows 1/W; an explicit RD/RS wins),
//! IS/JS·AD/AS bulk junctions, CBD/CBS or CJ·AD/AS + CJSW·PD/PS depletion
//! charge with MJ/MJSW/PB/FC, Meyer gate capacitances with CGSO/CGDO/CGBO
//! overlaps (charges integrated the way ngspice does: half of the Meyer
//! capacitance from this point, half from the last accepted point), TOX, UO,
//! NSUB/NSS/TPG-derived VTO/GAMMA/PHI/KP, LD, instance L/W/AD/AS/PD/PS/NRD/NRS/
//! M, TNOM and TEMP/DTEMP scaling.
//! Level 2: LAMBDA, DELTA, UCRIT/UEXP mobility, VMAX (Baum quartic), XJ,
//! NEFF, NFS weak inversion. Level 3: THETA, ETA, KAPPA, VMAX, XJ, NFS,
//! DELTA, XL/WD/XW/DELVTO.
//!
//! BetterSPICE extras (not ngspice parameters, exported as separate elements):
//! `cgs` / `cgd` fixed external capacitances and the `bodyDiode` of the power
//! variants. Legacy part defaults: level 1 without a model card uses
//! VTO = ±2 V, KP = 0.1 A/V², LAMBDA = 0.01 (always exported explicitly).

use crate::math::CrMath as _;
use super::{exp_c, Diode, DiodeModel, Pr, BOLTZ, CHARGE, CTOK, KOQ, REFTEMP, ROOT2};
use crate::circuit::Part;
use crate::device::{Cap2, Device, G2, Keep};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::{fetlim, limvds, pnjlim};

const EPSSIL: f64 = 11.7 * 8.854214871e-12;
const EPSOX: f64 = 3.9 * 8.854214871e-12;

#[derive(Clone, Debug)]
pub struct MosModel {
    pub level: u8,
    pub pmos: bool,
    pub vto: Option<f64>,
    pub kp: Option<f64>,
    pub gamma: Option<f64>,
    pub phi: Option<f64>,
    pub lambda: f64,
    pub rd: Option<f64>,
    pub rs: Option<f64>,
    pub rsh: Option<f64>,
    /// series resistance per width (ohm x metre): RD = rdw / W at the width the part runs at; an explicit rd/rs wins
    pub rdw: Option<f64>,
    pub rsw: Option<f64>,
    pub cbd: Option<f64>,
    pub cbs: Option<f64>,
    pub is: f64,
    pub pb: f64,
    pub cgso: f64,
    pub cgdo: f64,
    pub cgbo: f64,
    pub cj: Option<f64>,
    pub mj: f64,
    pub cjsw: Option<f64>,
    pub mjsw: f64,
    pub js: f64,
    pub tox: Option<f64>,
    pub ld: f64,
    pub uo: Option<f64>,
    pub fc: f64,
    pub nsub: Option<f64>,
    pub tpg: Option<f64>,
    pub nss: Option<f64>,
    // level 2 / 3
    pub delta: f64,
    pub uexp: f64,
    pub ucrit: f64,
    pub vmax: f64,
    pub xj: f64,
    pub neff: f64,
    pub nfs: f64,
    pub theta: f64,
    pub eta: f64,
    pub kappa: f64,
    pub xl: f64,
    pub wd: f64,
    pub xw: f64,
    pub delvto: f64,
    // instance
    pub l: f64,
    pub w: f64,
    pub ad: f64,
    pub as_: f64,
    pub pd: f64,
    pub ps: f64,
    pub nrd: f64,
    pub nrs: f64,
    pub mult: f64,
    pub tnom: Option<f64>,
    pub temp: Option<f64>,
    pub dtemp: f64,
    // BetterSPICE extras
    pub cgs_ext: f64,
    /// fixed gate-drain capacitor, not used with `cgd_curve`
    pub cgd_ext: f64,
    /// the VDMOS gate-drain curve (`cgdmin`, `cgdmax`, `a`)
    pub cgd_curve: Option<super::vdmos::CgdCurve>,
    /// gate resistance: the channel and the gate capacitors sit behind it
    pub rg: f64,
    pub body: bool,
}

impl MosModel {
    pub fn from_part(p: &Part) -> MosModel {
        let r = Pr::new(p);
        let pmos = p.kind == "pmos";
        let level = match r.or(&["level"], 1.0) as i32 {
            2 => 2,
            3 => 3,
            _ => 1,
        };
        let mut vto = r.get(&["vto", "vt0"]);
        let mut kp = r.get(&["kp"]);
        let mut lambda = r.get(&["lambda"]);
        let tox = r.get(&["tox"]).filter(|t| *t != 0.0);
        let nsub = r.get(&["nsub"]);
        if level == 1 {
            // legacy part defaults (a plain schematic MOSFET without a model card)
            if vto.is_none() && nsub.is_none() {
                vto = Some(if pmos { -2.0 } else { 2.0 });
            }
            if kp.is_none() && tox.is_none() {
                kp = Some(if p.has("rds_on") {
                    let v = vto.unwrap_or(0.0);
                    1.0 / (p.num("rds_on", 0.1).max(1e-6) * (10.0 - v.abs()).max(1.0))
                } else {
                    0.1
                });
            }
            if lambda.is_none() {
                lambda = Some(0.01);
            }
        }
        if p.variant.as_deref() == Some("dep") {
            if let Some(v) = vto {
                vto = Some(if pmos { v.abs() } else { -v.abs() });
            }
        }
        let power = matches!(p.variant.as_deref(), Some("power" | "gan" | "sic"));
        MosModel {
            level,
            pmos,
            vto,
            kp,
            gamma: r.get(&["gamma"]),
            phi: r.get(&["phi"]),
            lambda: lambda.unwrap_or(0.0),
            rd: r.get(&["rd"]),
            rs: r.get(&["rs"]),
            rsh: r.get(&["rsh"]),
            rdw: r.get(&["rdw"]),
            rsw: r.get(&["rsw"]),
            cbd: r.get(&["cbd"]),
            cbs: r.get(&["cbs"]),
            is: r.or(&["is"], 1e-14),
            pb: r.or(&["pb"], 0.8),
            cgso: r.or(&["cgso"], 0.0),
            cgdo: r.or(&["cgdo"], 0.0),
            cgbo: r.or(&["cgbo"], 0.0),
            cj: r.get(&["cj"]),
            mj: r.or(&["mj"], 0.5),
            cjsw: r.get(&["cjsw"]),
            mjsw: r.or(&["mjsw"], if level == 1 { 0.5 } else { 0.33 }),
            js: r.or(&["js"], 0.0),
            tox,
            ld: r.or(&["ld"], 0.0),
            uo: r.get(&["uo", "u0"]),
            fc: r.or(&["fc"], 0.5),
            nsub,
            tpg: r.get(&["tpg"]),
            nss: r.get(&["nss"]),
            delta: r.or(&["delta"], 0.0),
            uexp: r.or(&["uexp"], 0.0),
            ucrit: r.or(&["ucrit"], 1e4),
            vmax: r.or(&["vmax"], 0.0),
            xj: r.or(&["xj"], 0.0),
            neff: r.or(&["neff"], 1.0),
            nfs: r.or(&["nfs"], 0.0),
            theta: r.or(&["theta"], 0.0),
            eta: r.or(&["eta"], 0.0),
            kappa: r.or(&["kappa"], 0.2),
            xl: r.or(&["xl"], 0.0),
            wd: r.or(&["wd"], 0.0),
            xw: r.or(&["xw"], 0.0),
            delvto: r.or(&["delvto", "delvt0"], 0.0),
            l: r.or(&["l"], 1e-4),
            w: r.or(&["w"], 1e-4),
            ad: r.or(&["ad"], 0.0),
            as_: r.or(&["as"], 0.0),
            pd: r.or(&["pd"], 0.0),
            ps: r.or(&["ps"], 0.0),
            nrd: r.or(&["nrd"], 1.0),
            nrs: r.or(&["nrs"], 1.0),
            mult: r.or(&["mult", "m"], 1.0),
            tnom: r.get(&["tnom", "tref"]).map(|t| t + CTOK),
            temp: r.get(&["temp"]).map(|t| t + CTOK),
            dtemp: r.or(&["dtemp"], 0.0),
            cgs_ext: p.num("cgs", 0.0),
            cgd_ext: if p.num("cgdmax", 0.0) > 0.0 { 0.0 } else { p.num("cgd", 0.0) },
            cgd_curve: super::vdmos::CgdCurve::from_part(p),
            rg: p.num("rg", 0.0),
            body: p.num("bodyDiode", if power { 1.0 } else { 0.0 }) != 0.0,
        }
    }

    fn ty(&self) -> f64 {
        if self.pmos {
            -1.0
        } else {
            1.0
        }
    }

    /// ngspice `.model` parameters. `rdw`/`rsw` are written as the absolute ohms this part runs at its own width
    /// (RD = rdw / W, as the load computes them); an explicit rd/rs wins.
    pub fn spice_params(&self) -> String {
        let f = crate::export::num;
        let rd = self.rd.or_else(|| self.rdw.filter(|_| self.w > 0.0).map(|rw| rw / self.w));
        let rs = self.rs.or_else(|| self.rsw.filter(|_| self.w > 0.0).map(|rw| rw / self.w));
        let mut s = format!("LEVEL={}", self.level);
        let mut add = |k: &str, v: f64| s.push_str(&format!(" {k}={}", f(v)));
        for (k, v) in [
            ("VTO", self.vto),
            ("KP", self.kp),
            ("GAMMA", self.gamma),
            ("PHI", self.phi),
            ("RD", rd),
            ("RS", rs),
            ("RSH", self.rsh),
            ("CBD", self.cbd),
            ("CBS", self.cbs),
            ("CJ", self.cj),
            ("CJSW", self.cjsw),
            ("TOX", self.tox),
            ("UO", self.uo),
            ("NSUB", self.nsub),
            ("TPG", self.tpg),
            ("NSS", self.nss),
        ] {
            if let Some(v) = v {
                add(k, v);
            }
        }
        if self.level != 3 {
            add("LAMBDA", self.lambda);
        }
        add("IS", self.is);
        add("PB", self.pb);
        add("CGSO", self.cgso);
        add("CGDO", self.cgdo);
        add("CGBO", self.cgbo);
        add("MJ", self.mj);
        add("MJSW", self.mjsw);
        add("JS", self.js);
        add("LD", self.ld);
        add("FC", self.fc);
        if self.level >= 2 {
            add("DELTA", self.delta);
            add("VMAX", self.vmax);
            add("XJ", self.xj);
            add("NFS", self.nfs);
        }
        if self.level == 2 {
            add("UEXP", self.uexp);
            add("UCRIT", self.ucrit);
            add("NEFF", self.neff);
        }
        if self.level == 3 {
            add("THETA", self.theta);
            add("ETA", self.eta);
            add("KAPPA", self.kappa);
            add("XL", self.xl);
            add("WD", self.wd);
            add("XW", self.xw);
            add("DELVTO", self.delvto);
        }
        if let Some(t) = self.tnom {
            add("TNOM", t - CTOK);
        }
        s
    }

    /// Instance parameters for the element line.
    pub fn spice_instance(&self) -> String {
        let f = crate::export::num;
        let mut s = format!(" L={} W={}", f(self.l), f(self.w));
        for (k, v, d) in [("AD", self.ad, 0.0), ("AS", self.as_, 0.0), ("PD", self.pd, 0.0), ("PS", self.ps, 0.0), ("NRD", self.nrd, 1.0), ("NRS", self.nrs, 1.0), ("M", self.mult, 1.0)] {
            if v != d {
                s.push_str(&format!(" {k}={}", f(v)));
            }
        }
        if let Some(t) = self.temp {
            s.push_str(&format!(" TEMP={}", f(t - CTOK)));
        } else if self.dtemp != 0.0 {
            s.push_str(&format!(" DTEMP={}", f(self.dtemp)));
        }
        s
    }

    /// Model preprocessing and temperature update (ngspice mosXtemp.c).
    fn temp_update(&self) -> MosT {
        let ty = self.ty();
        let lvl = self.level;
        let tnom = self.tnom.unwrap_or(REFTEMP);
        let temp = self.temp.unwrap_or(REFTEMP + self.dtemp);
        let fact1 = tnom / REFTEMP;
        let vtnom = tnom * KOQ;
        let kt1 = BOLTZ * tnom;
        let egfet1 = 1.16 - (7.02e-4 * tnom * tnom) / (tnom + 1108.0);
        let arg1 = -egfet1 / (kt1 + kt1) + 1.1150877 / (BOLTZ * (REFTEMP + REFTEMP));
        let pbfact1 = -2.0 * vtnom * (1.5 * fact1.cr_ln() + CHARGE * arg1);

        let mut phi = self.phi.unwrap_or(0.6);
        let mut gamma = self.gamma.unwrap_or(0.0);
        let mut vt0 = self.vto.unwrap_or(0.0);
        let tox = match lvl {
            1 => self.tox,
            _ => Some(self.tox.unwrap_or(1e-7)),
        };
        let cox = tox.map(|t| EPSOX / t).unwrap_or(0.0);
        let uo = self.uo.unwrap_or(600.0);
        let mut kp = self.kp.unwrap_or(2e-5);
        let mut xd = 0.0; // level 2
        let mut alpha = 0.0; // level 3
        let mut coeff_dep = 0.0; // level 3
        if cox != 0.0 {
            if self.kp.is_none() {
                kp = uo * cox * 1e-4;
            }
            if let Some(nsub) = self.nsub {
                let ni = if lvl == 3 {
                    let nifact = (tnom / 300.0) * (tnom / 300.0).sqrt() * (0.5 * egfet1 * ((1.0 / 300.0) - (1.0 / tnom)) / KOQ).cr_exp();
                    1.45e16 * nifact
                } else {
                    1.45e16
                };
                if nsub * 1e6 > ni {
                    if self.phi.is_none() {
                        phi = (2.0 * vtnom * (nsub * 1e6 / ni).cr_ln()).max(0.1);
                    }
                    let fermis = ty * 0.5 * phi;
                    let mut wkfng = 3.2;
                    let tpg = self.tpg.unwrap_or(1.0);
                    if tpg != 0.0 {
                        let fermig = ty * tpg * 0.5 * egfet1;
                        wkfng = 3.25 + 0.5 * egfet1 - fermig;
                    }
                    let wkfngs = wkfng - (3.25 + 0.5 * egfet1 + fermis);
                    if self.gamma.is_none() {
                        gamma = (2.0 * 11.70 * 8.854214871e-12 * CHARGE * nsub * 1e6).sqrt() / cox;
                        if lvl == 3 {
                            gamma = (2.0 * EPSSIL * CHARGE * nsub * 1e6).sqrt() / cox;
                        }
                    }
                    if self.vto.is_none() {
                        let nss = self.nss.unwrap_or(0.0);
                        let vfb = wkfngs - nss * 1e4 * CHARGE / cox;
                        vt0 = vfb + ty * (gamma * phi.sqrt() + phi);
                    }
                    if lvl == 2 {
                        xd = ((EPSSIL + EPSSIL) / (CHARGE * nsub * 1e6)).sqrt();
                    }
                    if lvl == 3 {
                        alpha = (EPSSIL + EPSSIL) / (CHARGE * nsub * 1e6);
                        coeff_dep = alpha.sqrt();
                    }
                }
            }
        }
        let mut cjf = self.cj;
        if lvl == 2 && self.cj.is_none() {
            // mos2temp.c default (only used when CJ is given, kept for completeness)
            cjf = None;
        }
        let narrow3 = self.delta * 0.5 * std::f64::consts::PI * EPSSIL / cox;

        let vt = temp * KOQ;
        let ratio = temp / tnom;
        let fact2 = temp / REFTEMP;
        let kt = temp * BOLTZ;
        let egfet = 1.16 - (7.02e-4 * temp * temp) / (temp + 1108.0);
        let arg = -egfet / (kt + kt) + 1.1150877 / (BOLTZ * (REFTEMP + REFTEMP));
        let pbfact = -2.0 * vt * (1.5 * fact2.cr_ln() + CHARGE * arg);
        let ratio4 = ratio * ratio.sqrt();
        let tkp = kp / ratio4;
        let tuo = uo / ratio4;
        let phio = (phi - pbfact1) / fact1;
        let tphi = fact2 * phio + pbfact;
        let delv = if lvl == 3 { self.delvto } else { 0.0 };
        let tvbi = delv + vt0 - ty * (gamma * phi.sqrt()) + 0.5 * (egfet1 - egfet) + ty * 0.5 * (tphi - phi);
        let tvto = tvbi + ty * gamma * tphi.sqrt();
        let tsat = self.is * (-egfet / vt + egfet1 / vtnom).cr_exp();
        let tsatd = self.js * (-egfet / vt + egfet1 / vtnom).cr_exp();
        let pbo = (self.pb - pbfact1) / fact1;
        let gmaold = (self.pb - pbo) / pbo;
        let capfact = 1.0 / (1.0 + self.mj * (4e-4 * (tnom - REFTEMP) - gmaold));
        let mut tcbd = self.cbd.unwrap_or(0.0) * capfact;
        let mut tcbs = self.cbs.unwrap_or(0.0) * capfact;
        let mut tcj = cjf.unwrap_or(0.0) * capfact;
        let capfact = 1.0 / (1.0 + self.mjsw * (4e-4 * (tnom - REFTEMP) - gmaold));
        let mut tcjsw = self.cjsw.unwrap_or(0.0) * capfact;
        let tbulkpot = fact2 * pbo + pbfact;
        let gmanew = (tbulkpot - pbo) / pbo;
        let capfact = 1.0 + self.mj * (4e-4 * (temp - REFTEMP) - gmanew);
        tcbd *= capfact;
        tcbs *= capfact;
        tcj *= capfact;
        tcjsw *= 1.0 + self.mjsw * (4e-4 * (temp - REFTEMP) - gmanew);
        let tdepcap = self.fc * tbulkpot;
        let m = self.mult;
        let use_dens = if lvl == 3 { self.js != 0.0 } else { tsatd != 0.0 };
        let (vcrit_d, vcrit_s) = if !use_dens || self.ad == 0.0 || self.as_ == 0.0 {
            let v = vt * (vt / (ROOT2 * m * tsat)).cr_ln();
            (v, v)
        } else {
            (vt * (vt / (ROOT2 * m * tsatd * self.ad)).cr_ln(), vt * (vt / (ROOT2 * m * tsatd * self.as_)).cr_ln())
        };
        let jcap = |cb: Option<f64>, tcb: f64, area: f64, perim: f64| -> (f64, f64) {
            let cz = if cb.is_some() {
                tcb * m
            } else if cjf.is_some() {
                tcj * area * m
            } else {
                0.0
            };
            let czsw = if self.cjsw.is_some() { tcjsw * perim * m } else { 0.0 };
            (cz, czsw)
        };
        let (czbd, czbdsw) = jcap(self.cbd, tcbd, self.ad, self.pd);
        let (czbs, czbssw) = jcap(self.cbs, tcbs, self.as_, self.ps);
        let a = 1.0 - self.fc;
        let sarg = (-self.mj * a.cr_ln()).cr_exp();
        let sargsw = (-self.mjsw * a.cr_ln()).cr_exp();
        let fs = |cz: f64, czsw: f64| -> (f64, f64, f64) {
            let f2 = cz * (1.0 - self.fc * (1.0 + self.mj)) * sarg / a + czsw * (1.0 - self.fc * (1.0 + self.mjsw)) * sargsw / a;
            let f3 = cz * self.mj * sarg / a / tbulkpot + czsw * self.mjsw * sargsw / a / tbulkpot;
            let f4 = cz * tbulkpot * (1.0 - a * sarg) / (1.0 - self.mj) + czsw * tbulkpot * (1.0 - a * sargsw) / (1.0 - self.mjsw) - f3 / 2.0 * (tdepcap * tdepcap) - tdepcap * f2;
            (f2, f3, f4)
        };
        let (f2d, f3d, f4d) = fs(czbd, czbdsw);
        let (f2s, f3s, f4s) = fs(czbs, czbssw);
        let cond = |r: Option<f64>, sq: f64| -> f64 {
            match r {
                Some(r) => {
                    if r != 0.0 {
                        m / r
                    } else {
                        0.0
                    }
                }
                None => match self.rsh {
                    Some(rsh) if rsh != 0.0 && sq != 0.0 => m / (rsh * sq),
                    _ => 0.0,
                },
            }
        };
        // `rdw`/`rsw` are series resistances per width (ohm x metre): RD = rdw / W at the width the part runs at, so a
        // W changed after placement follows 1/W; an explicit rd/rs wins
        let series = |r: Option<f64>, rw: Option<f64>| r.or_else(|| rw.filter(|_| self.w > 0.0).map(|rw| rw / self.w));
        let gdr = cond(series(self.rd, self.rdw), self.nrd);
        let gsr = cond(series(self.rs, self.rsw), self.nrs);

        let (leff, weff) = if lvl == 3 { (self.l - 2.0 * self.ld + self.xl, self.w - 2.0 * self.wd + self.xw) } else { (self.l - 2.0 * self.ld, self.w) };
        let (dsat, ssat) = if !use_dens || self.ad == 0.0 || self.as_ == 0.0 { (m * tsat, m * tsat) } else { (tsatd * m * self.ad, tsatd * m * self.as_) };
        MosT {
            vt,
            tphi,
            tvbi,
            tvto,
            tbulkpot,
            tdepcap,
            tuo,
            gamma,
            dsat,
            ssat,
            vcrit_d,
            vcrit_s,
            czbd,
            czbdsw,
            czbs,
            czbssw,
            f2d,
            f3d,
            f4d,
            f2s,
            f3s,
            f4s,
            gdr,
            gsr,
            leff,
            weff,
            beta: tkp * m * weff / leff,
            cox,
            oxcap: cox * leff * m * weff,
            cgs_ov: self.cgso * m * weff,
            cgd_ov: self.cgdo * m * weff,
            cgb_ov: self.cgbo * m * leff,
            xd,
            alpha,
            coeff_dep,
            narrow3,
        }
    }
}

/// Temperature-adjusted instance values (ngspice MOSxinstance `MOSxt*`).
#[derive(Clone, Debug, Default)]
struct MosT {
    vt: f64,
    tphi: f64,
    tvbi: f64,
    tvto: f64,
    tbulkpot: f64,
    tdepcap: f64,
    tuo: f64,
    gamma: f64,
    dsat: f64,
    ssat: f64,
    vcrit_d: f64,
    vcrit_s: f64,
    czbd: f64,
    czbdsw: f64,
    czbs: f64,
    czbssw: f64,
    f2d: f64,
    f3d: f64,
    f4d: f64,
    f2s: f64,
    f3s: f64,
    f4s: f64,
    gdr: f64,
    gsr: f64,
    leff: f64,
    weff: f64,
    beta: f64,
    cox: f64,
    oxcap: f64,
    cgs_ov: f64,
    cgd_ov: f64,
    cgb_ov: f64,
    xd: f64,
    alpha: f64,
    coeff_dep: f64,
    narrow3: f64,
}

/// Drain current result in the device's own (mode-swapped) frame.
#[derive(Clone, Copy, Debug, Default)]
struct Ids {
    cdrain: f64,
    gm: f64,
    gds: f64,
    gmbs: f64,
    von: f64,
    vdsat: f64,
}

impl MosModel {
    /// ngspice mos1load.c Shichman-Hodges block.
    fn ids1(&self, t: &MosT, lvgs: f64, lvds: f64, lvbs: f64) -> Ids {
        let sarg = if lvbs <= 0.0 {
            (t.tphi - lvbs).sqrt()
        } else {
            let s = t.tphi.sqrt();
            (s - lvbs / (s + s)).max(0.0)
        };
        let von = t.tvbi * self.ty() + t.gamma * sarg;
        let vgst = lvgs - von;
        let vdsat = vgst.max(0.0);
        // gmbs = gm * gamma * (-d sarg / d vbs): 1 / (2 sarg) on the square-root branch; with the bulk forward-biased
        // sarg = sqrt(phi) - vbs / (2 sqrt(phi)) has the slope -1 / (2 sqrt(phi)), where ngspice's mos1load.c keeps
        // 1 / (2 sarg) (OR1-4)
        let arg = if sarg <= 0.0 {
            0.0
        } else if lvbs <= 0.0 {
            t.gamma / (sarg + sarg)
        } else {
            let s = t.tphi.sqrt();
            t.gamma / (s + s)
        };
        if vgst <= 0.0 {
            return Ids { von, vdsat, ..Ids::default() };
        }
        let beta = t.beta;
        let l = self.lambda;
        let betap = beta * (1.0 + l * lvds);
        if vgst <= lvds {
            let gm = betap * vgst;
            Ids { cdrain: betap * vgst * vgst * 0.5, gm, gds: l * beta * vgst * vgst * 0.5, gmbs: gm * arg, von, vdsat }
        } else {
            let gm = betap * lvds;
            Ids { cdrain: betap * lvds * (vgst - 0.5 * lvds), gm, gds: betap * (vgst - lvds) + l * beta * lvds * (vgst - 0.5 * lvds), gmbs: gm * arg, von, vdsat }
        }
    }

    /// ngspice mos2load.c (moseq2).
    #[allow(unused_assignments)]
    fn ids2(&self, t: &MosT, lvgs: f64, lvds: f64, lvbs: f64) -> Ids {
        const SIG1: [f64; 4] = [1.0, -1.0, 1.0, -1.0];
        const SIG2: [f64; 4] = [1.0, 1.0, -1.0, -1.0];
        let vt = t.vt;
        let leff = t.leff;
        let unscaled_ox = t.cox * leff * self.w;
        let oxide_cap = unscaled_ox * self.mult;
        let beta_inst = t.beta;
        let gamma = t.gamma;
        let nsub = self.nsub.filter(|n| *n * 1e6 > 1.45e16 && t.cox != 0.0).unwrap_or(0.0);
        let xd = t.xd;
        let xj = self.xj;
        let nfs = self.nfs;
        let vmax = self.vmax;
        let mut xlamda = self.lambda;
        let tphi = t.tphi;
        let phi_min_vbs = tphi - lvbs;
        let (sarg1, dsrgdb, d2sdb2);
        let mut sphi;
        let mut sphi3;
        if lvbs <= 0.0 {
            sarg1 = phi_min_vbs.sqrt();
            dsrgdb = -0.5 / sarg1;
            d2sdb2 = 0.5 * dsrgdb / phi_min_vbs;
        } else {
            sphi = tphi.sqrt();
            sphi3 = tphi * sphi;
            sarg1 = sphi / (1.0 + 0.5 * lvbs / tphi);
            let tmp = sarg1 / sphi3;
            dsrgdb = -0.5 * sarg1 * tmp;
            d2sdb2 = -dsrgdb * tmp;
        }
        let (mut barg, mut dbrgdb, d2bdb2);
        if (lvbs - lvds) <= 0.0 {
            barg = (phi_min_vbs + lvds).sqrt();
            dbrgdb = -0.5 / barg;
            d2bdb2 = 0.5 * dbrgdb / (phi_min_vbs + lvds);
        } else {
            sphi = tphi.sqrt();
            sphi3 = tphi * sphi;
            barg = sphi / (1.0 + 0.5 * (lvbs - lvds) / tphi);
            let tmp = barg / sphi3;
            dbrgdb = -0.5 * barg * tmp;
            d2bdb2 = -dbrgdb * tmp;
        }
        let factor = 0.125 * self.delta * 2.0 * std::f64::consts::PI * EPSSIL / unscaled_ox * leff;
        let eta = 1.0 + factor;
        let vbin = t.tvbi * self.ty() + factor * phi_min_vbs;
        let gamasd;
        let dgddvb;
        let mut dgdvds = 0.0;
        let mut dgddb2 = 0.0;
        let mut d2gdvbvd = 0.0;
        if gamma > 0.0 || nsub > 0.0 {
            let xwd = xd * barg;
            let xws = xd * sarg1;
            let mut argss = 0.0;
            let mut argsd = 0.0;
            let mut dbargs = 0.0;
            let mut dbargd = 0.0;
            let (mut argxs, mut argxd, mut args, mut argd) = (0.0, 0.0, 0.0, 0.0);
            if xj > 0.0 {
                let tmp = 2.0 / xj;
                argxs = 1.0 + xws * tmp;
                argxd = 1.0 + xwd * tmp;
                args = argxs.sqrt();
                argd = argxd.sqrt();
                let tmp = 0.5 * xj / leff;
                argss = tmp * (args - 1.0);
                argsd = tmp * (argd - 1.0);
            }
            gamasd = gamma * (1.0 - argss - argsd);
            let dbxwd = xd * dbrgdb;
            let dbxws = xd * dsrgdb;
            if xj > 0.0 {
                let tmp = 0.5 / leff;
                dbargs = tmp * dbxws / args;
                dbargd = tmp * dbxwd / argd;
                let d2ss = 0.5 * xd / (leff * args) * (d2sdb2 - xd * dsrgdb * dsrgdb / (xj * argxs));
                let d2sd = 0.5 * xd / (leff * argd) * (d2bdb2 - xd * dbrgdb * dbrgdb / (xj * argxd));
                dgddb2 = -gamma * (d2ss + d2sd);
                d2gdvbvd = gamma * d2sd;
            }
            dgddvb = -gamma * (dbargs + dbargd);
            if xj > 0.0 {
                let ddxwd = -dbxwd;
                dgdvds = -gamma * 0.5 * ddxwd / (leff * argd);
            }
        } else {
            gamasd = gamma;
            dgddvb = 0.0;
        }
        let mut von = vbin + gamasd * sarg1;
        let vth = von;
        let mut vdsat = 0.0;
        let mut xn = 0.0;
        let mut argg = 0.0;
        let vgst;
        let cutoff = |von: f64, vdsat: f64| Ids { von, vdsat, ..Ids::default() };
        if nfs != 0.0 && oxide_cap != 0.0 {
            let cfs = CHARGE * nfs * 1e4;
            let cdonco = -(gamasd * dsrgdb + dgddvb * sarg1) + factor;
            xn = 1.0 + cfs / unscaled_ox * self.w * leff + cdonco;
            let tmp = vt * xn;
            von += tmp;
            argg = 1.0 / tmp;
            vgst = lvgs - von;
        } else {
            vgst = lvgs - von;
            if lvgs <= vbin {
                return cutoff(von, vdsat);
            }
        }
        let sarg3 = sarg1 * sarg1 * sarg1;
        let sbiarg = t.tbulkpot.sqrt();
        let mut gammad = gamasd;
        let mut dgdvbs = dgddvb;
        let mut body = barg * barg * barg - sarg3;
        let mut gdbdv = 2.0 * gammad * (barg * barg * dbrgdb - sarg1 * sarg1 * dsrgdb);
        let mut dodvbs = -factor + dgdvbs * sarg1 + gammad * dsrgdb;
        let mut dodvds = dgdvds * sarg1;
        let mut dxndvb = 0.0;
        let mut dxndvd = 0.0;
        let (ufact, ueff, dudvgs, dudvds, dudvbs);
        let mut mob = false;
        if nfs != 0.0 && oxide_cap != 0.0 {
            dxndvb = -(2.0 * dgdvbs * dsrgdb + gammad * d2sdb2 + dgddb2 * sarg1);
            dodvbs += vt * dxndvb;
            dxndvd = -(dgdvds * dsrgdb + d2gdvbvd * sarg1);
            dodvds = dgdvds * sarg1 + vt * dxndvd;
        }
        if oxide_cap > 0.0 {
            let udenom = vgst;
            let tmp = self.ucrit * 100.0 * EPSSIL / t.cox;
            if udenom > tmp {
                mob = true;
                let uf = (self.uexp * (tmp / udenom).cr_ln()).cr_exp();
                ufact = uf;
                ueff = self.uo.unwrap_or(600.0) * 1e-4 * uf;
                dudvgs = -uf * self.uexp / udenom;
                dudvds = self.uexp * uf * dodvds / vgst;
                dudvbs = self.uexp * uf * dodvbs / vgst;
            } else {
                ufact = 1.0;
                ueff = self.uo.unwrap_or(600.0) * 1e-4;
                dudvgs = 0.0;
                dudvds = 0.0;
                dudvbs = 0.0;
            }
        } else {
            ufact = 1.0;
            ueff = self.uo.unwrap_or(600.0) * 1e-4;
            dudvgs = 0.0;
            dudvds = 0.0;
            dudvbs = 0.0;
        }
        let _ = mob;
        // saturation voltage (Grove-Frohman)
        let mut vgsx = lvgs;
        gammad = gamasd / eta;
        dgdvbs = dgddvb;
        if nfs != 0.0 && oxide_cap != 0.0 {
            vgsx = lvgs.max(von);
        }
        let (mut dsdvgs, mut dsdvbs);
        // d vdsat / d vds: vdsat depends on vds through gammad (the short-channel factor of `xj`) and, with VMAX,
        // through the mobility; ngspice's mos2load.c has no such term (OR1-3). Used for gds only.
        let mut dsdvds = 0.0;
        // d vdsat / d vgsx, exact: in weak inversion vgsx = von, which moves with vds and vbs (gds, gmbs only)
        let mut dsdvx = 0.0;
        let mut vdsat_clamped = false;
        if gammad > 0.0 {
            let gammd2 = gammad * gammad;
            let argv = (vgsx - vbin) / eta + phi_min_vbs;
            if argv <= 0.0 {
                vdsat = 0.0;
                dsdvgs = 0.0;
                dsdvbs = 0.0;
            } else {
                let arg1 = (1.0 + 4.0 * argv / gammd2).sqrt();
                vdsat = (vgsx - vbin) / eta + gammd2 * (1.0 - arg1) / 2.0;
                let held = vdsat < 0.0;
                vdsat = vdsat.max(0.0);
                dsdvgs = (1.0 - 1.0 / arg1) / eta;
                dsdvbs = (gammad * (1.0 - arg1) + 2.0 * argv / (gammad * arg1)) / eta * dgdvbs + 1.0 / arg1 + factor * dsdvgs;
                if held {
                    // vdsat held at 0 does not move: ngspice keeps dsdvgs and dsdvbs here, which gives a gm and a
                    // gmbs where the current is zero (gm is kept as it is; gds and gmbs are exact, OR1-3)
                    dsdvbs = 0.0;
                } else {
                    dsdvds = (gammad * (1.0 - arg1) + 2.0 * argv / (gammad * arg1)) / eta * dgdvds;
                    dsdvx = (1.0 - 1.0 / arg1) / eta;
                }
            }
        } else {
            vdsat = ((vgsx - vbin) / eta).max(0.0);
            dsdvgs = 1.0;
            dsdvbs = 0.0;
            if vdsat > 0.0 {
                dsdvx = 1.0 / eta;
            }
        }
        let mut dsdvb_q: Option<f64> = None;
        // without a root of the quartic vdsat stays the value above, and so do its derivatives
        let dsdvbs_nv = dsdvbs;
        if vmax > 0.0 {
            let v1 = (vgsx - vbin) / eta + phi_min_vbs;
            let v2 = phi_min_vbs;
            let xv = vmax * leff / ueff;
            let a1 = gammad / 0.75;
            let b1 = -2.0 * (v1 + xv);
            let c1 = -2.0 * gammad * xv;
            let d1 = 2.0 * v1 * (v2 + xv) - v2 * v2 - 4.0 / 3.0 * gammad * sarg3;
            let a = -b1;
            let b = a1 * c1 - 4.0 * d1;
            let c = -d1 * (a1 * a1 - 4.0 * b1) - c1 * c1;
            let r = -a * a / 3.0 + b;
            let s = 2.0 * a * a * a / 27.0 - a * b / 3.0 + c;
            let r3 = r * r * r;
            let s2 = s * s;
            let p = s2 / 4.0 + r3 / 27.0;
            let p0 = p.abs();
            let p2 = p0.sqrt();
            let y3 = if p < 0.0 {
                let ro = (s2 / 4.0 + p0).sqrt();
                let ro = (ro.cr_ln() / 3.0).cr_exp();
                let fi = (-2.0 * p2 / s).cr_atan();
                2.0 * ro * (fi / 3.0).cr_cos() - a / 3.0
            } else {
                let p3 = (-s / 2.0 + p2).abs().cr_ln() / 3.0;
                let p4 = (-s / 2.0 - p2).abs().cr_ln() / 3.0;
                p3.cr_exp() + p4.cr_exp() - a / 3.0
            };
            let mut x4 = [0.0f64; 8];
            let mut iknt = 0usize;
            let a3 = (a1 * a1 / 4.0 - b1 + y3).sqrt();
            let b3 = (y3 * y3 / 4.0 - d1).sqrt();
            for i in 0..4 {
                let a4 = a1 / 2.0 + SIG1[i] * a3;
                let b4 = y3 / 2.0 + SIG2[i] * b3;
                let delta4 = a4 * a4 / 4.0 - b4;
                if delta4 < 0.0 {
                    continue;
                }
                let tmp = delta4.sqrt();
                x4[iknt] = -a4 / 2.0 + tmp;
                iknt += 1;
                x4[iknt] = -a4 / 2.0 - tmp;
                iknt += 1;
            }
            let mut jknt = 0;
            let mut xvalid = 0.0;
            for &x in x4.iter().take(iknt) {
                if x <= 0.0 {
                    continue;
                }
                let poly = x * x * x * x + a1 * x * x * x + b1 * x * x + c1 * x + d1;
                if poly.abs() > 1.0e-6 {
                    continue;
                }
                jknt += 1;
                if jknt <= 1 {
                    xvalid = x;
                }
                if x > xvalid {
                    continue;
                }
                xvalid = x;
            }
            if jknt > 0 {
                vdsat = xvalid * xvalid - phi_min_vbs;
                // vdsat = x^2 - phi_min_vbs with P(x) = x^4 + a1 x^3 + b1 x^2 + c1 x + d1 = 0: the exact derivatives of
                // the root (implicit function), for gds and gmbs. ngspice differentiates another function (its
                // `dfunds` form, which takes the mobility as fixed and uses gamasd where the quartic has gamasd / eta),
                // so its d vdsat / d vbs is not the derivative of its own vdsat (OR1-3).
                let x = xvalid;
                let dpdx = 4.0 * x * x * x + 3.0 * a1 * x * x + 2.0 * b1 * x + c1;
                if dpdx != 0.0 {
                    // the root's change for changes of (v1, v2, xv, gammad, sarg3)
                    let droot = |dv1: f64, dv2: f64, dxv: f64, dgam: f64, ds3: f64| {
                        let da1 = dgam / 0.75;
                        let db1 = -2.0 * (dv1 + dxv);
                        let dc1 = -2.0 * (dgam * xv + gammad * dxv);
                        let dd1 = 2.0 * dv1 * (v2 + xv) + 2.0 * v1 * (dv2 + dxv) - 2.0 * v2 * dv2 - 4.0 / 3.0 * (dgam * sarg3 + gammad * ds3);
                        -(x * x * x * da1 + x * x * db1 + x * dc1 + dd1) / dpdx
                    };
                    let dxv_d = -xv * dudvds / ufact;
                    let dxv_b = -xv * dudvbs / ufact;
                    dsdvds = 2.0 * x * droot(0.0, 0.0, dxv_d, dgdvds / eta, 0.0);
                    dsdvx = 2.0 * x * droot(1.0 / eta, 0.0, -xv * dudvgs / ufact, 0.0, 0.0);
                    dsdvb_q = Some(2.0 * x * droot(factor / eta - 1.0, -1.0, dxv_b, dgdvbs / eta, 3.0 * sarg1 * sarg1 * dsrgdb) + 1.0);
                }
            }
            // Below the threshold (vbin < vgs < von, no `nfs`) the quartic's only positive root is the continuation of the
            // saturation root through zero: vdsat < 0, a "saturation point" below the source potential. There is no
            // inversion charge anywhere in the channel there (q(0) = (vgs - von) / eta < 0 and q falls with the channel
            // voltage), so the current is zero. ngspice's mos2load.c keeps the negative vdsat and the formulas below turn
            // it into a falling channel current (3 mA at vgs = 0.69 V for a threshold of 1.04 V; an NMOS with VTO 0.72 V
            // conducting 47 uA at vgs = 0). That is wrong and BetterSPICE deliberately differs: vdsat is held at zero
            // (what ngspice itself does without vmax) and the vdsat derivatives with it. See docs/DEVICES.md (MOSFET
            // level 2).
            if vdsat < 0.0 {
                vdsat = 0.0;
                vdsat_clamped = true;
                dsdvds = 0.0;
                dsdvx = 0.0;
            }
        }
        // effective channel length
        let (mut bsarg, mut dbsrdb, mut bodys, mut gdbdvs) = (0.0, 0.0, 0.0, 0.0);
        let (mut dldvgs, mut dldvds, mut dldvbs);
        // d clfact / d vds and d vbs, exact (for gds and gmbs; gm keeps ngspice's dldvgs): clfact = 1 - xlamda vds,
        // with xlamda vds a function of vds - vdsat and, with VMAX, of the mobility (OR1-3)
        let (mut dcl_d, mut dcl_b, mut dcl_s) = (0.0, 0.0, 0.0);
        // d clfact / d vgs, exact (for gm, FX4): through vdsat (dsdvx) and, with VMAX, through the mobility
        let mut dcl_g = 0.0;
        let mut skip610 = true;
        if lvds != 0.0 {
            gammad = gamasd;
            if (lvbs - vdsat) <= 0.0 {
                bsarg = (vdsat + phi_min_vbs).sqrt();
                dbsrdb = -0.5 / bsarg;
            } else {
                sphi = tphi.sqrt();
                sphi3 = tphi * sphi;
                bsarg = sphi / (1.0 + 0.5 * (lvbs - vdsat) / tphi);
                dbsrdb = -0.5 * bsarg * bsarg / sphi3;
            }
            bodys = bsarg * bsarg * bsarg - sarg3;
            gdbdvs = 2.0 * gammad * (bsarg * bsarg * dbsrdb - sarg1 * sarg1 * dsrgdb);
            let mut dldsat = 0.0;
            if vmax <= 0.0 {
                if !(nsub == 0.0 || xlamda > 0.0) {
                    let argv = (lvds - vdsat) / 4.0;
                    let sargv = (1.0 + argv * argv).sqrt();
                    let arg1 = (argv + sargv).sqrt();
                    let xlfact = xd / (leff * lvds);
                    xlamda = xlfact * arg1;
                    dldsat = lvds * xlamda / (8.0 * sargv);
                    skip610 = false;
                    dcl_d = -dldsat * (1.0 - dsdvds);
                    dcl_b = dldsat * dsdvbs;
                    dcl_s = dldsat;
                    dcl_g = dldsat * dsdvx;
                }
            } else {
                let argv = (vgsx - vbin) / eta - vdsat;
                let xdv = xd / self.neff.sqrt();
                let xlv = vmax * xdv / (2.0 * ueff);
                let vqchan = argv - gammad * bsarg;
                let dqdsat = -1.0 + gammad * dbsrdb;
                let vl = vmax * leff;
                let dfunds = vl * dqdsat - ueff * vqchan;
                let dfundg = (vl - ueff * vdsat) / eta;
                let dfundb = -vl * (1.0 + dqdsat - factor / eta) + ueff * (gdbdvs - dgdvbs * bodys / 1.5) / eta;
                dsdvgs = -dfundg / dfunds;
                dsdvbs = -dfundb / dfunds;
                // gmbs: the exact derivative of the quartic's root (gm keeps ngspice's dsdvgs)
                let mut dsdvbs_x = dsdvb_q.unwrap_or(dsdvbs_nv);
                if vdsat_clamped {
                    dsdvgs = 0.0;
                    dsdvbs = 0.0;
                    dsdvbs_x = 0.0;
                }
                if !(nsub == 0.0 || xlamda > 0.0) {
                    let argv = (lvds - vdsat).max(0.0);
                    let xls = (xlv * xlv + argv).sqrt();
                    dldsat = xdv / (2.0 * xls);
                    let xlfact = xdv / (leff * lvds);
                    xlamda = xlfact * (xls - xlv);
                    dldsat /= leff;
                    skip610 = false;
                    // xlamda vds = xdv / leff (xls - xlv): through vds - vdsat (zero below vdsat, where it is clamped)
                    // and through xlv = vmax xdv / (2 ueff)
                    let kd = if lvds - vdsat > 0.0 { dldsat } else { 0.0 };
                    let kx = xdv / leff * (xlv / xls - 1.0);
                    dcl_d = -(kd * (1.0 - dsdvds) - kx * xlv * dudvds / ufact);
                    dcl_b = -(-kd * dsdvbs_x - kx * xlv * dudvbs / ufact);
                    dcl_s = kd;
                    dcl_g = kd * dsdvx + kx * xlv * dudvgs / ufact;
                }
                dsdvbs = dsdvbs_x;
            }
            if !skip610 {
                dldvgs = dldsat * dsdvgs;
                dldvds = -xlamda + dldsat;
                dldvbs = dldsat * dsdvbs;
            } else {
                dldvgs = 0.0;
                dldvds = 0.0;
                dldvbs = 0.0;
            }
        } else {
            dldvgs = 0.0;
            dldvds = 0.0;
            dldvbs = 0.0;
        }
        // channel shortening at punch-through
        let mut xwb = xd * sbiarg;
        let xld = leff - xwb;
        let mut clfact = 1.0 - xlamda * lvds;
        dldvds = -xlamda - dldvds;
        if skip610 {
            dcl_d = -xlamda;
            dcl_b = 0.0;
            dcl_s = 0.0;
            dcl_g = 0.0;
        }
        let mut xleff = leff * clfact;
        let deltal = xlamda * lvds * leff;
        if nsub == 0.0 {
            xwb = 0.25e-6;
        }
        if xleff < xwb {
            xleff = xwb / (1.0 + (deltal - xld) / xwb);
            clfact = xleff / leff;
            let dfact = xleff * xleff / (xwb * xwb);
            dldvgs *= dfact;
            dldvds *= dfact;
            dldvbs *= dfact;
            dcl_d *= dfact;
            dcl_b *= dfact;
            dcl_s *= dfact;
            dcl_g *= dfact;
        }
        // ngspice's gm uses dldvgs (dldsat dsdvgs: its `dfund` d vdsat / d vgs, and the channel-length term applied
        // below vdsat where the clamped xlamda does not move); BetterSPICE's gm uses dcl_g (FX4)
        let _ = dldvgs;
        let beta1 = beta_inst * ufact / clfact;
        gammad = gamasd;
        dgdvbs = dgddvb;
        let off = |gds: f64| Ids { gds, von, vdsat, ..Ids::default() };
        // The gamma terms of gds and of the vdsat terms are gammad (3 b^2 db/dV) / 3 = gammad b^2 db/dV for b = barg
        // (V = vds) or bsarg (V = vdsat). With b = sqrt(phi - vbs + V) that is gammad b, which ngspice writes
        // everywhere; on the linearised branch of a forward-biased bulk (b = sqrt(phi) / (1 + (vbs - V) / (2 phi)))
        // it is -2 gammad b^2 db/dvbs instead (OR1-3; gm keeps ngspice's form).
        let gb_barg = if (lvbs - lvds) <= 0.0 { gammad * barg } else { -2.0 * gammad * barg * barg * dbrgdb };
        let gb_bsarg = if (lvbs - vdsat) <= 0.0 { gammad * bsarg } else { -2.0 * gammad * bsarg * bsarg * dbsrdb };
        if lvds <= 1.0e-10 {
            if lvgs <= von {
                if nfs == 0.0 || oxide_cap == 0.0 {
                    return off(0.0);
                }
                return off(beta1 * (von - vbin - gammad * sarg1) * (argg * (lvgs - von)).cr_exp());
            }
            return off(beta1 * (lvgs - vbin - gammad * sarg1));
        }
        let strong = if nfs != 0.0 && oxide_cap != 0.0 { lvgs > von } else { lvgs > vbin };
        if !strong && !(nfs != 0.0 && oxide_cap != 0.0) {
            // "goto doneval" with cdrain etc. unset: ngspice keeps the zero-initialised values
            return Ids { von, vdsat, ..Ids::default() };
        }
        if !strong {
            // subthreshold
            if vdsat <= 0.0 {
                if lvgs > vth {
                    return Ids { von, vdsat, ..Ids::default() };
                }
                return off(0.0);
            }
            let vdson = vdsat.min(lvds);
            if lvds > vdsat {
                barg = bsarg;
                dbrgdb = dbsrdb;
                body = bodys;
                gdbdv = gdbdvs;
            }
            let _ = dbrgdb;
            let cdson = beta1 * ((von - vbin - eta * vdson * 0.5) * vdson - gammad * body / 1.5);
            let didvds = beta1 * (von - vbin - eta * vdson - gammad * barg);
            let didvds_x = beta1 * (von - vbin - eta * vdson - if lvds > vdsat { gb_bsarg } else { gb_barg });
            let mut gdson = -cdson * dldvds / clfact - beta1 * dgdvds * body / 1.5;
            if lvds < vdsat {
                gdson += didvds;
            }
            let mut gbson = -cdson * dldvbs / clfact + beta1 * (dodvbs * vdson + factor * vdson - dgdvbs * body / 1.5 - gdbdv);
            if lvds > vdsat {
                gbson += didvds * dsdvbs;
            }
            let expg = (argg * (lvgs - von)).cr_exp();
            let cdrain = cdson * expg;
            let gmw = cdrain * argg;
            // gm, exact (FX4): vgsx = von here, so cdson (vdsat, the channel length, the mobility with udenom <= 0) does
            // not move with vgs and gm is the exponential's alone; ngspice adds a vdsat term (didvds dsdvgs expg)
            let _ = (didvds, dsdvgs);
            let gm = gmw;
            let tmp = gmw * (lvgs - von) / xn;
            let _ = (gdson, gbson);
            // gds and gmbs, exact (OR1-3): the current is cdson (vgsx = von) exp((vgs - von) / (vt xn)), and cdson moves
            // with von (explicitly, through vdsat and through the channel length) besides its own vds and vbs terms.
            // ngspice's `- gm dodvds` takes gm's vdsat term with the wrong sign and leaves out vdson dodvds.
            let sat = lvds > vdsat;
            let dcdvon = beta1 * vdson + if sat { didvds_x * dsdvx } else { 0.0 } - cdson * dcl_s * dsdvx / clfact;
            let gdson_x = -cdson * dcl_d / clfact - beta1 * dgdvds * body / 1.5 + if sat { didvds_x * dsdvds } else { didvds_x };
            let gbson_x = -cdson * dcl_b / clfact + beta1 * (factor * vdson - dgdvbs * body / 1.5 - gdbdv) + if sat { didvds_x * dsdvbs } else { 0.0 };
            let gds = (gdson_x + dcdvon * dodvds) * expg - gmw * dodvds - tmp * dxndvd;
            let gmbs = (gbson_x + dcdvon * dodvbs) * expg - gmw * dodvbs - tmp * dxndvb;
            return Ids { cdrain, gm, gds, gmbs, von, vdsat };
        }
        let (cdrain, gm, gds, gmbs);
        if lvds <= vdsat {
            cdrain = beta1 * ((lvgs - vbin - eta * lvds / 2.0) * lvds - gammad * body / 1.5);
            gm = cdrain * (dudvgs / ufact - dcl_g / clfact) + beta1 * lvds;
            gds = cdrain * (dudvds / ufact - dcl_d / clfact) + beta1 * (lvgs - vbin - eta * lvds - gb_barg - dgdvds * body / 1.5);
            gmbs = cdrain * (dudvbs / ufact - dcl_b / clfact) - beta1 * (gdbdv + dgdvbs * body / 1.5 - factor * lvds);
        } else {
            cdrain = beta1 * ((lvgs - vbin - eta * vdsat / 2.0) * vdsat - gammad * bodys / 1.5);
            // d cdrain / d vdsat = beta1 (vgs - vbin - eta vdsat - gammad bsarg): the vdsat terms of gm, gds and gmbs
            let didvs = beta1 * (lvgs - vbin - eta * vdsat - gb_bsarg);
            // gm, exact (FX4): d vdsat / d vgs of the vdsat actually used (dsdvx: the quartic's root with VMAX, zero
            // where vdsat is held at 0) and d clfact / d vgs (dcl_g); ngspice uses dsdvgs (`dfund`) and dldvgs
            gm = cdrain * (dudvgs / ufact - dcl_g / clfact) + beta1 * vdsat + didvs * dsdvx;
            gds = cdrain * (dudvds / ufact - dcl_d / clfact) - beta1 * dgdvds * bodys / 1.5 + didvs * dsdvds;
            gmbs = cdrain * (dudvbs / ufact - dcl_b / clfact) - beta1 * (gdbdvs + dgdvbs * bodys / 1.5 - factor * vdsat) + didvs * dsdvbs;
        }
        Ids { cdrain, gm, gds, gmbs, von, vdsat }
    }

    /// ngspice mos3load.c (moseq3).
    fn ids3(&self, t: &MosT, lvgs: f64, lvds: f64, lvbs: f64) -> Ids {
        let coeff0 = 0.0631353e0;
        let coeff1 = 0.8013292e0;
        let coeff2 = -0.01110777e0;
        let vt = t.vt;
        let leff = t.leff;
        let weff = t.weff;
        let oxide_cap = t.oxcap;
        let mut beta = t.beta;
        let mut vdsat = 0.0;
        let oneoverxl = 1.0 / leff;
        let eta = self.eta * 8.15e-22 / (t.cox * leff * leff * leff);
        let (phibs, sqphbs, dsqdvb);
        if lvbs <= 0.0 {
            phibs = t.tphi - lvbs;
            sqphbs = phibs.sqrt();
            dsqdvb = -0.5 / sqphbs;
        } else {
            let sqphis = t.tphi.sqrt();
            let sqphs3 = t.tphi * sqphis;
            sqphbs = sqphis / (1.0 + lvbs / (t.tphi + t.tphi));
            phibs = sqphbs * sqphbs;
            dsqdvb = -phibs / (sqphs3 + sqphs3);
        }
        let (fshort, dfsdvb);
        if self.xj != 0.0 && t.coeff_dep != 0.0 {
            let wps = t.coeff_dep * sqphbs;
            let oneoverxj = 1.0 / self.xj;
            let xjonxl = self.xj * oneoverxl;
            let djonxj = self.ld * oneoverxj;
            let wponxj = wps * oneoverxj;
            let wconxj = coeff0 + coeff1 * wponxj + coeff2 * wponxj * wponxj;
            let arga = wconxj + djonxj;
            let argc = wponxj / (1.0 + wponxj);
            let argb = (1.0 - argc * argc).sqrt();
            fshort = 1.0 - xjonxl * (arga * argb - djonxj);
            let dwpdvb = t.coeff_dep * dsqdvb;
            let dadvb = (coeff1 + coeff2 * (wponxj + wponxj)) * dwpdvb * oneoverxj;
            let dbdvb = -argc * argc * (1.0 - argc) * dwpdvb / (argb * wps);
            dfsdvb = -xjonxl * (dadvb * argb + arga * dbdvb);
        } else {
            fshort = 1.0;
            dfsdvb = 0.0;
        }
        let gamma = t.gamma;
        let narrow = t.narrow3;
        let gammas = gamma * fshort;
        let fbodys = 0.5 * gammas / (sqphbs + sqphbs);
        let fbody = fbodys + narrow / weff;
        let onfbdy = 1.0 / (1.0 + fbody);
        let dfbdvb = -fbodys * dsqdvb / sqphbs + fbodys * dfsdvb / fshort;
        let qbonco = gammas * sqphbs + narrow * phibs / weff;
        // d phibs / d vbs is -1 for vbs <= 0; with the bulk forward-biased phibs = sqphbs^2 (ngspice keeps -1 there)
        let dqbdvb = if lvbs <= 0.0 {
            gammas * dsqdvb + gamma * dfsdvb * sqphbs - narrow / weff
        } else {
            gammas * dsqdvb + gamma * dfsdvb * sqphbs + narrow * 2.0 * sqphbs * dsqdvb / weff
        };
        let vbix = t.tvbi * self.ty() - eta * lvds;
        let vth = vbix + qbonco;
        let dvtdvd = -eta;
        let dvtdvb = dqbdvb;
        let mut von = vth;
        let mut xn = 0.0;
        let (mut dxndvb, mut dvodvd, mut dvodvb) = (0.0, 0.0, 0.0);
        if self.nfs != 0.0 {
            let csonco = CHARGE * self.nfs * 1e4 * leff * weff * self.mult / oxide_cap;
            let cdonco = qbonco / (phibs + phibs);
            xn = 1.0 + csonco + cdonco;
            von = vth + vt * xn;
            dxndvb = dqbdvb / (phibs + phibs) - qbonco * dsqdvb / (phibs * sqphbs);
            dvodvd = dvtdvd;
            dvodvb = dvtdvb + vt * dxndvb;
        } else if lvgs <= von {
            return Ids { von, vdsat, ..Ids::default() };
        }
        let vgsx = lvgs.max(von);
        let onfg = 1.0 + self.theta * (vgsx - vth);
        let fgate = 1.0 / onfg;
        let us = t.tuo * 1e-4 * fgate;
        let dfgdvg = -self.theta * fgate * fgate;
        let dfgdvd = -dfgdvg * dvtdvd;
        let dfgdvb = -dfgdvg * dvtdvb;
        vdsat = (vgsx - vth) * onfbdy;
        let (dvsdvg, dvsdvd, dvsdvb);
        let mut onvdsc = 0.0;
        if self.vmax <= 0.0 {
            dvsdvg = onfbdy;
            dvsdvd = -dvsdvg * dvtdvd;
            dvsdvb = -dvsdvg * dvtdvb - vdsat * dfbdvb * onfbdy;
        } else {
            let vdsc = leff * self.vmax / us;
            onvdsc = 1.0 / vdsc;
            let arga = (vgsx - vth) * onfbdy;
            let argb = (arga * arga + vdsc * vdsc).sqrt();
            vdsat = arga + vdsc - argb;
            let dvsdga = (1.0 - arga / argb) * onfbdy;
            dvsdvg = dvsdga - (1.0 - vdsc / argb) * vdsc * dfgdvg * onfg;
            dvsdvd = -dvsdvg * dvtdvd;
            dvsdvb = -dvsdvg * dvtdvb - arga * dvsdga * dfbdvb;
        }
        let vdsx = lvds.min(vdsat);
        if vdsx == 0.0 {
            // line900
            beta *= fgate;
            let mut gds = beta * (vgsx - vth);
            if self.nfs != 0.0 && lvgs < von {
                gds *= ((lvgs - von) / (vt * xn)).cr_exp();
            }
            return Ids { cdrain: 0.0, gm: 0.0, gds, gmbs: 0.0, von, vdsat };
        }
        let cdo = vgsx - vth - 0.5 * (1.0 + fbody) * vdsx;
        let dcodvb = -dvtdvb - 0.5 * dfbdvb * vdsx;
        let cdnorm = cdo * vdsx;
        let mut gm = vdsx;
        let mut gds = if lvds > vdsat { -dvtdvd * vdsx } else { vgsx - vth - (1.0 + fbody + dvtdvd) * vdsx };
        let mut gmbs = dcodvb * vdsx;
        // In saturation vdsx = vdsat(vgs, vds, vbs). Without VMAX cdnorm is stationary there (vdsat is where its
        // derivative is zero); with VMAX vdsat lies below that point and cdnorm and fdrain both change with it. ngspice's
        // mos3load.c leaves this chain out, so its gm, gds and gmbs (and its AC gain) are 6-8 % low in saturation;
        // BetterSPICE adds it (OR1-2). The currents are unchanged.
        let sat_vmax = lvds > vdsat && self.vmax > 0.0;
        if sat_vmax {
            let dcndvx = vgsx - vth - (1.0 + fbody) * vdsx;
            gm += dcndvx * dvsdvg;
            gds += dcndvx * dvsdvd;
            gmbs += dcndvx * dvsdvb;
        }
        let cd1 = beta * cdnorm;
        beta *= fgate;
        let mut cdrain = beta * cdnorm;
        gm = beta * gm + dfgdvg * cd1;
        gds = beta * gds + dfgdvd * cd1;
        gmbs = beta * gmbs + dfgdvb * cd1;
        let mut fdrain = 0.0;
        let (mut dfddvg, mut dfddvd, mut dfddvb) = (0.0, 0.0, 0.0);
        if self.vmax > 0.0 {
            fdrain = 1.0 / (1.0 + vdsx * onvdsc);
            let fd2 = fdrain * fdrain;
            let arga = fd2 * vdsx * onvdsc * onfg;
            dfddvg = -dfgdvg * arga;
            dfddvd = if lvds > vdsat { -dfgdvd * arga } else { -dfgdvd * arga - fd2 * onvdsc };
            dfddvb = -dfgdvb * arga;
            if sat_vmax {
                // fdrain = 1 / (1 + vdsat / vdsc): its dependence through vdsat
                let fdvx = fd2 * onvdsc;
                dfddvg -= fdvx * dvsdvg;
                dfddvd -= fdvx * dvsdvd;
                dfddvb -= fdvx * dvsdvb;
            }
            gm = fdrain * gm + dfddvg * cdrain;
            gds = fdrain * gds + dfddvd * cdrain;
            gmbs = fdrain * gmbs + dfddvb * cdrain;
            cdrain *= fdrain;
        }
        // channel length modulation
        let alpha = t.alpha;
        let kappa = self.kappa;
        // delxl, then its derivatives: dldvd (vds, at fixed vdsat and emax), ddldvg / ddldvd / ddldvb (through emax),
        // dldsat (through vdsat). ngspice's mos3load.c stores -dldvd for the vdsat term in every case and multiplies
        // the emax term of vds by dvsdvd as well; the exact partial derivatives are used here (OR1-2).
        let mut clm: Option<(f64, f64, f64, f64, f64, f64)> = None;
        if lvds <= vdsat {
            if !(self.vmax > 0.0 || alpha == 0.0) {
                let mut arga = lvds / vdsat;
                let mut delxl = (kappa * alpha * vdsat / 8.0).sqrt();
                let dldvd = 4.0 * delxl * arga * arga * arga / vdsat;
                arga *= arga;
                arga *= arga;
                delxl *= arga;
                // delxl = sqrt(kappa alpha vdsat / 8) (vds / vdsat)^4: d / d vdsat = -3.5 delxl / vdsat
                clm = Some((delxl, dldvd, 0.0, 0.0, 0.0, -3.5 * delxl / vdsat));
            }
        } else if self.vmax <= 0.0 {
            // line510
            let delxl = (kappa * alpha * (lvds - vdsat + vdsat / 8.0)).sqrt();
            let dldvd = 0.5 * delxl / (lvds - vdsat + vdsat / 8.0);
            // the argument is vds - 7/8 vdsat
            clm = Some((delxl, dldvd, 0.0, 0.0, 0.0, -0.875 * dldvd));
        } else if alpha != 0.0 {
            let cdsat = cdrain;
            let gdsat = (cdsat * (1.0 - fdrain) * onvdsc).max(1.0e-12);
            let gdoncd = gdsat / cdsat;
            let gdonfd = gdsat / (1.0 - fdrain);
            let gdonfg = gdsat * onfg;
            let dgdvg = gdoncd * gm - gdonfd * dfddvg + gdonfg * dfgdvg;
            let dgdvd = gdoncd * gds - gdonfd * dfddvd + gdonfg * dfgdvd;
            let dgdvb = gdoncd * gmbs - gdonfd * dfddvb + gdonfg * dfgdvb;
            let emax = kappa * cdsat * oneoverxl / gdsat;
            let emoncd = emax / cdsat;
            let emongd = emax / gdsat;
            let demdvg = emoncd * gm - emongd * dgdvg;
            let demdvd = emoncd * gds - emongd * dgdvd;
            let demdvb = emoncd * gmbs - emongd * dgdvb;
            let arga = 0.5 * emax * alpha;
            let argc = kappa * alpha;
            let argb = (arga * arga + argc * (lvds - vdsat)).sqrt();
            let delxl = argb - arga;
            let (dldvd, dldem) = if argb != 0.0 { (argc / (argb + argb), 0.5 * (arga / argb - 1.0) * alpha) } else { (0.0, 0.0) };
            clm = Some((delxl, dldvd, dldem * demdvg, dldem * demdvd, dldem * demdvb, -dldvd));
        }
        if let Some((mut delxl, mut dldvd, mut ddldvg, mut ddldvd, mut ddldvb, mut dldsat)) = clm {
            // line520: punch-through approximation
            if delxl > 0.5 * leff {
                delxl = leff - (leff * leff / (4.0 * delxl));
                let arga = 4.0 * (leff - delxl) * (leff - delxl) / (leff * leff);
                ddldvg *= arga;
                ddldvd *= arga;
                ddldvb *= arga;
                dldvd *= arga;
                dldsat *= arga;
            }
            let dlonxl = delxl * oneoverxl;
            let xlfact = 1.0 / (1.0 - dlonxl);
            cdrain *= xlfact;
            let diddl = cdrain / (leff - delxl);
            let gds0 = diddl * dldsat;
            gm = gm * xlfact + diddl * ddldvg + gds0 * dvsdvg;
            gmbs = gmbs * xlfact + diddl * ddldvb + gds0 * dvsdvb;
            gds = gds * xlfact + diddl * (dldvd + ddldvd) + gds0 * dvsdvd;
        }
        // line700: weak inversion
        if lvgs < von {
            let onxn = 1.0 / xn;
            let ondvt = onxn / vt;
            let wfact = ((lvgs - von) * ondvt).cr_exp();
            cdrain *= wfact;
            let gms = gm * wfact;
            let gmw = cdrain * ondvt;
            // vgsx = von here does not depend on vgs, so neither does the channel-length term: ngspice's mos3load.c
            // adds gds0 dvsdvg wfact to gm in saturation, which is not part of the derivative (OR1-2)
            gm = gmw;
            gds = gds * wfact + (gms - gmw) * dvodvd;
            gmbs = gmbs * wfact + (gms - gmw) * dvodvb - gmw * (lvgs - von) * onxn * dxndvb;
        }
        Ids { cdrain, gm, gds, gmbs, von, vdsat }
    }

    fn ids(&self, t: &MosT, lvgs: f64, lvds: f64, lvbs: f64) -> Ids {
        match self.level {
            2 => self.ids2(t, lvgs, lvds, lvbs),
            3 => self.ids3(t, lvgs, lvds, lvbs),
            _ => self.ids1(t, lvgs, lvds, lvbs),
        }
    }
}

/// ngspice devsup.c `DEVqmeyer`: half of the non-constant Meyer capacitances.
fn qmeyer(vgs: f64, vgd: f64, von: f64, vdsat: f64, phi: f64, cox: f64) -> (f64, f64, f64) {
    const MAGIC_VDS: f64 = 0.025;
    let vgst = vgs - von;
    let vdsat = vdsat.max(MAGIC_VDS);
    let (capgs, capgd, capgb);
    if vgst <= -phi {
        capgb = cox / 2.0;
        capgs = 0.0;
        capgd = 0.0;
    } else if vgst <= -phi / 2.0 {
        capgb = -vgst * cox / (2.0 * phi);
        capgs = 0.0;
        capgd = 0.0;
    } else if vgst <= 0.0 {
        capgb = -vgst * cox / (2.0 * phi);
        let cgs = vgst * cox / (1.5 * phi) + cox / 3.0;
        let vds = vgs - vgd;
        if vds >= vdsat {
            capgd = 0.0;
            capgs = cgs;
        } else {
            let vddif = 2.0 * vdsat - vds;
            let vddif1 = vdsat - vds;
            let vddif2 = vddif * vddif;
            capgd = cgs * (1.0 - vdsat * vdsat / vddif2);
            capgs = cgs * (1.0 - vddif1 * vddif1 / vddif2);
        }
    } else {
        let vds = vgs - vgd;
        if vdsat <= vds {
            capgs = cox / 3.0;
            capgd = 0.0;
            capgb = 0.0;
        } else {
            let vddif = 2.0 * vdsat - vds;
            let vddif1 = vdsat - vds;
            let vddif2 = vddif * vddif;
            capgd = cox * (1.0 - vdsat * vdsat / vddif2) / 3.0;
            capgs = cox * (1.0 - vddif1 * vddif1 / vddif2) / 3.0;
            capgb = 0.0;
        }
    }
    (capgs, capgd, capgb)
}

/// Bulk junction depletion charge / capacitance (mosXload.c).
fn bulk_charge(v: f64, cz: f64, czsw: f64, t: &MosT, mj: f64, mjsw: f64, f2: f64, f3: f64, f4: f64) -> (f64, f64) {
    if cz == 0.0 && czsw == 0.0 {
        return (0.0, 0.0);
    }
    if v < t.tdepcap {
        let arg = 1.0 - v / t.tbulkpot;
        let sarg = if mj == 0.5 { 1.0 / arg.sqrt() } else { (-mj * arg.cr_ln()).cr_exp() };
        let sargsw = if mjsw == 0.5 { 1.0 / arg.sqrt() } else { (-mjsw * arg.cr_ln()).cr_exp() };
        (t.tbulkpot * (cz * (1.0 - arg * sarg) / (1.0 - mj) + czsw * (1.0 - arg * sargsw) / (1.0 - mjsw)), cz * sarg + czsw * sargsw)
    } else {
        (f4 + v * (f2 + v * (f3 / 2.0)), f2 + f3 * v)
    }
}

/// Terminal indices for the stamp table: d g s b d' s'.
const TD: usize = 0;
const TG: usize = 1;
const TS: usize = 2;
const TB: usize = 3;
const TDP: usize = 4;
const TSP: usize = 5;
/// (row, column) terminals of every matrix entry ngspice's MOS load touches.
const STAMPS: [(usize, usize); 22] = [
    (TD, TD),
    (TG, TG),
    (TS, TS),
    (TB, TB),
    (TDP, TDP),
    (TSP, TSP),
    (TD, TDP),
    (TG, TB),
    (TG, TDP),
    (TG, TSP),
    (TS, TSP),
    (TB, TG),
    (TB, TDP),
    (TB, TSP),
    (TDP, TD),
    (TDP, TG),
    (TDP, TB),
    (TDP, TSP),
    (TSP, TG),
    (TSP, TS),
    (TSP, TB),
    (TSP, TDP),
];

pub struct Mos {
    /// d, g, s, b, d', s'
    n: [usize; 6],
    pub md: MosModel,
    t: MosT,
    h: [usize; 22],
    st: [usize; 5], // qgs qgd qgb qbd qbs
    body: Option<Diode>,
    c_gs: Cap2,
    c_gd: Cap2,
    /// the gate pin (`n[1]` is the node behind `rg`) and the resistor between them
    gate: usize,
    r_g: G2,
    // last load (ngspice state0)
    vgs: f64,
    vds: f64,
    vbs: f64,
    von: f64,
    cd: f64,
    gm: f64,
    gds: f64,
    gmbs: f64,
    gbd: f64,
    gbs: f64,
    cbd: f64,
    cbs: f64,
    mode: f64,
    cap: [f64; 3],
    // last accepted point (ngspice state1) for the Meyer charges
    vgs1: f64,
    vds1: f64,
    vbs1: f64,
    cap1: [f64; 3],
    // stamps of the last load, for terminal currents
    sv: [f64; 22],
    rhs: [f64; 6],
    /// noise parameters KF, AF, NLEV, GDSNOI (noise analysis, see `noise_gens` at the end of this file)
    nz: [f64; 4],
}

impl Mos {
    pub fn new(p: &Part) -> Mos {
        let md = MosModel::from_part(p);
        let t = md.temp_update();
        let d = p.nets[0];
        let s = p.nets[2];
        let b = if p.nets.len() >= 4 { p.nets[3] } else { s };
        let body = if md.body {
            let dm = DiodeModel::simple(1e-12, 1.0);
            // nmos: anode = source, cathode = drain; pmos reversed
            Some(if md.pmos { Diode::with_model(d, s, dm, false) } else { Diode::with_model(s, d, dm, false) })
        } else {
            None
        };
        let von = md.ty() * t.tvto;
        Mos {
            n: [d, p.nets[1], s, b, d, s],
            md,
            t,
            h: [0; 22],
            st: [0; 5],
            body,
            c_gs: Cap2::default(),
            c_gd: Cap2::default(),
            gate: p.nets[1],
            r_g: G2::default(),
            vgs: 0.0,
            vds: 0.0,
            vbs: 0.0,
            von,
            cd: 0.0,
            gm: 0.0,
            gds: 0.0,
            gmbs: 0.0,
            gbd: 0.0,
            gbs: 0.0,
            cbd: 0.0,
            cbs: 0.0,
            mode: 1.0,
            cap: [0.0; 3],
            vgs1: 0.0,
            vds1: 0.0,
            vbs1: 0.0,
            cap1: [0.0; 3],
            sv: [0.0; 22],
            rhs: [0.0; 6],
            nz: crate::noise::mos_noise_params(p),
        }
    }

    pub(crate) fn set_nodes(&mut self, n: [usize; 4]) {
        self.n = [n[0], n[1], n[2], n[3], n[0], n[2]];
        self.gate = n[1];
    }

    /// Terminal voltages (vgs, vds, vbs) in n-type convention at the internal nodes.
    fn volts(&self, x: &[f64]) -> (f64, f64, f64) {
        let [_, g, _, b, dp, sp] = self.n;
        let t = self.md.ty();
        (t * (x[g] - x[sp]), t * (x[dp] - x[sp]), t * (x[b] - x[sp]))
    }

    fn junction(v: f64, isat: f64, vt: f64, gmin: f64) -> (f64, f64) {
        if v <= -3.0 * vt {
            (gmin * v - isat, gmin)
        } else {
            let e = exp_c(v / vt);
            (isat * (e - 1.0) + gmin * v, isat * e / vt + gmin)
        }
    }
}

impl Mos {
    /// The channel (drain terminal) current into the drain at the solution `x`, from the last load's linearisation: without
    /// the external gate capacitances and the body diode (the IGBT tail follows this current).
    pub fn drain_current(&self, x: &[f64]) -> f64 {
        let mut it = [0.0; 6];
        for (k, &(r, c)) in STAMPS.iter().enumerate() {
            it[r] += self.sv[k] * x[self.n[c]];
        }
        for k in 0..6 {
            it[k] -= self.rhs[k];
        }
        let [d, _, _, _, dp, _] = self.n;
        it[TD] + if dp == d { it[TDP] } else { 0.0 }
    }
}

impl Device for Mos {
    fn setup(&mut self, s: &mut Setup) {
        let [d, _, sn, _, _, _] = self.n;
        // ngspice mosXset.c: internal nodes only with a series resistance
        let dp = if self.t.gdr != 0.0 { s.internal("drain'") } else { d };
        let sp = if self.t.gsr != 0.0 { s.internal("source'") } else { sn };
        self.n[4] = dp;
        self.n[5] = sp;
        let g = if self.md.rg > 0.0 { s.internal("gate'") } else { self.gate };
        self.n[1] = g;
        if self.md.rg > 0.0 {
            self.r_g = G2::new(s, self.gate, g);
        }
        for (k, &(r, c)) in STAMPS.iter().enumerate() {
            self.h[k] = s.entry(self.n[r], self.n[c]);
        }
        for k in 0..5 {
            self.st[k] = s.state_charge();
        }
        if let Some(bd) = self.body.as_mut() {
            bd.setup(s);
        }
        if self.md.cgs_ext > 0.0 {
            self.c_gs = Cap2::new(s, g, sn);
        }
        if self.md.cgd_ext > 0.0 || self.md.cgd_curve.is_some() {
            self.c_gd = Cap2::new(s, g, d);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let ty = self.md.ty();
        let t = &self.t;
        let vt = t.vt;
        let (mut vgs, mut vds, mut vbs);
        if cx.init {
            vbs = -1.0;
            vgs = ty * t.tvto;
            vds = 0.0;
        } else {
            let v = self.volts(cx.x);
            vgs = v.0;
            vds = v.1;
            vbs = v.2;
            if cx.pred {
                self.vgs = vgs;
                self.vds = vds;
                self.vbs = vbs;
            }
            let mut vgd = vgs - vds;
            let vgdo = self.vgs - self.vds;
            let von = self.von * ty;
            if self.vds >= 0.0 {
                vgs = fetlim(vgs, self.vgs, von);
                vds = vgs - vgd;
                vds = limvds(vds, self.vds);
                vgd = vgs - vds;
            } else {
                vgd = fetlim(vgd, vgdo, von);
                vds = vgs - vgd;
                vds = -limvds(-vds, -self.vds);
                vgs = vgd + vds;
            }
            let _ = vgd;
            if vds >= 0.0 {
                let (v, l) = pnjlim(vbs, self.vbs, vt, t.vcrit_s);
                vbs = v;
                cx.noncon |= l;
            } else {
                let vbd0 = self.vbs - self.vds;
                let (v, l) = pnjlim(vbs - vds, vbd0, vt, t.vcrit_d);
                vbs = v + vds;
                cx.noncon |= l;
            }
        }
        let vbd = vbs - vds;
        let vgd = vgs - vds;
        let vgb = vgs - vbs;
        let (mut cbs, mut gbs) = Mos::junction(vbs, t.ssat, vt, cx.gmin);
        let (mut cbd, mut gbd) = Mos::junction(vbd, t.dsat, vt, cx.gmin);
        let mode = if vds >= 0.0 { 1.0 } else { -1.0 };
        let r = if mode > 0.0 { self.md.ids(t, vgs, vds, vbs) } else { self.md.ids(t, vgd, -vds, vbd) };
        let (cdrain, gm, gds, gmbs) = (r.cdrain, r.gm, r.gds, r.gmbs);
        let von = r.von;
        let mut cd = mode * cdrain - cbd;
        // bulk junction charges (integrated in transient only)
        let (qbd, capbd) = bulk_charge(vbd, t.czbd, t.czbdsw, t, self.md.mj, self.md.mjsw, t.f2d, t.f3d, t.f4d);
        let (qbs, capbs) = bulk_charge(vbs, t.czbs, t.czbssw, t, self.md.mj, self.md.mjsw, t.f2s, t.f3s, t.f4s);
        let (cqbd, ag0) = cx.integrate(self.st[3], qbd);
        let (cqbs, _) = cx.integrate(self.st[4], qbs);
        gbd += ag0 * capbd;
        cbd += cqbd;
        cd -= cqbd;
        gbs += ag0 * capbs;
        cbs += cqbs;
        // Meyer gate capacitances
        let (cgs_h, cgd_h, cgb_h) = if mode > 0.0 { qmeyer(vgs, vgd, von, r.vdsat, t.tphi, t.oxcap) } else {
            let (a, b, c) = qmeyer(vgd, vgs, von, r.vdsat, t.tphi, t.oxcap);
            (b, a, c)
        };
        self.cap = [cgs_h, cgd_h, cgb_h];
        let dc = cx.dc();
        let caps = if dc {
            [2.0 * cgs_h + t.cgs_ov, 2.0 * cgd_h + t.cgd_ov, 2.0 * cgb_h + t.cgb_ov]
        } else {
            [cgs_h + self.cap1[0] + t.cgs_ov, cgd_h + self.cap1[1] + t.cgd_ov, cgb_h + self.cap1[2] + t.cgb_ov]
        };
        let vgs1 = self.vgs1;
        let vgd1 = vgs1 - self.vds1;
        let vgb1 = vgs1 - self.vbs1;
        let vs = [vgs, vgd, vgb];
        let vs1 = [vgs1, vgd1, vgb1];
        let mut gc = [0.0; 3];
        let mut ceq = [0.0; 3];
        for k in 0..3 {
            let i = self.st[k];
            let q = if dc { vs[k] * caps[k] } else { (vs[k] - vs1[k]) * caps[k] + cx.st.q_prev(i) };
            let (cq, a0) = cx.integrate(i, q);
            gc[k] = a0 * caps[k];
            ceq[k] = cq - gc[k] * vs[k];
        }
        let [gcgs, gcgd, gcgb] = gc;
        let [ceqgs, ceqgd, ceqgb] = ceq;

        self.vgs = vgs;
        self.vds = vds;
        self.vbs = vbs;
        self.von = ty * von;
        self.mode = mode;
        self.cd = cd;
        self.gm = gm;
        self.gds = gds;
        self.gmbs = gmbs;
        self.gbd = gbd;
        self.gbs = gbs;
        self.cbd = cbd;
        self.cbs = cbs;

        let ceqbs = ty * (cbs - gbs * vbs);
        let ceqbd = ty * (cbd - gbd * vbd);
        let (xnrm, xrev, cdreq) = if mode >= 0.0 {
            (1.0, 0.0, ty * (cdrain - gds * vds - gm * vgs - gmbs * vbs))
        } else {
            (0.0, 1.0, -ty * (cdrain - gds * (-vds) - gm * vgd - gmbs * vbd))
        };
        let mut rhs = [0.0; 6];
        rhs[TG] -= ty * (ceqgs + ceqgb + ceqgd);
        rhs[TB] -= ceqbs + ceqbd - ty * ceqgb;
        rhs[TDP] += ceqbd - cdreq + ty * ceqgd;
        rhs[TSP] += cdreq + ceqbs + ty * ceqgs;
        let gdr = t.gdr;
        let gsr = t.gsr;
        let sv = [
            gdr,
            gcgd + gcgs + gcgb,
            gsr,
            gbd + gbs + gcgb,
            gdr + gds + gbd + xrev * (gm + gmbs) + gcgd,
            gsr + gds + gbs + xnrm * (gm + gmbs) + gcgs,
            -gdr,
            -gcgb,
            -gcgd,
            -gcgs,
            -gsr,
            -gcgb,
            -gbd,
            -gbs,
            -gdr,
            (xnrm - xrev) * gm - gcgd,
            -gbd + (xnrm - xrev) * gmbs,
            -gds - xnrm * (gm + gmbs),
            -(xnrm - xrev) * gm - gcgs,
            -gsr,
            -gbs - (xnrm - xrev) * gmbs,
            -gds - xrev * (gm + gmbs),
        ];
        for k in 0..22 {
            cx.m[self.h[k]] += sv[k];
        }
        for (k, v) in rhs.iter().enumerate() {
            cx.rhs[self.n[k]] += v;
        }
        self.sv = sv;
        self.rhs = rhs;
        if let Some(bd) = self.body.as_mut() {
            bd.load(cx);
        }
        if self.md.cgs_ext > 0.0 {
            self.c_gs.load(cx, self.md.cgs_ext);
        }
        if self.md.cgd_ext > 0.0 {
            self.c_gd.load(cx, self.md.cgd_ext);
        }
        if let Some(c) = self.md.cgd_curve {
            let (v, ty) = (self.c_gd.g.v(cx.x), self.md.ty());
            let (q, cap) = c.charge_and_cap(ty * v);
            let (cq, ag0) = cx.integrate(self.c_gd.st, ty * q);
            if ag0 != 0.0 {
                let geq = ag0 * cap;
                self.c_gd.g.conductance(cx, geq);
                self.c_gd.g.current(cx, cq - geq * v);
            }
        }
        if self.md.rg > 0.0 {
            self.r_g.conductance(cx, 1.0 / self.md.rg);
        }
    }
    fn accept(&mut self, _a: &AcceptCtx) -> bool {
        // the converged point becomes ngspice's state1 for the Meyer charges
        self.vgs1 = self.vgs;
        self.vds1 = self.vds;
        self.vbs1 = self.vbs;
        self.cap1 = self.cap;
        if let Some(bd) = self.body.as_mut() {
            bd.accept(_a);
        }
        false
    }
    fn noise(&self, x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        self.noise_gens(x, out)
    }
    fn converged(&self, x: &[f64]) -> bool {
        // ngspice MOSxconvTest
        let (vgs, vds, vbs) = self.volts(x);
        let vbd = vbs - vds;
        let vgd = vgs - vds;
        let vgdo = self.vgs - self.vds;
        let delvbs = vbs - self.vbs;
        let delvbd = vbd - (self.vbs - self.vds);
        let delvgs = vgs - self.vgs;
        let delvds = vds - self.vds;
        let delvgd = vgd - vgdo;
        let cdhat = if self.mode >= 0.0 {
            self.cd - self.gbd * delvbd + self.gmbs * delvbs + self.gm * delvgs + self.gds * delvds
        } else {
            self.cd - (self.gbd - self.gmbs) * delvbd - self.gm * delvgd + self.gds * delvds
        };
        let cbhat = self.cbs + self.cbd + self.gbd * delvbd + self.gbs * delvbs;
        let (rt, at) = crate::num::conv_tol();
        if (cdhat - self.cd).abs() >= rt * cdhat.abs().max(self.cd.abs()) + at {
            return false;
        }
        let cb = self.cbs + self.cbd;
        if (cbhat - cb).abs() > rt * cbhat.abs().max(cb.abs()) + at {
            return false;
        }
        self.body.as_ref().is_none_or(|b| b.converged(x))
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        // current into each terminal from the last load's linearisation (exact at convergence)
        let mut it = [0.0; 6];
        for (k, &(r, c)) in STAMPS.iter().enumerate() {
            it[r] += self.sv[k] * x[self.n[c]];
        }
        for k in 0..6 {
            it[k] -= self.rhs[k];
        }
        let [d, _, s, _, dp, sp] = self.n;
        let mut id = it[TD] + if dp == d { it[TDP] } else { 0.0 };
        let mut is = it[TS] + if sp == s { it[TSP] } else { 0.0 };
        let mut ig = it[TG];
        let ib = it[TB];
        if self.md.cgs_ext > 0.0 {
            let i = self.c_gs.current(st);
            ig += i;
            is -= i;
        }
        if self.md.cgd_ext > 0.0 || self.md.cgd_curve.is_some() {
            let i = self.c_gd.current(st);
            ig += i;
            id -= i;
        }
        if let Some(bd) = &self.body {
            let mut o = [0.0; 2];
            bd.pin_currents(x, st, &mut o);
            if self.md.pmos {
                id += o[0];
                is += o[1];
            } else {
                is += o[0];
                id += o[1];
            }
        }
        out[0] = id;
        out[1] = ig;
        if out.len() >= 4 {
            out[2] = is;
            out[3] = ib;
        } else {
            out[2] = is + ib;
        }
    }
    fn set_temp(&mut self, tc: f64) -> bool {
        let old = self.md.temp.replace(tc + CTOK);
        let t = self.md.temp_update();
        // `update` rebuilds when a series resistance appears or vanishes with the temperature
        if (t.gdr != 0.0) != (self.t.gdr != 0.0) || (t.gsr != 0.0) != (self.t.gsr != 0.0) {
            self.md.temp = old;
            return false;
        }
        self.t = t;
        true
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let md = MosModel::from_part(p);
        let t = md.temp_update();
        if md.body != self.md.body || (md.cgs_ext > 0.0) != (self.md.cgs_ext > 0.0) || (md.cgd_ext > 0.0) != (self.md.cgd_ext > 0.0) || md.cgd_curve.is_some() != self.md.cgd_curve.is_some() || (md.rg > 0.0) != (self.md.rg > 0.0) || (t.gdr != 0.0) != (self.t.gdr != 0.0) || (t.gsr != 0.0) != (self.t.gsr != 0.0) || md.pmos != self.md.pmos {
            return Ok(false);
        }
        self.md = md;
        self.t = t;
        Ok(true)
    }
    /// The external gate capacitors (cgs, cgd) keep their voltage when edited.
    fn keep_on_update(&self, old: &Part, new: &Part, x: &[f64]) -> Vec<Keep> {
        let ratio = |key: &str| {
            let (o, n) = (old.num(key, 0.0), new.num(key, 0.0));
            (o > 0.0 && n > 0.0 && o != n).then(|| n / o)
        };
        let mut v = Vec::new();
        if self.md.cgs_ext > 0.0 {
            v.extend(ratio("cgs").map(|r| Keep::Scale(self.c_gs.st, r)));
        }
        if self.md.cgd_ext > 0.0 {
            v.extend(ratio("cgd").map(|r| Keep::Scale(self.c_gd.st, r)));
        }
        if let (Some(o), Some(n)) = (super::vdmos::CgdCurve::from_part(old), super::vdmos::CgdCurve::from_part(new)) {
            if o != n {
                let ty = self.md.ty();
                let vgd = ty * self.c_gd.g.v(x);
                v.push(Keep::Shift(self.c_gd.st, ty * (n.charge(vgd) - o.charge(vgd))));
            }
        }
        v
    }
}

// ---- noise analysis (crate::noise): ngspice-47 mos1noi.c / mos2noi.c / mos3noi.c
impl Mos {
    /// RD, RS thermal; channel thermal 4kT (2/3) gm (NLEV 3: 4kT (2/3) beta vgst (1 + a + a^2) / (1 + a) GDSNOI, a = 1 -
    /// vds / vdsat below saturation); flicker between drain' and source' by NLEV (ngspice-47's default 2):
    /// 0: KF |Id|^AF / (f Cox Leff^2), 1: KF |Id|^AF / (f Cox W Leff), 2 and 3: KF gm^2 / (f^AF Cox W Leff), Cox per area
    /// (a 0.1 um oxide when the model gives no TOX, as ngspice); and the body diode's shot noise. Checked against
    /// ngspice-47 point by point (crates/bs-cli/tests/noise_pz_ngspice.rs).
    fn noise_gens(&self, x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        use crate::noise::NoiseSrc;
        let [d, _, s, _, dp, sp] = self.n;
        let t = &self.t;
        let [kf, af, nlev, gdsnoi] = self.nz;
        let temp = t.vt / super::KOQ;
        if d != dp && t.gdr != 0.0 {
            out.push(NoiseSrc::thermal("rd", d, dp, t.gdr, temp));
        }
        if s != sp && t.gsr != 0.0 {
            out.push(NoiseSrc::thermal("rs", s, sp, t.gsr, temp));
        }
        if self.md.rg > 0.0 {
            out.push(NoiseSrc::thermal("rg", self.gate, self.n[1], 1.0 / self.md.rg, temp));
        }
        let (vgs, vds, vbs) = self.volts(x);
        let (vbd, vgd) = (vbs - vds, vgs - vds);
        let (cbd, _) = Mos::junction(vbd, t.dsat, t.vt, 1e-12);
        let (mode, r) = if vds >= 0.0 { (1.0, self.md.ids(t, vgs, vds, vbs)) } else { (-1.0, self.md.ids(t, vgd, -vds, vbd)) };
        let cd = mode * r.cdrain - cbd;
        let g_th = if nlev >= 3.0 {
            let (vg, vd) = if mode > 0.0 { (vgs, vds) } else { (vgd, -vds) };
            let vgst = vg - r.von;
            let a = if r.vdsat > 0.0 && vd < r.vdsat { 1.0 - vd / r.vdsat } else { 0.0 };
            2.0 / 3.0 * t.beta * vgst.max(0.0) * (1.0 + a + a * a) / (1.0 + a) * gdsnoi
        } else {
            2.0 / 3.0 * r.gm.abs()
        };
        out.push(NoiseSrc::thermal("id", dp, sp, g_th, temp));
        let cox = if t.cox != 0.0 { t.cox } else { EPSOX / 1e-7 };
        let leff = self.md.l - 2.0 * self.md.ld;
        let wm = self.md.w * self.md.mult;
        let mut fl = NoiseSrc::flicker("flicker", dp, sp, kf, af, cd);
        if nlev < 0.5 {
            fl.flicker = if leff > 0.0 { fl.flicker / (cox * leff * leff) } else { 0.0 };
        } else if nlev < 1.5 {
            fl.flicker = if leff > 0.0 && wm > 0.0 { fl.flicker / (cox * wm * leff) } else { 0.0 };
        } else {
            fl.flicker = if leff > 0.0 && wm > 0.0 { kf * r.gm * r.gm / (cox * wm * leff) } else { 0.0 };
            fl.fexp = af;
        }
        out.push(fl);
        if let Some(bd) = self.body.as_ref() {
            let k = out.len();
            bd.noise(x, out);
            for g in &mut out[k..] {
                g.name = if g.name == "shot" { "body shot" } else { "body" };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(p: &str) -> (MosModel, MosT) {
        let part = Part { id: "M1".into(), kind: "nmos".into(), variant: None, pins: vec![], nets: vec![1, 2, 0, 3], p: serde_json::from_str(p).unwrap() };
        let md = MosModel::from_part(&part);
        let t = md.temp_update();
        (md, t)
    }

    /// Largest error of (gm, gds, gmbs) against central differences of the drain current over a bias grid, each
    /// relative to |g| + 1e-6 of the largest |g| on the grid (so near-zero conductances do not dominate); with the
    /// bias point where it is largest.
    fn fd_errors(p: &str, vgs: &[f64], vds: &[f64], vbs: &[f64]) -> [(f64, [f64; 3], f64, f64); 3] {
        let (md, t) = model(p);
        let mut pts = Vec::new();
        let mut gmax: f64 = 0.0;
        for &g in vgs {
            for &d in vds {
                for &b in vbs {
                    let o = md.ids(&t, g, d, b);
                    let h = |x: f64| 1e-6 * (1.0 + x.abs());
                    let f = |g: f64, d: f64, b: f64| md.ids(&t, g, d, b).cdrain;
                    let fd = [
                        (f(g + h(g), d, b) - f(g - h(g), d, b)) / (2.0 * h(g)),
                        (f(g, d + h(d), b) - f(g, d - h(d), b)) / (2.0 * h(d)),
                        (f(g, d, b + h(b)) - f(g, d, b - h(b))) / (2.0 * h(b)),
                    ];
                    gmax = gmax.max(o.gm.abs()).max(o.gds.abs()).max(o.gmbs.abs());
                    pts.push(([g, d, b], [o.gm, o.gds, o.gmbs], fd));
                }
            }
        }
        let mut worst = [(0.0, [0.0; 3], 0.0, 0.0); 3];
        for (x, an, fd) in pts {
            for k in 0..3 {
                let e = (an[k] - fd[k]).abs() / (an[k].abs().max(fd[k].abs()) + 1e-6 * gmax);
                if e > worst[k].0 {
                    worst[k] = (e, x, an[k], fd[k]);
                }
            }
        }
        worst
    }

    const L3: &str = r#"{"level":3,"theta":0.1,"eta":0.05,"kappa":0.2,"delta":0.5,"vto":0.7,"kp":5e-5,"gamma":0.5,"phi":0.7,"tox":2e-8,"w":10e-6,"l":1e-6,"nsub":1e16,"uo":600,"vmax":5e4,"xj":0.3e-6,"nfs":1e11}"#;

    fn grid(a: f64, b: f64, n: usize) -> Vec<f64> {
        // offset so that no point lands on a region boundary by accident
        (0..n).map(|i| a + (b - a) * (i as f64 + 0.37) / n as f64).collect()
    }

    /// OR1-2: level 3 gm, gds and gmbs are the derivatives of the drain current (central differences), with VMAX
    /// (saturation through vdsat, the velocity-saturated channel-length modulation), without it (KAPPA's linear and
    /// saturated channel shortening), in weak inversion (NFS) and with the bulk forward-biased. ngspice's mos3load.c
    /// is 16 % off in gm with VMAX (the reviewer's card) and up to 5 % without.
    #[test]
    fn mos3_conductances_are_the_derivatives_of_the_current() {
        let cases: Vec<(&str, String)> = vec![
            ("full", L3.to_string()),
            ("vmax 0", L3.replace(r#""vmax":5e4"#, r#""vmax":0"#)),
            ("vmax 1e5", L3.replace(r#""vmax":5e4"#, r#""vmax":1e5"#)),
            ("kappa + vmax", L3.replace(r#""theta":0.1,"eta":0.05"#, r#""theta":0,"eta":0"#).replace(r#""nfs":1e11"#, r#""nfs":0"#).replace(r#""delta":0.5"#, r#""delta":0"#)),
            ("kappa", L3.replace(r#""theta":0.1,"eta":0.05"#, r#""theta":0,"eta":0"#).replace(r#""nfs":1e11"#, r#""nfs":0"#).replace(r#""delta":0.5"#, r#""delta":0"#).replace(r#""vmax":5e4"#, r#""vmax":0"#)),
        ];
        for (name, p) in cases {
            let w = fd_errors(&p, &grid(0.3, 5.0, 14), &grid(0.05, 8.0, 16), &[-2.0, -1.0, -0.3, -0.01, 0.05, 0.2, 0.4]);
            for (k, n) in ["gm", "gds", "gmbs"].iter().enumerate() {
                eprintln!("level 3 {name}: {n} {:.2e} at {:?} (analytic {:e}, FD {:e})", w[k].0, w[k].1, w[k].2, w[k].3);
                assert!(w[k].0 < 3e-6, "level 3 {name}: {n} off by {:.2e} at (vgs, vds, vbs) {:?}: analytic {:e}, FD {:e}", w[k].0, w[k].1, w[k].2, w[k].3);
            }
        }
    }

    const L2: &str = r#"{"level":2,"vto":0.7,"kp":5e-5,"gamma":0.5,"phi":0.7,"lambda":0.02,"tox":2e-8,"nsub":1e16,"uo":600,"ucrit":1e4,"uexp":0.1,"vmax":5e4,"neff":1,"xj":0.3e-6,"nfs":1e11,"w":10e-6,"l":2e-6}"#;

    fn l2_cases() -> Vec<(&'static str, String)> {
        vec![
            ("full", L2.to_string()),
            ("vmax 0", L2.replace(r#""vmax":5e4"#, r#""vmax":0"#)),
            ("no lambda", L2.replace(r#""lambda":0.02,"#, "")),
            ("no lambda, vmax 0", L2.replace(r#""lambda":0.02,"#, "").replace(r#""vmax":5e4"#, r#""vmax":0"#)),
            ("delta", L2.replace(r#""nfs":1e11"#, r#""nfs":1e11,"delta":0.5"#)),
            ("nfs 0", L2.replace(r#""nfs":1e11"#, r#""nfs":0"#)),
            ("xj 0", L2.replace(r#""xj":0.3e-6"#, r#""xj":0"#)),
            ("vmax 0, xj 0, nfs 0", L2.replace(r#""vmax":5e4"#, r#""vmax":0"#).replace(r#""xj":0.3e-6"#, r#""xj":0"#).replace(r#""nfs":1e11"#, r#""nfs":0"#)),
            // the CD4069-style cards of verification/circuits/semi/mos_cmos_l2_* (PMOS in the n-type frame)
            ("HC_N", r#"{"level":2,"kp":4.53e-5,"vto":0.72,"tox":5.15e-8,"nsub":2.8e15,"gamma":0.94,"phi":0.65,"vmax":150000,"xj":1.1e-7,"ld":5.2e-7,"delta":0.315,"l":5e-6,"w":5e-5}"#.to_string()),
            ("HC_P", r#"{"level":2,"kp":2.21e-5,"vto":0.71,"tox":5.15e-8,"nsub":3.3e16,"gamma":0.92,"phi":0.65,"vmax":970000,"xj":6.3e-7,"ld":2.3e-7,"delta":2.24,"l":5e-6,"w":1e-4}"#.to_string()),
        ]
    }

    /// OR1-3: level 2 gds and gmbs are the derivatives of the drain current (central differences) on a grid through
    /// weak and strong inversion, linear and saturated, with the bulk reverse- and forward-biased, for eight cards (VMAX,
    /// the nsub channel-length modulation, DELTA, NFS, XJ on and off). ngspice's mos2load.c is up to 50 % off in gds and
    /// gmbs on these cards, and gm up to 32 % (linear region, VMAX with the nsub channel-length model), 2.8 % in
    /// saturation, 1.6-10 % in weak inversion, nonzero where the current is zero (FX4: gm exact as well).
    #[test]
    fn mos2_gm_gds_and_gmbs_are_the_derivatives_of_the_current() {
        for (name, p) in l2_cases() {
            let (md, t) = model(&p);
            let mut worst = [(0.0, [0.0; 3], 0.0, 0.0); 3];
            for &g in &grid(0.3, 5.0, 14) {
                for &d in &grid(0.05, 8.0, 16) {
                    for &b in &[-2.0, -1.0, -0.3, -0.01, 0.05, 0.2, 0.4] {
                        let o = md.ids(&t, g, d, b);
                        let h = |x: f64| 1e-6 * (1.0 + x.abs());
                        let f = |g: f64, d: f64, b: f64| md.ids(&t, g, d, b).cdrain;
                        let fd = [(f(g, d + h(d), b) - f(g, d - h(d), b)) / (2.0 * h(d)), (f(g, d, b + h(b)) - f(g, d, b - h(b))) / (2.0 * h(b))];
                        let fdm = (f(g + h(g), d, b) - f(g - h(g), d, b)) / (2.0 * h(g));
                        let an = [o.gds, o.gmbs, o.gm];
                        let fd = [fd[0], fd[1], fdm];
                        // scale: the largest conductance at this point (a near-zero one is compared against it)
                        let sc = [o.gm, o.gds, o.gmbs, fdm, fd[0], fd[1]].iter().fold(0.0f64, |m, v| m.max(v.abs()));
                        for k in 0..3 {
                            let e = (an[k] - fd[k]).abs() / (an[k].abs().max(fd[k].abs()) + 1e-3 * sc + 1e-12);
                            if e > worst[k].0 {
                                worst[k] = (e, [g, d, b], an[k], fd[k]);
                            }
                        }
                    }
                }
            }
            for (k, n) in ["gds", "gmbs", "gm"].iter().enumerate() {
                eprintln!("level 2 {name}: {n} {:.2e} at {:?} (analytic {:e}, FD {:e})", worst[k].0, worst[k].1, worst[k].2, worst[k].3);
                assert!(worst[k].0 < 3e-6, "level 2 {name}: {n} off by {:.2e} at (vgs, vds, vbs) {:?}: analytic {:e}, FD {:e}", worst[k].0, worst[k].1, worst[k].2, worst[k].3);
            }
        }
    }

    /// OR1-4: level 1 gmbs with the bulk forward-biased (the linearised sarg) is the derivative of the current.
    #[test]
    fn mos1_gmbs_is_the_derivative_with_a_forward_biased_bulk() {
        let w = fd_errors(r#"{"level":1,"vto":0.7,"kp":5e-5,"gamma":0.5,"phi":0.7,"lambda":0.02,"w":10e-6,"l":2e-6}"#, &grid(0.8, 5.0, 12), &grid(0.05, 8.0, 16), &[-2.0, -0.3, 0.05, 0.2, 0.4]);
        for (k, n) in ["gm", "gds", "gmbs"].iter().enumerate() {
            eprintln!("level 1: {n} {:.2e} at {:?} (analytic {:e}, FD {:e})", w[k].0, w[k].1, w[k].2, w[k].3);
            assert!(w[k].0 < 3e-6, "level 1: {n} off by {:.2e} at {:?}", w[k].0, w[k].1);
        }
    }
}
