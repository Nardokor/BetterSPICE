//! The live-view fits of diodes, transistors, MOSFETs and JFETs from their bench figures, and the check that decides
//! whether such a fit is the part: every figure within [`FIGURE_LIMIT`].

use super::*;
use crate::bench::MosDrive;

/// The vendor figures of a discrete part and the bench they were read on, so any engine part can be read the same way.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Figures {
    pub class: Class,
    /// The gate drive of a MOSFET subcircuit; none for a `.model` card, which has the plain bench.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive: Option<MosDrive>,
    /// The gate voltage a card's bench stops at, when the card needs less than the bench gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<f64>,
    pub m: BTreeMap<String, f64>,
}

/// The least share of its current at 1 V that a MOSFET carries at half that voltage, at full gate drive. A channel is a
/// resistor that saturates, so it carries half or more, a dual-gate MOSFET with its second gate low about a third. An IGBT has
/// a junction in series and carries next to nothing, 5 % at most.
pub const MOS_HALF_SHARE: f64 = 0.2;

/// Whether the figures of a MOSFET bench are those of an IGBT.
pub fn conducts_like_igbt(class: Class, m: &BTreeMap<String, f64>) -> bool {
    matches!(class, Class::Mos { .. }) && m.get("half_share").is_some_and(|s| *s < MOS_HALF_SHARE)
}

/// The start of the reason a MOSFET bench gives for an IGBT.
pub const IGBT_REASON: &str = "Conducts like an IGBT, not like a MOSFET";

impl Figures {
    pub fn is_igbt(&self) -> bool {
        conducts_like_igbt(self.class, &self.m)
    }

    /// The figures a fit is judged on and their floors (see `judged_fit`): 0.1 V of threshold, 50 mV of forward drop, 0.5 V
    /// of breakdown, 1 mA of reverse current, a gain of 1, 10 uA of collector current at 100 uA into the base (a gain of 0.1), 1 uA of drain current
    /// for a JFET. On-resistance and MOSFET currents have no use for one: they are never near zero.
    fn keys(&self) -> Vec<(&'static str, f64)> {
        match self.class {
            Class::Diode => {
                let mut k = vec![("vf_10m", 0.05), ("vf_100m", 0.05), ("vbr_1m", 0.5), ("vf_1", 0.05), ("vf_3", 0.05), ("vf_10", 0.05), ("vf_30", 0.05)];
                // without a breakdown the current at -5 V tells a diode, which leaks, from a resistor, and the voltage at -1 mA
                // from a pair of diodes back to back
                if !self.m.contains_key("vbr_1m") {
                    k.push(("ir_5v", 1e-3));
                    k.push(("vr_1m", 0.05));
                }
                k
            }
            Class::Mos { .. } => vec![("vth_250u", 0.1), ("vth_10u", 0.1), ("rds_on", 1e-9), ("id_max_vgs", 1e-9), ("id_0", 1e-9)],
            Class::Bjt { .. } => vec![("hfe_1m", 1.0), ("vbe_1m", 0.05), ("ic_ib100u_5v", 1e-5)],
            Class::Jfet { .. } => vec![("idss", 1e-6), ("vgs_off", 0.1)],
            _ => vec![],
        }
    }

    /// The vendor's bench for an engine part with breakdown voltage `bv`.
    fn benches(&self, bv: Option<f64>) -> Vec<Bench> {
        let mut bs = match (self.class, self.drive) {
            (Class::Mos { .. }, Some(d)) => crate::bench::discrete_subckt_drive(self.class, d),
            _ => crate::bench::discrete(self.class, bv.or(self.m.get("vbr_1m").copied())),
        };
        if let Some(vg) = self.gate {
            crate::bench::limit_gate(&mut bs, vg);
        }
        for b in &mut bs {
            b.reltol = 1e-4;
            // twice the forward sweep: a drop a little above the vendor's still reaches the current it is read at
            if let (Class::Diode, true, Ana::Dc { stop, .. }) = (self.class, b.name.starts_with("fwd"), &mut b.ana) {
                *stop *= 2.0;
            }
        }
        bs
    }

