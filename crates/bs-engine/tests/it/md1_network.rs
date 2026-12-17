//! A `multi` equivalent with internal nodes of its own (`equiv.nodes`, a network package: `bspice models equiv` translates
//! a vendor diode array element for element, `bs-models` `equiv_multi/network.rs`) runs exactly as the same parts drawn
//! flat in the circuit: DC, transient and AC. MD1.
use crate::common;
use bs_engine::analysis;
use common::*;

const D: &str = r#"{"is":2.5e-9,"n":1.06,"rs":1.6,"bv":30,"ibv":1e-5,"cjo":1e-11,"m":0.33,"tt":5e-9,"isr":1e-12,"nr":2,"ikf":0.05,"tnom":25}"#;

/// BAT54C-like package: anodes A1 (pin 0) and A2 (pin 1), common cathode K (pin 2), each diode behind a 0.5 ohm series
/// resistor on an internal node (3 and 4), and 2 pF across K and A1 with a 1 nH lead on internal node 5.
fn package() -> String {
    format!(
        r#"{{"type":"multi","p":{{}},"nodes":3,"units":[
{{"type":"res","p":{{"r":0.5}},"pins":[0,3]}},{{"type":"diode","p":{D},"pins":[3,2]}},
{{"type":"res","p":{{"r":0.5}},"pins":[1,4]}},{{"type":"diode","p":{D},"pins":[4,2]}},
{{"type":"ind","p":{{"l":1e-9}},"pins":[2,5]}},{{"type":"cap","p":{{"c":2e-12}},"pins":[5,0]}}]}}"#
    )
}

