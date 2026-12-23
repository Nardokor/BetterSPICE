//! Two power MOSFETs of [`super`] in one package.

use super::*;

/// Two equal MOSFETs in one package. The pin numbers of the datasheet's pin drawing are the figures `pin_d1`, `pin_g1`,
/// `pin_s1`, `pin_d2`, ...; `pin_d1b` and `pin_d2b` are second drain leads.
pub(super) fn fit_mosfet_pair(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let at = |key: &str| -> Option<usize> { f.v(key).and_then(|n| up.iter().position(|p| *p == n.to_string())) };
    let fets = [
        Fet { dgs: [at("pin_d1")?, at("pin_g1")?, at("pin_s1")?], lead: at("pin_d1b") },
        Fet { dgs: [at("pin_d2")?, at("pin_g2")?, at("pin_s2")?], lead: at("pin_d2b") },
    ];
    let mut o = fit_mosfets(job, pins, f, &fets)?;
    o.family = "datasheet-mosfet-pair".into();
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::bench::{mosfet, Mos};
    use super::*;
    use crate::equiv_multi::DatasheetFamily;

    const PINS: usize = 8;
    /// S1 G1 S2 G2 D2 D2 D1 D1: drain, gate and source at every drain lead.
    const LEADS: [[usize; 3]; 4] = [[7, 1, 0], [6, 1, 0], [4, 3, 2], [5, 3, 2]];

    fn dual() -> EquivOut {
        let job = EquivJob { id: "4c15e462a1efa583".into(), mpn: "CSD88537ND".into(), kind: "nmos".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
        EncryptedFamily.fit(&job, &(1..=PINS).map(|p| p.to_string()).collect::<Vec<_>>()).expect("record")
    }

    /// The table of the datasheet, written down here by hand.
    fn table() -> Mos {
        Mos {
            vth: (3.0, 250e-6),
            rds: vec![(10.0, 8.0, 0.0125), (6.0, 8.0, 0.015)],
            gm: Some((42.0, 8.0, 30.0)),
            vsd: Some((0.8, 8.0)),
            vbr: Some((60.0, 250e-6)),
            ciss: Some((1080e-12, 30.0)),
            crss: Some(4e-12),
            coss: Some(133e-12),
        }
    }

    fn residual(e: &Value, dgs: [usize; 3], name: &str) -> (f64, f64) {
        let c = mosfet(e, PINS, dgs, &table());
        c.iter().filter(|x| x.0 == name).map(|x| (x.1, x.2)).fold((f64::NAN, 0.0), |a, b| (a.0.max(b.0), b.1))
    }

    #[test]
    fn a_dual_mosfet_has_both_mosfets_on_their_own_pins() {
        let o = dual();
        let mut bad = Vec::new();
        note_checked("4c15e462a1efa583", &o, &mut bad);
        assert!(bad.is_empty() && o.built_from_datasheet && o.family == "datasheet-mosfet-pair", "{bad:?} {}", o.detail);
        let e = o.equiv.unwrap();
        for dgs in LEADS {
            for (name, r, lim) in mosfet(&e, PINS, dgs, &table()) {
                assert!(r < lim, "{name} at {dgs:?}: {r}");
            }
        }
    }

    /// 4 pF beside a Ciss of 1080 pF and a Coss of 133 pF. As the rest of those two it took over their errors: 51 pF while the
    /// drain junction was too small.
    #[test]
    fn the_reverse_transfer_capacitance_is_measured_by_itself() {
        let good = dual().equiv.unwrap();
        for dgs in LEADS {
            let (r, _) = residual(&good, dgs, "Crss");
            assert!(r < 0.01, "Crss at {dgs:?} is off by {r}");
        }
        // 1 pF more between drain and gate, 0.1 % of Ciss
        let mut wrong = good.clone();
        for u in wrong["units"].as_array_mut().unwrap().iter_mut().filter(|u| u["type"] == "nmos") {
            u["p"]["cgd"] = json!(5e-12);
        }
        let (r, lim) = residual(&wrong, LEADS[0], "Crss");
        assert!((r - 0.25).abs() < 0.01 && r > lim, "{r}");
    }
}