    /// The gate voltage of the on-resistance reading.
    fn gate_on(&self) -> f64 {
        match self.drive {
            Some(d) if d.depletion => 0.4 * d.vg,
            Some(d) => d.vg,
            None => self.gate.unwrap_or(10.0).min(10.0),
        }
    }

    /// The figures of an engine part on the vendor's bench, `nodes`: the bench node of each of its pins.
    fn engine(&self, ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>) -> Option<BTreeMap<String, f64>> {
        let pins = crate::bench::engine_pins(self.class);
        engine_measures(&self.benches(params.get("bv").copied()), ty, variant.filter(|v| *v != "4pin" && *v != "enh"), params, &pins, &|p| crate::validate::discrete_measures(self.class, p)).ok()
    }

    /// The error of each figure of an engine part, as the fits are judged. None when the engine cannot run the bench or the
    /// vendor model gave no figure.
    pub fn errors(&self, ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>) -> Option<BTreeMap<String, f64>> {
        let e = figure_errors(&self.m, &self.engine(ty, variant, params)?, &self.keys());
        (!e.is_empty()).then_some(e)
    }

    /// Why an engine record of a family is not the part: its figures over the limit. None when all are within it, or when
    /// the record is not one device in the place of this class.
    pub fn misses(&self, equiv: &Value) -> Option<String> {
        let e = match (self.class, equiv["type"] == "multi") {
            // a MOSFET with further leads on its terminals: the MOSFET is the first unit
            (Class::Mos { .. }, true) => &equiv["units"][0],
            (_, true) => return None,
            _ => equiv,
        };
        let ty = e["type"].as_str()?;
        let own = match self.class {
            // any two-terminal device: an LED taken for a capacitor does not conduct
            Class::Diode => equiv["units"].is_null(),
            Class::Mos { .. } => matches!(ty, "nmos" | "pmos"),
            Class::Bjt { .. } => matches!(ty, "npn" | "pnp"),
            Class::Jfet { .. } => matches!(ty, "njf" | "pjf"),
            _ => false,
        };
        if !own {
            return None;
        }
        let p: BTreeMap<String, f64> = e["p"].as_object()?.iter().filter_map(|(k, v)| v.as_f64().map(|x| (k.clone(), x))).collect();
        let Some(errors) = self.errors(ty, None, &p) else { return Some("the live part does not run on the bench".into()) };
        let mut over: Vec<(&String, &f64)> = errors.iter().filter(|(_, e)| **e > FIGURE_LIMIT).collect();
        over.sort_by(|a, b| b.1.total_cmp(a.1));
        (!over.is_empty()).then(|| over.iter().map(|(k, e)| format!("{} {:.0} % off", figure_name(k), **e * 100.0)).collect::<Vec<_>>().join(", "))
    }
}

/// A figure in words.
pub(super) fn figure_name(key: &str) -> &str {
    match key {
        "vth_250u" | "vth_10u" => "threshold",
        "rds_on" => "on-resistance",
        "id_max_vgs" => "current at full gate drive",
        "id_0" => "current at 0 V gate",
        "vf_10m" => "forward drop at 10 mA",
        "vf_100m" => "forward drop at 100 mA",
        "vf_1" => "forward drop at 1 A",
        "vf_3" => "forward drop at 3 A",
        "vf_10" => "forward drop at 10 A",
        "vf_30" => "forward drop at 30 A",
        "vbr_1m" => "breakdown voltage",
        "ir_5v" => "reverse current at 5 V",
        "vr_1m" => "reverse voltage at 1 mA",
        "hfe_1m" => "gain at 1 mA",
        "vbe_1m" => "base voltage at 1 mA",
        "ic_ib100u_5v" => "collector current at 100 uA base current",
        "idss" => "drain current at 0 V gate",
        "vgs_off" => "cut-off voltage",
        "vout" | "vref" => "output voltage",
        "vdo" => "dropout",
        "iq" => "supply current",
        "rout" => "output resistance",
        _ => key,
    }
}