/// The bench around the package (or its flat copy): V1 through R1 into A1, A2 through R2 to ground, K to ground through RK.
fn bench(pkg: bool, src: (&str, &str)) -> bs_engine::Circuit {
    let xp = format!(r#"{{"pinout":"A1:l A2:l K:r","model":"TEST","equiv":{}}}"#, package().replace('\n', ""));
    let mut parts: Vec<(&str, &str, Vec<&str>, String)> = vec![
        ("V1", src.0, vec!["in", "0"], src.1.to_string()),
        ("R1", "res", vec!["in", "a1"], r#"{"r":100}"#.into()),
        ("R2", "res", vec!["a2", "0"], r#"{"r":1000}"#.into()),
        ("RK", "res", vec!["k", "0"], r#"{"r":10}"#.into()),
    ];
    if pkg {
        parts.push(("X1", "subckt", vec!["a1", "a2", "k"], xp));
    } else {
        parts.push(("RS1", "res", vec!["a1", "x3"], r#"{"r":0.5}"#.into()));
        parts.push(("D1", "diode", vec!["x3", "k"], D.into()));
        parts.push(("RS2", "res", vec!["a2", "x4"], r#"{"r":0.5}"#.into()));
        parts.push(("D2", "diode", vec!["x4", "k"], D.into()));
        parts.push(("L1", "ind", vec!["k", "x5"], r#"{"l":1e-9}"#.into()));
        parts.push(("C1", "cap", vec!["x5", "a1"], r#"{"c":2e-12}"#.into()));
    }
    let list: Vec<(&str, &str, &[&str], &str)> = parts.iter().map(|p| (p.0, p.1, p.2.as_slice(), p.3.as_str())).collect();
    net(&list)
}

#[test]
fn a_network_package_with_internal_nodes_runs_as_its_parts_drawn_flat() {
    // DC sweep through forward and reverse (breakdown at about -30 V)
    for (a, b) in [(-40.0, 5.0)] {
        let wp = analysis::dc_sweep(&bench(true, ("vdc", r#"{"v":0}"#)), "V1", a, b, 0.25).unwrap();
        let wf = analysis::dc_sweep(&bench(false, ("vdc", r#"{"v":0}"#)), "V1", a, b, 0.25).unwrap();
        for n in ["V(a1)", "V(k)", "V(a2)"] {
            let (x, y) = (wave(&wp, n), wave(&wf, n));
            for k in 0..x.len() {
                assert!((x[k] - y[k]).abs() <= 1e-9 + 1e-9 * y[k].abs(), "{n} at point {k}: package {} flat {}", x[k], y[k]);
            }
        }
    }
    // transient: a 10 V, 1 MHz sine (the junction and diffusion charge, the lead inductance)
    let wp = analysis::tran(&bench(true, ("vsin", r#"{"amp":10,"freq":1e6}"#)), 3e-6, 5e-9).unwrap();
    let wf = analysis::tran(&bench(false, ("vsin", r#"{"amp":10,"freq":1e6}"#)), 3e-6, 5e-9).unwrap();
    for t in [0.4e-6, 1.1e-6, 2.3e-6, 2.9e-6] {
        for n in ["V(a1)", "V(k)"] {
            let (x, y) = (wave_at(&wp, n, t), wave_at(&wf, n, t));
            // the package's internal nodes are other unknowns of the matrix than the flat nets (numbered at setup): the
            // step control lands on other time points, within the truncation tolerance (1.7e-5 V seen at 1.1 us)
            assert!((x - y).abs() <= 1e-4 + 1e-4 * y.abs(), "{n} at {t}: package {x} flat {y}");
        }
    }
    // the package's pin currents are those of its parts: the operating point at 2 V
    let op = analysis::op(&bench(true, ("vdc", r#"{"v":2}"#))).unwrap();
    let of = analysis::op(&bench(false, ("vdc", r#"{"v":2}"#))).unwrap();
    let ix = op.part_ids.iter().position(|p| p == "X1").unwrap();
    let i_r1 = of.pin_i[of.part_ids.iter().position(|p| p == "R1").unwrap()][0];
    assert!((op.pin_i[ix][0] - i_r1).abs() <= 1e-9 + 1e-6 * i_r1.abs(), "I(X1 A1) {} = I(R1) {i_r1}", op.pin_i[ix][0]);
    assert!(i_r1 > 1e-3, "the diode conducts: {i_r1}");
}

#[test]
fn a_pin_map_past_the_internal_nodes_is_refused() {
    let bad = r#"{"type":"multi","p":{},"nodes":1,"units":[{"type":"res","p":{"r":1},"pins":[0,4]}]}"#;
    let xp = format!(r#"{{"pinout":"A:l K:r","model":"TEST","equiv":{bad}}}"#);
    let r = net_unchecked(&[("V1", "vdc", &["a", "0"], r#"{"v":1}"#), ("X1", "subckt", &["a", "0"], xp.as_str())]);
    let msg = match r {
        Err(d) => d.iter().map(|d| d.message.clone()).collect::<Vec<_>>().join(" | "),
        Ok(c) => match analysis::op(&c) {
            Err(d) => d.iter().map(|d| d.message.clone()).collect::<Vec<_>>().join(" | "),
            Ok(_) => String::new(),
        },
    };
    assert!(msg.contains("refers to pin 4") && msg.contains("1 internal nodes"), "{msg}");
}

/// VP soft reverse recovery (ngspice 47's diode, the Diotec template's `Vp=.5`): the recovery of a bridge diode, as ngspice
/// 47 gives it for `.model DB D(Is=0.25u Bv=52.5 Ibv=5u N=1.3 Rs=0.025 Cjo=100p M=.33 Tt=1500n Vp=.5)`, 1 V -> -5 V at 2 us
/// through 10 ohm, `.tran 2n 10u 0 2n`: V(A) 0.417041 V at the operating point, -4.699606 V at 2.499 us, -4.845772 V at
/// 2.999 us, -4.959344 V at 3.999 us. Without VP the stored charge keeps the diode on (0.5 A reverse) until it snaps off.
#[test]
fn vp_soft_reverse_recovery_is_ngspice_47s() {
    let d = r#"{"is":0.25e-6,"bv":52.5,"ibv":5e-6,"n":1.3,"rs":0.025,"cjo":100e-12,"m":0.33,"tt":1.5e-6,"vp":0.5}"#;
    let src = r#"{"v1":1,"v2":-5,"delay":2e-6,"rise":1e-8,"fall":1e-8,"width":20e-6,"period":40e-6}"#;
    let c = net(&[("V1", "vpulse", &["s", "0"], src), ("R1", "res", &["s", "a"], r#"{"r":10}"#), ("D1", "diode", &["a", "0"], d)]);
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "a") - 0.41704126).abs() < 1e-6, "op {}", v(&op, "a"));
    let w = analysis::tran(&c, 10e-6, 2e-9).unwrap();
    for (t, r) in [(2.499e-6, -4.699605575001056), (2.999e-6, -4.845772176892415), (3.999e-6, -4.959344371658568)] {
        let x = wave_at(&w, "V(a)", t);
        assert!((x - r).abs() < 2e-4, "V(a) at {t}: {x} (ngspice {r})");
    }
}


/// A grading coefficient above 1 (Central's CBAT54 M = 1.9579, varactors to 12.6) runs as ngspice runs it: ngspice 47 does
/// not limit M. `.model DB D(Is=1e-9 N=1 Cjo=10p M=1.9579 VJ=0.5)` reverse-biased at 5 V behind 100 kOhm, AC at 100 kHz:
/// V(a) -0.000144181 dB, -0.329132 deg (M = 0.999, the old clamp: -0.0142 dB, -3.277 deg).
#[test]
fn a_grading_coefficient_above_one_is_ngspices() {
    let c = net(&[("V1", "vdc", &["s", "0"], r#"{"v":5}"#), ("R1", "res", &["s", "a"], r#"{"r":1e5}"#), ("D1", "diode", &["0", "a"], r#"{"is":1e-9,"n":1,"cjo":1e-11,"m":1.9579,"vj":0.5}"#)]);
    let r = analysis::ac(&c, "V1", 1e5, 1e5, 1).unwrap();
    let s = r.series.iter().find(|s| s.name == "V(a)").unwrap();
    assert!((s.mag_db[0] - -0.00014418063217756468).abs() < 1e-7 && (s.phase_deg[0] - -0.32913228093951835).abs() < 1e-5, "{} dB {} deg", s.mag_db[0], s.phase_deg[0]);
}

/// An internal node of a network package with no DC path (held only by a capacitor: NVT4858HK's FALLSTART node)
/// is solved by the operating point's rshunt-like gmin-shunt (W_GMIN_SHUNT), as a top-level floating net already was.
/// The same package with the capacitor on its pins has no floating node and needs no shunt.
#[test]
fn a_floating_internal_node_of_a_package_is_shunted_in_the_operating_point() {
    let pkg = |floating: bool| {
        let cap = if floating { r#"{"type":"cap","p":{"c":1e-12},"pins":[0,2]}"# } else { r#"{"type":"cap","p":{"c":1e-12},"pins":[0,1]}"# };
        format!(
            r#"{{"pinout":"A:l K:r","model":"T","equiv":{{"type":"multi","p":{{}},"nodes":{},"units":[{{"type":"res","p":{{"r":1000}},"pins":[0,1]}},{cap}]}}}}"#,
            if floating { 1 } else { 0 }
        )
    };
    let bench = |floating: bool| {
        let xp = pkg(floating);
        net(&[("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("X1", "subckt", &["a", "0"], xp.as_str())])
    };
    let op = analysis::op(&bench(true)).unwrap();
    assert!(op.diags.iter().any(|d| d.code == "W_GMIN_SHUNT" && d.message.contains("from every node to ground")), "{:?}", op.diags);
    assert!((v(&op, "a") - 5.0).abs() < 1e-9, "the pins still solve: {}", v(&op, "a"));
    let oc = analysis::op(&bench(false)).unwrap();
    assert!(!oc.diags.iter().any(|d| d.code == "W_GMIN_SHUNT"), "{:?}", oc.diags);
    assert!((v(&oc, "a") - 5.0).abs() < 1e-9, "{}", v(&oc, "a"));
}
