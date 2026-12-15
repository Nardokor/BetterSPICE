//! batteries by chemistry, supercap, connectors, jumpers, rnet, strain, ferrite, cmc (DEVICES_EXT B1, B12, B14).
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;
use std::f64::consts::PI;

fn readout(l: &Live, id: &str, name: &str) -> f64 {
    let k = l.circuit().part_index(id).unwrap();
    let f = l.frame();
    f.extra[k][f.extra_names[k].iter().position(|n| n == name).unwrap()]
}

#[test]
fn battery_ocv_tables_and_internal_resistance() {
    for (var, soc, want) in [("liion", 0.8, 3.97), ("liion", 0.55, 3.815), ("lifepo4", 0.5, 3.3), ("nimh", 1.0, 1.4), ("alkaline", 0.0, 0.9), ("leadacid", 0.5, 2.03)] {
        let p = format!(r#"{{"soc":{soc}}}"#);
        let c = net_var(&[("B1", "battery", &["p", "0"], &p), ("R1", "res", &["p", "0"], r#"{"r":1e9}"#)], &[("B1", var)]);
        let op = analysis::op(&c).unwrap();
        assert!(close(v(&op, "p"), want, 1e-6), "{var} {soc}: {}", v(&op, "p"));
    }
    // coin cell: 15 ohm internal resistance (plus r1 at DC)
    let c = net_var(&[("B1", "battery", &["p", "0"], r#"{"soc":0.8}"#), ("R1", "res", &["p", "0"], r#"{"r":100}"#)], &[("B1", "coin")]);
    let op = analysis::op(&c).unwrap();
    assert!(close(v(&op, "p"), 3.0 * 100.0 / 115.02, 1e-6), "{}", v(&op, "p"));
    // 3-cell pack
    let c = net_var(&[("B1", "battery", &["p", "0"], r#"{"soc":1}"#), ("R1", "res", &["p", "0"], r#"{"r":1e9}"#)], &[("B1", "lipo_pack")]);
    assert!(close(v(&analysis::op(&c).unwrap(), "p"), 12.6, 1e-6));
}

#[test]
fn battery_discharges_and_warns_at_cutoff() {
    // 10 mAh Li-ion from full at 1 A: soc = 1 - t / 36 s
    let mut c = net_var(&[("B1", "battery", &["p", "0"], r#"{"soc":1,"capacity_ah":0.01}"#), ("I1", "idc", &["0", "p"], r#"{"i":1}"#)], &[("B1", "liion")]);
    c.file.sim.dt = Some(0.05);
    let mut l = Live::new(&c).unwrap();
    l.advance(18.0, 1e9);
    assert!(close(readout(&l, "B1", "soc"), 0.5, 1e-3), "{}", readout(&l, "B1", "soc"));
    let r = l.advance(17.5, 1e9);
    assert!(r.diags.iter().any(|d| d.code == "W_RATING" && d.message.starts_with("B1 terminal voltage")), "{:?}", r.diags);
}

#[test]
fn battery_polarisation_tiny_step_and_relaxation() {
    // a 1 ns step next to a 10 kOhm load: the 2000 F polarisation capacitor used to be a ~1e12 S companion
    // conductance that hid the load in round-off (E_SINGULAR at the internal node)
    let mut c = net_var(&[("B1", "battery", &["p", "m"], r#"{"soc":0.8}"#), ("R1", "res", &["p", "0"], r#"{"r":1000}"#), ("R2", "res", &["m", "0"], r#"{"r":10000}"#)], &[("B1", "liion")]);
    c.file.sim.dt = Some(1e-9);
    let mut l = Live::new(&c).unwrap();
    let r = l.advance(1e-6, 1e9);
    assert!(!r.diags.iter().any(|d| d.code == "E_SINGULAR"), "{:?}", r.diags);
    assert!(close(readout(&l, "B1", "v"), 3.97 * (1.0 - 0.07 / 11000.07), 1e-6), "{}", readout(&l, "B1", "v"));
    // the polarisation voltage builds with tau = r1 c1 = 40 s: 1 A for 40 s raises it to (1 - 1/e) r1 = 12.6 mV
    // (charging at ~1 A from t = 0.1 s: the source steps 1.07 V above the open-circuit voltage behind 1 Ohm)
    let mut c = net_var(
        &[("B1", "battery", &["p", "0"], r#"{"soc":0.8,"capacity_ah":1000}"#), ("R1", "res", &["p", "s"], r#"{"r":1}"#), ("V1", "vpwl", &["s", "0"], r#"{"points":[[0,3.97],[0.1,3.97],[0.1001,5.04]]}"#)],
        &[("B1", "liion")],
    );
    c.file.sim.dt = Some(0.01);
    let mut l = Live::new(&c).unwrap();
    l.advance(0.2, 1e9);
    let v0 = readout(&l, "B1", "v");
    l.advance(40.0, 1e9);
    let rise = readout(&l, "B1", "v") - v0;
    assert!(rise > 0.0110 && rise < 0.0135, "{rise}");
}

#[test]
fn battery_polarisation_starts_at_rest_with_uic() {
    // a capacitor with ic starts the transient like ngspice .tran uic: every node at 0 V. The battery's r1 || c1 is
    // uncharged then (ngspice: CB1_P has no ic), so the 12 V / 0.12 Ohm surge must not set vp = i r1 = -2 V as if
    // it were a settled DC current (the 12 V battery read 10 V for r1 c1 = 40 s).
    // ngspice on the exported netlist with .tran 1u 2m uic: V(p) 11.998800 at 1 ms and 2 ms.
    let c = net_var(
        &[("B1", "battery", &["p", "0"], r#"{"v":12,"r":0.1}"#), ("C1", "cap", &["p", "0"], r#"{"c":1e-5,"ic":0}"#), ("R1", "res", &["p", "0"], r#"{"r":1000}"#)],
        &[("B1", "liion")],
    );
    let w = analysis::tran(&c, 2e-3, 1e-6).unwrap();
    for t in [1e-3, 2e-3] {
        let vp = wave_at(&w, "V(p)", t);
        assert!(close(vp, 11.998800, 1e-5), "V(p) at {t} s: {vp}");
    }
}

#[test]
fn battery_chemistries_start_at_rest_with_uic() {
    // Every chemistry is the same Battery, so the uic guard above covers all of them: a capacitor with ic starts the
    // transient with every node at 0 V and the r1 || c1 network uncharged, never with vp = i r1 from the all-zero point.
    // The 1 k load then sees the open-circuit voltage at soc 0.8 behind r once the 10 uF has charged:
    // V(P) = OCV * 1000 / (1000 + r); a coin cell (r 15 ohm) still charges through tau = 10 uF * (15 || 1 k) = 148 us.
    // gen_battery_chemistries_uic checks the same seven waveforms against ngspice .tran ... uic (0.03 % at most).
    let cases: [(&str, f64, f64); 7] = [
        ("liion", 3.97, 0.05),
        ("lifepo4", 3.33, 0.05),
        ("nimh", 1.3, 0.05),
        ("alkaline", 1.5, 0.05),
        ("coin", 3.0, 15.0),
        ("leadacid", 2.1, 0.05),
        ("lipo_pack", 11.91, 0.05),
    ];
    for (var, ocv, r) in cases {
        let c = net_var(
            &[("B1", "battery", &["p", "0"], r#"{"soc":0.8}"#), ("C1", "cap", &["p", "0"], r#"{"c":1e-5,"ic":0}"#), ("R1", "res", &["p", "0"], r#"{"r":1000}"#)],
            &[("B1", var)],
        );
        let w = analysis::tran(&c, 2e-3, 1e-6).unwrap();
        // the first recorded point is the first step from rest (1e-8 s), not the loaded operating point
        let first = wave(&w, "V(p)")[0];
        assert!(first < 0.5, "{var}: V(p) at the first point is {first} V");
        let tau = 1e-5 * r * 1000.0 / (r + 1000.0);
        for t in [1e-3, 2e-3] {
            let want = ocv * 1000.0 / (1000.0 + r) * (1.0 - (-t / tau).exp());
            let got = wave_at(&w, "V(p)", t);
            assert!(close(got, want, 1e-4), "{var}: V(p) at {t} s is {got} V, want {want} V");
        }
    }
}

#[test]
fn board_stateful_parts_start_at_rest_with_uic() {
    // The rest of the stateful board parts started from rest with a capacitor ic 0: their state is the rest state
    // (uncharged supercap branches, zero flux and zero DC bias in the ferrite, no charge in the feed-through
    // capacitor's capacitor and coils, zero flux in the choke, contacts at the state the file holds), not a value read
    // from an operating point that was not solved. Each check is the closed form from rest; the DC operating point
    // would be the fully charged value and fail every one of them.
    // supercap: c 0.1 F, esr 0.1 ohm, slow branch off (r2 1 G, c2 1 pF), 10 ohm from 5 V, 1 nF ic 0 in parallel: the
    // main branch charges with tau = (10 + 0.1) * 0.1 = 1.01 s, V(p) = 5 (1 - 10/10.1 e^(-t / 1.01)).
    let c = net_var(
        &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("R1", "res", &["in", "p"], r#"{"r":10}"#), ("C1", "cap", &["p", "0"], r#"{"c":0.1,"esr":0.1,"r2":1e9,"c2":1e-12}"#), ("CX", "cap", &["p", "0"], r#"{"c":1e-9,"ic":0}"#)],
        &[("C1", "supercap")],
    );
    let w = analysis::tran(&c, 0.5, 1e-3).unwrap();
    for t in [0.101f64, 0.5f64] {
        let want = 5.0 * (1.0 - (10.0 / 10.1) * (-t / 1.01).exp());
        let got = wave_at(&w, "V(p)", t);
        assert!(close(got, want, 2e-3), "supercap V(p) at {t} s is {got} V, want {want} V");
    }
    // ferrite bead at a low current (0.05 V, so a 50 mA peak against irated 0.5 A): 0.955 uH (z100 600), 0.15 ohm DCR,
    // 1 k and 1 uF ic 0. From rest the current starts at 0 and the bead saturates hardly; once the ringing has decayed
    // the bead is its DCR into the load: V(out) = 0.05 * 1000 / 1000.15 = 0.0499925 V.
    let c = net_var(
        &[("V1", "vdc", &["in", "0"], r#"{"v":0.05}"#), ("F1", "ferrite", &["in", "out"], r#"{"z100":600,"dcr":0.15,"irated":0.5,"f_srf":1e9}"#), ("R1", "res", &["out", "0"], r#"{"r":1000}"#), ("CX", "cap", &["out", "0"], r#"{"c":1e-6,"ic":0}"#)],
        &[],
    );
    let w = analysis::tran(&c, 1e-4, 1e-7).unwrap();
    assert!(wave(&w, "V(out)")[0] < 1e-3, "ferrite: V(out) at the first point is {} V", wave(&w, "V(out)")[0]);
    let want = 0.05 * 1000.0 / 1000.15;
    let got = wave_at(&w, "V(out)", 1e-4);
    assert!(close(got, want, 5e-4), "ferrite V(out) at 100 us is {got} V, want {want} V");
    let peak = wave(&w, "I(F1)").iter().fold(0.0f64, |m, &i| m.max(i.abs()));
    assert!(peak < 0.2, "ferrite peak current {peak} A");
    // feed-through capacitor: 5 V through 10 mohm and 2 nH into 1 k and 1 nF ic 0: V(out) = 5 * 1000 / 1000.01
    let c = net_var(
        &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("C3", "cap3", &["in", "out", "0"], r#"{"c":1e-7,"l_thru":2e-9,"rdc":0.01}"#), ("R1", "res", &["out", "0"], r#"{"r":1000}"#), ("CX", "cap", &["out", "0"], r#"{"c":1e-9,"ic":0}"#)],
        &[],
    );
    let w = analysis::tran(&c, 2e-4, 2e-8).unwrap();
    let got = wave_at(&w, "V(out)", 2e-4);
    assert!(close(got, 5.0 * 1000.0 / 1000.01, 2e-4), "cap3 V(out) at 200 us is {got} V");
    // common-mode choke: both windings in parallel (common mode), 1 mH, k 0.995 -> 0.9975 mH, 25 mohm, into 100 ohm
    // and 10 nF ic 0: the current ramps from 0 with tau = 0.9975 mH / 100.025 ohm = 9.97 us; V(out) = 5 * 100 / 100.025
    let c = net_var(
        &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("L1", "cmc", &["in", "out", "in", "out"], r#"{"l":1e-3,"k":0.995,"dcr":0.05}"#), ("R1", "res", &["out", "0"], r#"{"r":100}"#), ("CX", "cap", &["out", "0"], r#"{"c":1e-8,"ic":0}"#)],
        &[],
    );
    let w = analysis::tran(&c, 2e-3, 2e-7).unwrap();
    let got = wave_at(&w, "V(out)", 2e-3);
    assert!(close(got, 5.0 * 100.0 / 100.025, 2e-4), "cmc V(out) at 2 ms is {got} V");
    // solder jumper: a closed contact conducts at the uic start (it does not wait for a ramp), an open one does not
    let j = |state: &str| {
        let p = format!(r#"{{"state":{state}}}"#);
        let c = net_var(
            &[("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("J1", "jumper", &["a", "b"], &p), ("R1", "res", &["b", "0"], r#"{"r":1000}"#), ("CX", "cap", &["b", "0"], r#"{"c":1e-5,"ic":0}"#)],
            &[("J1", "open")],
        );
        let w = analysis::tran(&c, 2e-5, 1e-7).unwrap();
        wave_at(&w, "V(b)", 2e-5)
    };
    let closed = j("1");
    assert!(close(closed, 5.0 * 1000.0 / 1000.001, 1e-3), "closed jumper V(b) is {closed} V");
    let open = j("0");
    assert!(open.abs() < 1e-6, "open jumper V(b) is {open} V");
}

#[test]
fn supercap_charges_with_two_branches() {
    let c = net_var(
        &[("V1", "vpwl", &["v", "0"], r#"{"points":[[0,0],[1e-3,5]]}"#), ("R1", "res", &["v", "p"], r#"{"r":10}"#), ("C1", "cap", &["p", "0"], r#"{"c":0.1,"esr":0.1}"#)],
        &[("C1", "supercap")],
    );
    let w = analysis::tran(&c, 5.0, 0.01).unwrap();
    // main time constant (10 + 0.1) * 0.1 F ~ 1 s; at 5 s it is nearly full, the slow branch (r2 1 ohm, 10 mF) too
    // ~ 1 - e^-4.5 of the way at 5 s
    assert!(wave_at(&w, "V(p)", 5.0) > 4.9, "{}", wave_at(&w, "V(p)", 5.0));
    let v1 = wave_at(&w, "V(p)", 1.001);
    assert!(v1 > 2.7 && v1 < 3.4, "{v1}");
}

#[test]
fn connectors_are_pass_through() {
    // an unwired connector pin raises nothing; wired pins are plain nodes
    let c = net_var(
        &[
            ("V1", "vdc", &["a", "0"], r#"{"v":5}"#),
            ("J1", "conn", &["a", "b", "", ""], r#"{"n":4}"#),
            ("R1", "res", &["b", "0"], r#"{"r":1000}"#),
            ("R2", "res", &["a", "b"], r#"{"r":1000}"#),
            ("TP1", "tp", &["b"], "{}"),
            ("H1", "mhole", &[""], "{}"),
        ],
        &[("J1", "1xN")],
    );
    assert!(c.diags.is_empty(), "{:?}", c.diags);
    let op = analysis::op(&c).unwrap();
    assert!(close(v(&op, "b"), 2.5, 1e-9));
    let k = op.part_ids.iter().position(|p| p == "J1").unwrap();
    assert!(op.pin_i[k].iter().all(|&i| i == 0.0));
}

#[test]
fn jumpers_rnet_strain() {
    let j = |var: &str, p: &str| {
        let c = net_var(&[("V1", "vdc", &["a", "0"], r#"{"v":5}"#), ("J1", "jumper", &["a", "b"], p), ("R1", "res", &["b", "0"], r#"{"r":1000}"#)], &[("J1", var)]);
        v(&analysis::op(&c).unwrap(), "b")
    };
    assert!(j("open", "{}") < 1e-6);
    assert!(close(j("closed", "{}"), 5.0, 1e-5));
    assert!(close(j("open", r#"{"state":1}"#), 5.0, 1e-5));
    // 3way: c joins a (state 0) or b (state 1)
    let c = net_var(
        &[("VA", "vdc", &["a", "0"], r#"{"v":1}"#), ("VB", "vdc", &["b", "0"], r#"{"v":2}"#), ("J1", "jumper", &["a", "b", "c"], r#"{"state":1}"#), ("R1", "res", &["c", "0"], r#"{"r":1000}"#)],
        &[("J1", "3way")],
    );
    assert!(close(v(&analysis::op(&c).unwrap(), "c"), 2.0, 1e-5));
    // rnet bus4: four 10 k from com
    let c = net_var(
        &[("V1", "vdc", &["com", "0"], r#"{"v":5}"#), ("RN", "rnet", &["com", "0", "0", "0", "0"], "{}")],
        &[("RN", "bus4")],
    );
    let op = analysis::op(&c).unwrap();
    let i = -op.pin_i[op.part_ids.iter().position(|p| p == "V1").unwrap()][0];
    assert!(close(i, 4.0 * 5.0 / 10e3, 1e-9), "{i}");
    // strain gauge: 350 (1 + 2 * 1000e-6)
    let c = net(&[("I1", "idc", &["a", "0"], r#"{"i":1e-3}"#), ("S1", "strain", &["a", "0"], r#"{"strain":1000}"#)]);
    assert!(close(v(&analysis::op(&c).unwrap(), "a"), 0.35 * 1.002, 1e-9));
}

#[test]
fn ferrite_and_cmc_impedance() {
    let z_at = |c: &Circuit, f: f64| {
        let r = analysis::ac(c, "I1", f, f, 1).unwrap();
        10f64.powf(r.get("V(a)").unwrap().mag_db[0] / 20.0)
    };
    let c = net(&[("I1", "idc", &["a", "0"], r#"{"i":0}"#), ("F1", "ferrite", &["a", "0"], "{}")]);
    // dcr + (j w L || Rp || 1/(j w Cp)) with L = 600 / (2 pi 100 MHz), Rp = 900, Cp from f_srf
    let l = 600.0 / (2.0 * PI * 100e6);
    let cp = 1.0 / ((2.0 * PI * 1e9f64).powi(2) * l);
    let w = 2.0 * PI * 100e6;
    let (yr, yi) = (1.0 / 900.0, w * cp - 1.0 / (w * l));
    let d = yr * yr + yi * yi;
    let (zr, zi) = (0.15 + yr / d, -yi / d);
    let want = (zr * zr + zi * zi).sqrt();
    assert!(close(z_at(&c, 100e6), want, 1e-3), "{} {want}", z_at(&c, 100e6));
    assert!(close(z_at(&c, 1.0), 0.15, 1e-3));
    // cmc: windings in parallel, same direction (common mode): Z = j w L (1 + k) / 2
    let c = net(&[("I1", "idc", &["a", "0"], r#"{"i":0}"#), ("L1", "cmc", &["a", "0", "a", "0"], r#"{"dcr":1e-6}"#)]);
    let f = 1e4;
    let zcm = 2.0 * PI * f * 1e-3 * 1.995 / 2.0;
    assert!(close(z_at(&c, f), zcm, 1e-3), "{} {zcm}", z_at(&c, f));
    // differential: a1 -> b1 then b2 -> a2 in series: Z = 2 j w L (1 - k)
    let c = net(&[("I1", "idc", &["a", "0"], r#"{"i":0}"#), ("L1", "cmc", &["a", "m", "0", "m"], r#"{"dcr":1e-6}"#)]);
    let zdm = 2.0 * 2.0 * PI * f * 1e-3 * 0.005;
    assert!(close(z_at(&c, f), zdm, 1e-3), "{} {zdm}", z_at(&c, f));
}