/// IS, N, RS of a diode from its forward drops at 10 mA, 100 mA, 1 A, 3 A, 10 A and 30 A (the ones measured): least squares
/// of V = a + b ln I + RS I (b = N Vt, IS = exp(-a / b)). None with fewer than three points, an N outside 0.5 to 10 or a
/// negative RS.
pub fn diode_irs(m: &BTreeMap<String, f64>) -> Option<(f64, f64, f64)> {
    let pts: Vec<(f64, f64)> = [("vf_10m", 0.01), ("vf_100m", 0.1), ("vf_1", 1.0), ("vf_3", 3.0), ("vf_10", 10.0), ("vf_30", 30.0)].iter().filter_map(|(k, i)| m.get(*k).filter(|v| v.is_finite() && **v > 0.0).map(|v| (*i, *v))).collect();
    if pts.len() < 3 {
        return None;
    }
    let mut a = [[0.0f64; 3]; 3];
    let mut y = [0.0f64; 3];
    for &(i, v) in &pts {
        let basis = [1.0, i.ln(), i];
        for p in 0..3 {
            y[p] += basis[p] * v;
            for q in 0..3 {
                a[p][q] += basis[p] * basis[q];
            }
        }
    }
    let rows: Vec<Vec<f64>> = a.iter().map(|r| r.to_vec()).collect();
    let s = crate::equiv::solve(&rows, &y)?;
    let (av, bv, rs) = (s[0], s[1], s[2]);
    let n = bv / bs_engine::num::VT;
    if !(0.5..=10.0).contains(&n) || !(rs >= 0.0) || !rs.is_finite() {
        return None;
    }
    Some(((-av / bv).exp(), n, rs))
}

/// The start values of a fit: the engine type, its variant and parameters.
type Start = (String, Option<String>, BTreeMap<String, f64>);

/// The start of a MOSFET fit from its threshold and on-resistance. The threshold keeps its sign: a depletion part has a
/// negative one, in the direction of its own channel.
fn mos_start(f: &Figures, pch: bool, vth: f64) -> Option<Start> {
    let (rds, on) = (*f.m.get("rds_on")?, f.gate_on() - vth);
    if !(rds > 0.0 && on > 0.0) {
        return None;
    }
    let p = [("vto", if pch { -vth } else { vth }), ("kp", 1.0 / (rds * on)), ("lambda", 0.01), ("bodyDiode", 1.0)];
    Some(((if pch { "pmos" } else { "nmos" }).into(), Some("power".into()), p.map(|(k, v)| (k.to_string(), v)).into()))
}

/// Live-view fit of a discrete part modelled as a subcircuit, checked by running our engine on the vendor's bench.
pub fn fit_discrete(kind: &str, figures: &Figures, perm: &[Option<usize>]) -> Option<Fit> {
    let (class, m) = (figures.class, &figures.m);
    if figures.is_igbt() {
        return None;
    }
    let mut f = Map::new();
    let (ty, variant, mut params): Start = match class {
        Class::Diode => {
            f.insert("vf".into(), json!(*m.get("vf_10m")?));
            f.insert("if".into(), json!(0.01));
            if let Some(v2) = m.get("vf_100m") {
                f.insert("vf2".into(), json!(v2));
                f.insert("if2".into(), json!(0.1));
            }
            if let Some(b) = m.get("vbr_1m") {
                f.insert("vbr".into(), json!(b));
                f.insert("ibr".into(), json!(1e-3));
            }
            qm(if kind == "schottky" { "schottky" } else if kind == "led" { "led" } else { "diode" }, f)?
        }
        Class::Mos { pch, .. } => mos_start(figures, pch, *m.get("vth_250u")?)?,
        Class::Bjt { pnp } => {
            // pre-biased (resistor-input) transistors never reach 1 mA in the Gummel sweep: gain from the
            // Ib = 100 µA output bench
            let hob = m.get("ic_ib100u_5v").map(|i| i / 1e-4);
            f.insert("hfe".into(), json!(m.get("hfe_1m").or(m.get("hfe_10m")).copied().or(hob)?));
            f.insert("ic".into(), json!(1e-3));
            f.insert("vce".into(), json!(2.0));
            if let Some(v) = m.get("vbe_1m") {
                f.insert("vbe".into(), json!(v));
                f.insert("vbe_ic".into(), json!(1e-3));
            }
            if let Some(v) = m.get("vaf_est") {
                if *v > 1.0 && *v < 1000.0 {
                    f.insert("vaf".into(), json!(v));
                }
            }
            qm(if pnp { "pnp" } else { "npn" }, f)?
        }
        Class::Jfet { pch } => {
            f.insert("vgs_off".into(), json!(*m.get("vgs_off")?));
            f.insert("idss".into(), json!(*m.get("idss")?));
            if pch {
                f.insert("polarity".into(), json!("p"));
            }
            qm("jfet", f)?
        }
        _ => return None,
    };
    let keys = figures.keys();
    let run = |p: &BTreeMap<String, f64>| figures.engine(&ty, variant.as_deref(), p);
    let worst = |o: &BTreeMap<String, f64>, keys: &[(&str, f64)]| figure_errors(m, o, keys).values().cloned().fold(0.0, f64::max);
    let mut ours = run(&params).unwrap_or_default();
    if let Class::Mos { pch, .. } = class {
        // the threshold is read at 250 uA, which a small channel carries only well above VTO: VTO moves until the reading fits
        let want = m["vth_250u"];
        for _ in 0..3 {
            let Some(got) = ours.get("vth_250u") else { break };
            let vto = params["vto"] * if pch { -1.0 } else { 1.0 } + want - got;
            let Some(p2) = mos_start(figures, pch, vto).map(|s| s.2) else { break };
            match run(&p2) {
                Some(o2) if worst(&o2, &keys) < worst(&ours, &keys) => {
                    params = p2;
                    ours = o2;
                }
                _ => break,
            }
        }
    }
    if matches!(class, Class::Diode) {
        // `led` reads no breakdown from the datasheet figures; the engine LED has one (an LED with a protection diode: 5 V)
        if let (false, Some(b)) = (params.contains_key("bv"), m.get("vbr_1m")) {
            let mut p2 = params.clone();
            p2.insert("bv".into(), *b);
            p2.insert("ibv".into(), 1e-3);
            if let Some(o2) = run(&p2) {
                params = p2;
                ours = o2;
            }
        }
        // V4: IS, N and RS from the forward drops at 10 mA to 30 A (least squares of V = a + b ln I + RS I), kept when the
        // worst forward error over the whole range is smaller than the two-point fit's (no RS)
        if let Some((is, n, rs)) = diode_irs(m) {
            let mut p2 = params.clone();
            p2.insert("is".into(), is);
            p2.insert("n".into(), n);
            p2.insert("rs".into(), rs);
            let fwd: Vec<(&str, f64)> = keys.iter().filter(|k| k.0.starts_with("vf_")).cloned().collect();
            if let Some(o2) = run(&p2) {
                // and the drops at 10 mA and 100 mA (where a small diode is used) no further off than 1 %, or than before, unless
                // the two-point fit is over the limit and this one is not
                let low = &fwd[..2];
                let saves = worst(&ours, &keys) > FIGURE_LIMIT && worst(&o2, &keys) <= FIGURE_LIMIT;
                if worst(&o2, &fwd) < worst(&ours, &fwd) && (saves || worst(&o2, low) <= worst(&ours, low).max(0.01)) {
                    params = p2;
                    ours = o2;
                }
            }
        }
    }
    let ncls = crate::bench::engine_pins(class).len();
    let pinmap: Vec<usize> = (0..ncls).map(|k| perm.iter().position(|p| *p == Some(k))).collect::<Option<Vec<usize>>>()?;
    Some(judged_fit(&ty, variant, params, pinmap, m, &ours, &keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_led_taken_for_a_capacitor_misses_its_forward_drop() {
        let m = [("vf_10m", 2.0), ("vf_100m", 2.6)].map(|(k, v)| (k.to_string(), v)).into();
        let f = Figures { class: Class::Diode, drive: None, gate: None, m };
        assert!(f.misses(&json!({ "type": "cap", "p": { "c": 1e-12, "esr": 1.7 }, "pinmap": [0, 1] })).is_some_and(|w| w.contains("forward drop")));
        assert_eq!(f.misses(&json!({ "type": "led", "p": { "is": 1e-19, "n": 1.97, "rs": 5.0 }, "pinmap": [0, 1] })), None);
    }
}
