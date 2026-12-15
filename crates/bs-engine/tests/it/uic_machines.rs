//! Stateful machines (motors, mechanical parts, oscillators, converters/drivers, transformers with saturation and
//! chokes with an inductance curve) at a `uic` start: a transient with `ic` on a capacitor or inductor starts like
//! ngspice `.tran ... uic` - no operating point, every node 0 V (`Engine::uic_start`, `analysis::needs_uic`). Every
//! part here keeps a state between steps (frequency, flux, rotor angle, position, gate/fault/precharge state); a
//! state that would be taken from the all-zero first point, instead of from rest or from the first solved point, is
//! the bug class this file guards:
//!
//! - `chgctl` (ext/ctrl_pwm.rs): the precharge state latched `pre = true` from the all-zero point, so a cell between
//!   `vpre` and `vpre + 0.1 V` started in precharge (readout `@U1[phase] = 0`) where a DC start is in CC
//!   (`phase = 1`); the charge current was the same in both starts;
//! - the rest start uncharged / at rest / off and agree with the first solved point: `dcmotor`, `stepper`, `bldc`,
//!   `solenoid`, `encoder`, `gatedrv`, `hbridge`, `supervisor`, `pwmctl`, `xo`, `xfmr_wdg` with a saturating core,
//!   `xtal` and `cmc` with an inductance curve (the last three also against ngspice on the exported deck).
use crate::common;
use bs_engine::analysis;
use bs_engine::Circuit;
use bs_engine::Waves;
use common::*;
use std::f64::consts::PI;

/// `ngspice` value of a series at time `t` (linear interpolation on its time grid).
fn ng_at(ng: &bs_ngspice::NgWaves, name: &str, t: f64) -> f64 {
    let s = ng.get(name).unwrap_or_else(|| panic!("ngspice has no series {name}: {:?}", ng.series.iter().map(|s| &s.name).collect::<Vec<_>>()));
    let k = ng.x.partition_point(|&x| x < t);
    if k == 0 {
        s.values[0]
    } else if k >= ng.x.len() {
        *s.values.last().unwrap()
    } else {
        s.values[k - 1] + (s.values[k] - s.values[k - 1]) * (t - ng.x[k - 1]) / (ng.x[k] - ng.x[k - 1])
    }
}

fn close_abs_rel(got: f64, want: f64, abs: f64, rel: f64) -> bool {
    (got - want).abs() <= abs + rel * want.abs()
}

/// A `chgctl` CC/CV charger in a full circuit (5 V input, PMOS pass element, 0.1 ohm sense, 3.05 V cell with 0.1 ohm,
/// 100 mA): the cell terminal is 3.0594 V, between `vpre` 3.0 V and `vpre + 0.1 V`, and the charge current is 0.09427 A.
/// With `uic` the 1 nF gate capacitor has `ic: 5` (the pass element starts off) and the transient starts from rest: every
/// node 0 V, no operating point.
fn chgctl_cccv(vb: &str, ic: bool) -> Circuit {
    if ic {
        net(&[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "chgctl", &["in", "bat", "0", "cs", "gate"], r#"{"ichg":0.1,"rsense":0.1}"#),
            ("M1", "pmos", &["cs", "gate", "in", "in"], r#"{"vto":-1.5,"kp":5}"#),
            ("RS", "res", &["cs", "bat"], r#"{"r":0.1}"#),
            ("RB", "res", &["bat", "cell"], r#"{"r":0.1}"#),
            ("VB", "vdc", &["cell", "0"], vb),
            ("C1", "cap", &["gate", "0"], r#"{"c":1e-9,"ic":5}"#),
        ])
    } else {
        net(&[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "chgctl", &["in", "bat", "0", "cs", "gate"], r#"{"ichg":0.1,"rsense":0.1}"#),
            ("M1", "pmos", &["cs", "gate", "in", "in"], r#"{"vto":-1.5,"kp":5}"#),
            ("RS", "res", &["cs", "bat"], r#"{"r":0.1}"#),
            ("RB", "res", &["bat", "cell"], r#"{"r":0.1}"#),
            ("VB", "vdc", &["cell", "0"], vb),
        ])
    }
}

/// `chgctl` precharge state from a uic start: the all-zero point has `bat = 0 V < vpre`, but it is not a solved point.
/// With a cell at 3.05 V the first solved point is above `vpre` (3.0594 V), so the state is CC (phase 1), the same as
/// from the DC operating point; the charge current is unchanged by the state (0.09427 A once settled). Below `vpre`
/// and above `vpre + 0.1 V` the two starts already agree (controls).
#[test]
fn chgctl_precharge_state_comes_from_the_first_solved_point_with_uic() {
    for (vb, want_phase) in [("2.9", 0.0), ("3.05", 1.0), ("3.7", 1.0)] {
        let sv = format!(r#"{{"v":{vb}}}"#);
        let wd = analysis::tran(&chgctl_cccv(&sv, false), 1e-3, 2e-6).unwrap_or_else(|d| panic!("{vb} dc: {d:#?}"));
        let wu = analysis::tran(&chgctl_cccv(&sv, true), 1e-3, 2e-6).unwrap_or_else(|d| panic!("{vb} uic: {d:#?}"));
        for t in [1e-5, 1e-4, 1e-3] {
            let (pd, pu) = (wave_at(&wd, "@U1[phase]", t), wave_at(&wu, "@U1[phase]", t));
            assert!(close(pd, want_phase, 1e-9), "cell {vb} V: dc phase at {t} s is {pd}, want {want_phase}");
            assert!(close(pu, pd, 1e-9), "cell {vb} V: uic phase at {t} s is {pu}, dc start {pd}: the precharge state was taken from the all-zero uic point");
        }
        // once the gate capacitor has discharged (the pass element is on), both starts deliver the same charge current
        for t in [1e-4, 1e-3] {
            let (id, iu) = (wave_at(&wd, "@U1[i_chg]", t), wave_at(&wu, "@U1[i_chg]", t));
            assert!(close_rel_floor(iu, id, 1e-6, 1e-6), "cell {vb} V: i_chg at {t} s uic {iu} A, dc {id} A");
        }
    }
    // the 3.05 V case: the terminal sits at 3.0594 V, above vpre 3.0 V, and the charger is in CC (0.09427 A)
    let wu = analysis::tran(&chgctl_cccv(r#"{"v":3.05}"#, true), 1e-3, 2e-6).unwrap();
    assert!(close(wave_at(&wu, "V(bat)", 1e-3), 3.0594, 2e-3), "V(bat) at 1 ms: {}", wave_at(&wu, "V(bat)", 1e-3));
    assert!(close_abs_rel(wave_at(&wu, "@U1[i_chg]", 1e-3), 0.09427, 2e-3, 2e-3), "i_chg at 1 ms: {}", wave_at(&wu, "@U1[i_chg]", 1e-3));
    assert!(close(wave_at(&wu, "@U1[phase]", 1e-3), 1.0, 1e-9), "phase at 1 ms: {}", wave_at(&wu, "@U1[phase]", 1e-3));
}

/// A saturating `xfmr_wdg` core (lp 1 mH, bsat 0.3 T, ae 25 mm^2, knee 4, lsat 0.05) driven by a 12 V step through
/// 1 ohm, 10 ohm load, 1 nF with ic 0 to start from rest. The core flux is an integration state: starting at rest it
/// must be 0, as ngspice's `.tran ... uic` starts the charge `q = lambda(v)` at 0. Both sides saturate at 0.3 T.
#[test]
fn xfmr_wdg_saturating_core_starts_from_rest_with_uic() {
    let c = net_var(
        &[
            ("V1", "vpulse", &["in", "0"], r#"{"v1":0,"v2":12,"delay":0,"rise":1e-7,"fall":1e-7,"width":10,"period":20}"#),
            ("RS", "res", &["in", "p"], r#"{"r":1}"#),
            ("T1", "xfmr_wdg", &["p", "0", "s", "0"], r#"{"lp":0.001,"k":0.999,"sat":1,"bsat":0.3,"ae":2.5e-5,"lsat":0.05,"windings":[{"name":"Pri","pins":["P1","P2"],"turns":[20],"r":0.1,"side":"l"},{"name":"Sec","pins":["S1","S2"],"turns":[20],"r":0.1,"side":"r"}]}"#),
            ("RL", "res", &["s", "0"], r#"{"r":10}"#),
            ("C1", "cap", &["p", "0"], r#"{"c":1e-9,"ic":0}"#),
        ],
        &[("T1", "two")],
    );
    let w = analysis::tran(&c, 2e-3, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    bs_ngspice::require_ngspice!();
    let deck = bs_engine::export::to_spice(&c);
    let ng = bs_ngspice::run_ngspice(&deck, Some(".tran 1e-6 2e-3 0 1e-6 uic")).unwrap_or_else(|e| panic!("ngspice: {}", e.message));
    for t in [1e-5, 5e-5, 1e-4, 2e-4, 1e-3] {
        for name in ["V(p)", "V(s)", "I(V1)"] {
            let (a, want) = (wave_at(&w, name, t), ng_at(&ng, name, t));
            assert!(close_abs_rel(a, want, 2e-3, 2e-3), "{name} at {t} s: engine {a}, ngspice {want}");
        }
    }
    // the core flux runs into saturation (0.3 T) by 20 us and holds there while the primary current climbs with the step
    assert!((wave_at(&w, "@T1[B]", 1e-5) - 0.20116).abs() < 3e-3, "@T1[B] at 10 us: {}", wave_at(&w, "@T1[B]", 1e-5));
    for t in [5e-5, 1e-4, 1e-3] {
        assert!(close_abs_rel(wave_at(&w, "@T1[B]", t), 0.3, 2e-3, 1e-6), "@T1[B] at {t} s: {}", wave_at(&w, "@T1[B]", t));
    }
}

/// A 1 MHz crystal driven through 50 ohm by a 1 V step, 1 nF with ic 0 across the source to start from rest.
/// The motional current and the static capacitance start at 0 (the engine's small start-up kick is negligible here,
/// 1 uA of motional current against a 1 V drive); the exported BVD network runs the same in ngspice.
#[test]
fn xtal_starts_from_rest_with_uic() {
    let c = net_var(
        &[
            ("V1", "vpulse", &["in", "0"], r#"{"v1":0,"v2":1,"delay":0,"rise":1e-7,"fall":1e-7,"width":10,"period":20}"#),
            ("R1", "res", &["in", "a"], r#"{"r":50}"#),
            ("X1", "xtal", &["a", "0"], r#"{"freq":1e6,"esr":40,"c0":3e-12,"cm":7e-15}"#),
            ("C1", "cap", &["in", "0"], r#"{"c":1e-9,"ic":0}"#),
        ],
        &[("X1", "2pin")],
    );
    let w = analysis::tran(&c, 4e-6, 1e-9).unwrap_or_else(|d| panic!("{d:#?}"));
    bs_ngspice::require_ngspice!();
    let deck = bs_engine::export::to_spice(&c);
    let ng = bs_ngspice::run_ngspice(&deck, Some(".tran 1e-9 4e-6 0 1e-9 uic")).unwrap_or_else(|e| panic!("ngspice: {}", e.message));
    for t in [5e-8, 2e-7, 5e-7, 1e-6, 2e-6, 4e-6] {
        for name in ["V(a)", "V(in)", "I(V1)"] {
            let (a, want) = (wave_at(&w, name, t), ng_at(&ng, name, t));
            let (abs, rel) = if name == "I(V1)" { (2e-5, 5e-3) } else { (5e-4, 2e-3) };
            assert!(close_abs_rel(a, want, abs, rel), "{name} at {t} s: engine {a}, ngspice {want}");
        }
    }
}

/// A `cmc` with a fitted impedance table and an inductance curve (1 mH at 0 A down to 0.2 mH at high current, I0 2 A,
/// n 4) driven in common mode by a 10 V step through 1 ohm, 1 nF with ic 0 across the source to start from rest. The
/// saturating cell inductor is an integration state: it starts uncharged in both simulators.
#[test]
fn cmc_saturating_choke_starts_from_rest_with_uic() {
    let cell = |l: f64, f_res: f64, r: f64| (r, l, 1.0 / ((2.0 * PI * f_res).powi(2) * l));
    let truth = (0.05f64, vec![cell(1.5e-6, 200e6, 250.0)], vec![cell(0.4e-3, 5e6, 1200.0), cell(1.5e-6, 70e6, 80.0)]);
    let cz = |c: &(f64, f64, f64), w: f64| {
        let (g, b) = (1.0 / c.0, w * c.2 - 1.0 / (w * c.1));
        let d = g * g + b * b;
        (g / d, -b / d)
    };
    let z_cm = |f: f64| -> f64 {
        let (rdc, zo, zm) = &truth;
        let w = 2.0 * PI * f;
        let (mut re, mut im) = (*rdc, 0.0);
        for c in zo {
            let z = cz(c, w);
            re += z.0;
            im += z.1;
        }
        for c in zm {
            let z = cz(c, w);
            re += 2.0 * z.0;
            im += 2.0 * z.1;
        }
        re.hypot(im)
    };
    let fs: Vec<f64> = (0..30).map(|k| 1e4 * 10f64.powf(k as f64 * 3.0 / 29.0)).collect();
    let rows: Vec<String> = fs.iter().map(|&f| format!("[{f:.6e},{:.9e}]", z_cm(f))).collect();
    let li: Vec<String> = [0.0, 0.25, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 6.0]
        .iter()
        .map(|&i| {
            let x = (i / 2.0f64).abs();
            format!("[{i},{:.9e}]", 0.2e-3 + (1e-3 - 0.2e-3) * (1.0 + x.powi(4)).powf(-1.25))
        })
        .collect();
    let p = format!(r#"{{"dcr":0.05,"zcm":[{}],"lidc":[{}]}}"#, rows.join(","), li.join(","));
    let c = net(&[
        ("V1", "vpulse", &["in", "0"], r#"{"v1":0,"v2":10,"delay":0,"rise":1e-5,"fall":1e-5,"width":1,"period":2}"#),
        ("RS", "res", &["in", "x"], r#"{"r":1}"#),
        ("L1", "cmc", &["x", "0", "x", "0"], &p),
        ("C1", "cap", &["in", "0"], r#"{"c":1e-9,"ic":0}"#),
    ]);
    let w = analysis::tran(&c, 2e-3, 2e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    bs_ngspice::require_ngspice!();
    let deck = bs_engine::export::to_spice(&c);
    let ng = bs_ngspice::run_ngspice(&deck, Some(".tran 2e-6 2e-3 0 2e-6 uic")).unwrap_or_else(|e| panic!("ngspice: {}", e.message));
    for t in [1e-5, 5e-5, 1e-4, 5e-4, 1e-3, 2e-3] {
        for name in ["V(x)", "I(V1)"] {
            let (a, want) = (wave_at(&w, name, t), ng_at(&ng, name, t));
            assert!(close_abs_rel(a, want, 5e-3, 5e-3), "{name} at {t} s: engine {a}, ngspice {want}");
        }
    }
}

/// A brushed DC motor (12 V, 3000 rpm, 1 A stall, L 1 mH) behind a 12 V DC source and a 1 nF capacitor with ic 0:
/// the rotor is a momentum state. A uic start is from rest: 0 rpm at the first points, the current rises as
/// (12 V / R)(1 - exp(-t R / L)) = 0.6988 A at 0.1 ms (back-EMF still small), and it reaches its no-load speed later.
/// A DC start is already at 3000 rpm at t = 0.
#[test]
fn dcmotor_starts_from_rest_with_uic() {
    let mk = |ic: bool| -> Waves {
        let parts: Vec<(&str, &str, &[&str], &str)> = if ic {
            vec![("V1", "vdc", &["p", "0"], r#"{"v":12}"#), ("M1", "dcmotor", &["p", "0"], "{}"), ("C1", "cap", &["p", "0"], r#"{"c":1e-9,"ic":0}"#)]
        } else {
            vec![("V1", "vdc", &["p", "0"], r#"{"v":12}"#), ("M1", "dcmotor", &["p", "0"], "{}")]
        };
        analysis::tran(&net(&parts), 0.3, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let wd = mk(false);
    let wu = mk(true);
    // DC start: at its steady no-load speed from the operating point
    assert!(close(wave_at(&wd, "@M1[rpm]", 1e-6), 3000.0, 1e-6), "dc rpm at 1 us: {}", wave_at(&wd, "@M1[rpm]", 1e-6));
    // uic start: at rest, then the electrical time constant (L / R = 83.3 us) sets the armature current
    assert!(wave_at(&wu, "@M1[rpm]", 1e-5).abs() < 1.0, "uic rpm at 10 us: {}", wave_at(&wu, "@M1[rpm]", 1e-5));
    assert!(wave_at(&wu, "@M1[angle]", 1e-5).abs() < 1e-4, "uic angle at 10 us: {}", wave_at(&wu, "@M1[angle]", 1e-5));
    let tau_e: f64 = 1e-3 / 12.0;
    assert!(close(wave_at(&wu, "I(M1)", 1e-4), 1.0 - (-1e-4 / tau_e).exp(), 3e-3), "uic current at 0.1 ms: {}", wave_at(&wu, "I(M1)", 1e-4));
    // the inrush is near the stall current and the rotor reaches its no-load speed (1 - exp(-6) = 0.9975 at 0.3 s)
    let imax = wave(&wu, "I(M1)").iter().cloned().fold(0.0, f64::max);
    assert!(imax > 0.95 && imax < 1.01, "inrush {imax} A");
    assert!((wave_at(&wu, "@M1[rpm]", 0.3) / 3000.0 - 1.0).abs() < 0.01, "uic rpm at 0.3 s: {}", wave_at(&wu, "@M1[rpm]", 0.3));
}

/// A bipolar stepper with both phases driven at 1 A-equivalent (2.8 V, 2.8 ohm) and a 1 nF capacitor with ic 0: the
/// rotor starts at angle 0 (like the DC operating point's locked rotor) and settles to the electrical equilibrium
/// 45 deg / Nr = 0.9 deg; both starts agree.
#[test]
fn stepper_rotor_starts_at_zero_with_uic() {
    let mk = |ic: bool| {
        let parts: Vec<(&str, &str, &[&str], &str)> = if ic {
            vec![
                ("VA", "vdc", &["a", "0"], r#"{"v":2.8}"#),
                ("VB", "vdc", &["b", "0"], r#"{"v":2.8}"#),
                ("M1", "stepper", &["a", "0", "b", "0"], r#"{"i_rated":1,"r_phase":2.8,"l_phase":0.003,"b":0.02}"#),
                ("C1", "cap", &["a", "0"], r#"{"c":1e-9,"ic":0}"#),
            ]
        } else {
            vec![
                ("VA", "vdc", &["a", "0"], r#"{"v":2.8}"#),
                ("VB", "vdc", &["b", "0"], r#"{"v":2.8}"#),
                ("M1", "stepper", &["a", "0", "b", "0"], r#"{"i_rated":1,"r_phase":2.8,"l_phase":0.003,"b":0.02}"#),
            ]
        };
        analysis::tran(&net(&parts), 20e-3, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    // both starts hold the rotor at 0 at the first point (the drive current takes about L/R to build)
    assert!(wave_at(&wu, "@M1[angle]", 1e-6).abs() < 1e-3, "uic angle at 1 us: {}", wave_at(&wu, "@M1[angle]", 1e-6));
    assert!(wave_at(&wd, "@M1[angle]", 1e-6).abs() < 1e-3, "dc angle at 1 us: {}", wave_at(&wd, "@M1[angle]", 1e-6));
    // both settle at the half-step equilibrium of A+ B+ (45 deg electrical = 0.9 deg mechanical), where 2-phase torque is
    // kt sqrt(2) i; the damping b = 0.02 settles it inside the 20 ms window. (At 5 ms the dc start is still ahead: its
    // winding currents are at 1 A at the operating point, while the uic start builds them through L / R = 1.07 ms.)
    for (w, what) in [(&wd, "dc"), (&wu, "uic")] {
        let a = wave_at(w, "@M1[angle]", 20e-3);
        assert!((a - 0.9).abs() < 0.05, "{what} angle at 20 ms: {a}, want 0.9");
    }
    assert!(close(wave_at(&wu, "@M1[angle]", 20e-3), wave_at(&wd, "@M1[angle]", 20e-3), 5e-3), "angle at 20 ms: uic {}, dc {}", wave_at(&wu, "@M1[angle]", 20e-3), wave_at(&wd, "@M1[angle]", 20e-3));
}

/// A BLDC with Hall sensors and a 5 V supply through 1 kOhm (the hall supply draws 5 mA), 1 nF with ic 0 on the
/// supply: at rest the rotor is at theta = 0, so the hall outputs are the pattern of theta = 0 (a and b on, c off)
/// and the supply is 0.336 V: the uic start agrees with the DC operating point at every point.
#[test]
fn bldc_hall_state_at_rest_matches_the_dc_start_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("V5", "vdc", &["p5", "0"], r#"{"v":5}"#),
            ("RS", "res", &["p5", "hs"], r#"{"r":1000}"#),
            ("RA", "res", &["p5", "ha"], r#"{"r":10e3}"#),
            ("RB", "res", &["p5", "hb"], r#"{"r":10e3}"#),
            ("RC", "res", &["p5", "hc"], r#"{"r":10e3}"#),
            ("RU", "res", &["u", "0"], r#"{"r":1000}"#),
            ("RV", "res", &["vv", "0"], r#"{"r":1000}"#),
            ("RW", "res", &["w", "0"], r#"{"r":1000}"#),
            ("M1", "bldc", &["u", "vv", "w", "ha", "hb", "hc", "hs", "0"], "{}"),
        ];
        if ic {
            v.push(("C1", "cap", &["p5", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net_var(&v, &[("M1", "hall")]), 2e-4, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    for t in [1e-7, 1e-6, 1e-5, 1e-4, 2e-4] {
        for name in ["V(ha)", "V(hb)", "V(hc)", "V(hs)"] {
            let (a, want) = (wave_at(&wu, name, t), wave_at(&wd, name, t));
            assert!(close(a, want, 1e-5), "{name} at {t} s: uic {a}, dc {want}");
        }
    }
    // rotor at theta = 0: halls a and b on (50 ohm against 10 kOhm pull-up), c off; supply: (5 - hs)/1k = 5m tanh(hs/0.2)
    assert!(close(wave_at(&wu, "V(ha)", 1e-6), 5.0 * 50.0 / 10050.0, 1e-5), "ha {}", wave_at(&wu, "V(ha)", 1e-6));
    assert!(close(wave_at(&wu, "V(hb)", 1e-6), 5.0 * 50.0 / 10050.0, 1e-5), "hb {}", wave_at(&wu, "V(hb)", 1e-6));
    assert!(wave_at(&wu, "V(hc)", 1e-6) > 4.99, "hc {}", wave_at(&wu, "V(hc)", 1e-6));
    let (mut lo, mut hi) = (0.0f64, 5e-3f64);
    for _ in 0..200 {
        let i = 0.5 * (lo + hi);
        if 5e-3 * ((5.0 - 1000.0 * i) / 0.2).tanh() > i {
            lo = i;
        } else {
            hi = i;
        }
    }
    let i = 0.5 * (lo + hi);
    assert!(close(wave_at(&wu, "V(hs)", 1e-6), 5.0 - 1000.0 * i, 1e-5), "hs {} V, want {} V", wave_at(&wu, "V(hs)", 1e-6), 5.0 - 1000.0 * i);
}

/// A gate driver (low side, 5 V input high, 12 V supply) with a 1 nF capacitor with ic 0 on the supply: at the
/// all-zero uic point VDD and IN are 0, so the output is off and turns on after its propagation delay (20 ns) from
/// the first solved point; a DC start is already on.
#[test]
fn gate_driver_starts_off_then_turns_on_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("VD", "vdc", &["vdd", "0"], r#"{"v":12}"#),
            ("VI", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "gatedrv", &["in", "vdd", "0", "g"], r#"{"src_a":4,"snk_a":4}"#),
            ("R1", "res", &["g", "0"], r#"{"r":1e5}"#),
        ];
        if ic {
            v.push(("C1", "cap", &["vdd", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net(&v), 3e-6, 1e-9).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    assert!(wave_at(&wd, "V(g)", 1e-9) > 11.9, "dc output at 1 ns: {}", wave_at(&wd, "V(g)", 1e-9));
    assert!(wave_at(&wu, "V(g)", 1e-9) < 0.1, "uic output at 1 ns: {}", wave_at(&wu, "V(g)", 1e-9));
    // tpd 20 ns + 5 ns edge: on at 200 ns
    assert!(wave_at(&wu, "V(g)", 2e-7) > 11.9, "uic output at 200 ns: {}", wave_at(&wu, "V(g)", 2e-7));
    assert!(wave_at(&wu, "V(g)", 3e-6) > 11.9, "uic output at 3 us: {}", wave_at(&wu, "V(g)", 3e-6));
}

/// A supervisor (reset, vth 2.93 V, delay 0.2 ms) on 3.3 V with a 1 nF capacitor with ic 0 on VIN: at the all-zero
/// uic point the supply is 0, so it asserts reset and releases it 0.2 ms after the first solved point; a DC start
/// has the supply up already and releases reset at t = 0.
#[test]
fn supervisor_holds_reset_for_its_delay_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("V1", "vdc", &["vin", "0"], r#"{"v":3.3}"#),
            ("U1", "supervisor", &["vin", "0", "out"], r#"{"vth":2.93,"delay":2e-4}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1e5}"#),
        ];
        if ic {
            v.push(("C1", "cap", &["vin", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net(&v), 5e-4, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    assert!(wave_at(&wd, "V(out)", 1e-8) > 3.2, "dc output at 10 ns: {}", wave_at(&wd, "V(out)", 1e-8));
    assert!(wave_at(&wu, "V(out)", 1e-8) < 0.05, "uic output at 10 ns: {}", wave_at(&wu, "V(out)", 1e-8));
    assert!(wave_at(&wu, "V(out)", 1.99e-4) < 0.05, "uic output at 199 us: {}", wave_at(&wu, "V(out)", 1.99e-4));
    assert!(wave_at(&wu, "V(out)", 2.02e-4) > 3.2, "uic output at 202 us: {}", wave_at(&wu, "V(out)", 2.02e-4));
}

/// An oscillator module (xo, 1 MHz, startup 2 us, EN high, 3 V3) with a 1 nF capacitor with ic 0 on VDD: at the
/// all-zero point VDD is 0 and the module is off; it starts 2 us after the first solved point. A DC start runs from
/// t = 0. Both share the same phase by 2.1 us (the first rise at 2 us).
#[test]
fn xo_waits_its_startup_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("V1", "vdc", &["vdd", "0"], r#"{"v":3.3}"#),
            ("VE", "vdc", &["en", "0"], r#"{"v":3.3}"#),
            ("X1", "xo", &["en", "0", "out", "vdd"], r#"{"freq":1e6,"startup":2e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":10e3}"#),
        ];
        if ic {
            v.push(("C1", "cap", &["vdd", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net_var(&v, &[("X1", "xo")]), 5e-6, 1e-8).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    assert!(wave_at(&wd, "V(out)", 1e-8) > 3.2, "dc output at 10 ns: {}", wave_at(&wd, "V(out)", 1e-8));
    assert!(wave_at(&wu, "V(out)", 1e-8) < 0.05, "uic output at 10 ns: {}", wave_at(&wu, "V(out)", 1e-8));
    // the first rise is at the startup time (2 us) plus the module's edge
    let up = rising_crossings(&wu, "V(out)", 1.65);
    let t0 = up.first().copied().unwrap_or_else(|| panic!("no rise in the uic run"));
    assert!(t0 > 2e-6 - 1e-8 && t0 < 2e-6 + 2e-8, "uic first rise at {t0} s, want 2 us");
}

/// A voltage-mode `pwmctl` buck (12 V -> 5 V, 100 kHz, soft start 1 ms) with a 1 nF capacitor with ic 0 on VIN: at
/// the all-zero point the supply is 0 and the controller is off; it starts from the first solved point, so its
/// soft start and output follow the DC start's power-up trajectory (within 1 mV at 0.3 ms).
#[test]
fn pwmctl_soft_start_with_uic_matches_the_dc_start() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "pwmctl", &["in", "0", "fb", "comp", "0", "gate", "", "", ""], r#"{"fsw":1e5,"vref":0.8}"#),
            ("S1", "vswitch", &["in", "sw", "gate", "0"], r#"{"ron":0.05,"roff":1e7,"von":6,"voff":5}"#),
            ("D1", "diode", &["0", "sw"], r#"{"is":1e-8,"n":1.2}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":47e-6}"#),
            ("C2", "cap", &["out", "0"], r#"{"c":100e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":5}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":52500}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ];
        if ic {
            v.push(("C1", "cap", &["in", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net_var(&v, &[("U1", "vmode")]), 3e-4, 1e-7).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    assert!(wave_at(&wu, "V(gate)", 1e-8) < 0.1, "uic gate at 10 ns: {}", wave_at(&wu, "V(gate)", 1e-8));
    assert!(wave_at(&wu, "@U1[vref]", 1e-8) < 1e-4, "uic vref at 10 ns: {}", wave_at(&wu, "@U1[vref]", 1e-8));
    for t in [1e-4, 3e-4] {
        let (a, want) = (wave_at(&wu, "V(out)", t), wave_at(&wd, "V(out)", t));
        assert!(close(a, want, 1e-3), "V(out) at {t} s: uic {a}, dc {want}");
    }
}

/// A solenoid (12 V, 24 ohm, 20 mH open / 60 mH closed, 5 mm stroke) on a DC source with a 1 nF capacitor with ic 0:
/// the plunger is a mechanical state. A uic start has it out (0 mm) and it pulls in after the current reaches
/// i_pull 0.35 A; a DC start is already in (5 mm at the operating point).
#[test]
fn solenoid_starts_out_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![("V1", "vdc", &["p", "0"], r#"{"v":12}"#), ("L1", "solenoid", &["p", "0"], "{}")];
        if ic {
            v.push(("C1", "cap", &["p", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net(&v), 0.06, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    assert!(close(wave_at(&wd, "@L1[state]", 1e-9), 1.0, 1e-9), "dc state at 1 ns: {}", wave_at(&wd, "@L1[state]", 1e-9));
    assert!(wave_at(&wu, "@L1[x]", 1e-5).abs() < 1e-6, "uic plunger at 10 us: {}", wave_at(&wu, "@L1[x]", 1e-5));
    assert!(close(wave_at(&wu, "@L1[state]", 1e-5), 0.0, 1e-9), "uic state at 10 us: {}", wave_at(&wu, "@L1[state]", 1e-5));
    // i_pull 0.35 A is reached at -l_out/r ln(1 - 0.35*24/12) = 0.755 ms; t_move 10 ms later the plunger is in
    assert!(close(wave_at(&wu, "@L1[state]", 0.05), 1.0, 1e-9), "uic state at 50 ms: {}", wave_at(&wu, "@L1[state]", 0.05));
    assert!(close(wave_at(&wu, "@L1[x]", 0.05), 5.0, 1e-6), "uic plunger at 50 ms: {}", wave_at(&wu, "@L1[x]", 0.05));
}

/// An analog servo (5 V, 2 ms pulse from t = 0, 600 deg/s) with a 1 nF capacitor with ic 0 on VCC: at the all-zero
/// point the servo is unpowered (idle current 0.2 i_idle) and its input is low; the first solved point powers it and
/// starts the pulse at t ~ 0, so the horn follows the same 90 -> 180 deg sweep as from the DC start (where the input is
/// already high at the operating point).
#[test]
fn servo_starts_unpowered_and_follows_its_pulse_with_uic() {
    let mk = |ic: bool| -> Waves {
        let parts: Vec<(&str, &str, &[&str], &str)> = if ic {
            vec![
                ("VS", "vpulse", &["sig", "0"], r#"{"v1":0,"v2":5,"delay":0,"rise":1e-6,"fall":1e-6,"width":2e-3,"period":20e-3}"#),
                ("V5", "vdc", &["vcc", "0"], r#"{"v":5}"#),
                ("M1", "servo", &["sig", "vcc", "0"], "{}"),
                ("C1", "cap", &["vcc", "0"], r#"{"c":1e-9,"ic":0}"#),
            ]
        } else {
            vec![
                ("VS", "vpulse", &["sig", "0"], r#"{"v1":0,"v2":5,"delay":0,"rise":1e-6,"fall":1e-6,"width":2e-3,"period":20e-3}"#),
                ("V5", "vdc", &["vcc", "0"], r#"{"v":5}"#),
                ("M1", "servo", &["sig", "vcc", "0"], "{}"),
            ]
        };
        analysis::tran(&net_var(&parts, &[("M1", "analog")]), 0.5, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let wd = mk(false);
    let wu = mk(true);
    // the input is a 2 ms pulse: before its fall the horn has not moved, from either start
    assert!(close(wave_at(&wu, "@M1[angle]", 1e-4), 90.0, 1e-9), "uic angle at 0.1 ms: {}", wave_at(&wu, "@M1[angle]", 1e-4));
    assert!(close(wave_at(&wd, "@M1[angle]", 1e-4), 90.0, 1e-9), "dc angle at 0.1 ms: {}", wave_at(&wd, "@M1[angle]", 1e-4));
    // the supply current is the powered idle 6 mA after the first point (the zero point had the unpowered idle 1.2 mA)
    assert!(close(wave_at(&wu, "I(V5)", 1e-6), -6e-3, 1e-6), "uic idle current at 1 us: {}", wave_at(&wu, "I(V5)", 1e-6));
    let (ad, au) = (wave_at(&wd, "@M1[angle]", 0.1), wave_at(&wu, "@M1[angle]", 0.1));
    assert!(au > 120.0 && au < 150.0, "uic angle at 0.1 s: {au}");
    assert!(close(au, ad, 1e-3), "angle at 0.1 s: uic {au}, dc {ad}");
    for (w, what) in [(&wd, "dc"), (&wu, "uic")] {
        let a = wave_at(w, "@M1[angle]", 0.5);
        assert!((a - 180.0).abs() < 0.5, "{what} angle at 0.5 s: {a}");
    }
}

/// An incremental encoder at detent 1 with 20 pulses and 40 detents (electrical position 0.5 cycle): both contacts
/// closed. A uic start takes the contacts from the configured position, the same as the DC operating point.
#[test]
fn encoder_contacts_match_the_dc_start_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("V5", "vdc", &["p", "0"], r#"{"v":5}"#),
            ("RA", "res", &["p", "a"], r#"{"r":10e3}"#),
            ("RB", "res", &["p", "b"], r#"{"r":10e3}"#),
            ("E1", "encoder", &["a", "0", "b"], r#"{"ppr":20,"detents":40,"pos":1}"#),
        ];
        if ic {
            v.push(("C1", "cap", &["p", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net(&v), 1e-4, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    for t in [1e-8, 1e-6, 1e-4] {
        for name in ["V(a)", "V(b)"] {
            let (a, want) = (wave_at(&wu, name, t), wave_at(&wd, name, t));
            assert!(close(a, want, 1e-5), "{name} at {t} s: uic {a}, dc {want}");
            // the contact is closed (2 ohm against 10 kOhm): low, not the 5 V pull-up
            assert!(wave_at(&wu, name, t) < 0.1, "{name} at {t} s: {} (contact should be closed)", wave_at(&wu, name, t));
        }
    }
}

/// An H-bridge (in1_in2, 12 V, 0.5 ohm legs, 11 ohm load) with IN1 high and IN2 low and a 1 nF capacitor with ic 0
/// on VM: at the all-zero point VM is 0 so the bridge is off; it turns on after the dead time (200 ns) and by 5 us
/// delivers the same load current as a DC start (12 V / 12 ohms = 1 A).
#[test]
fn hbridge_starts_off_then_switches_with_uic() {
    let mk = |ic: bool| {
        let mut v: Vec<(&str, &str, &[&str], &str)> = vec![
            ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
            ("V1", "vdc", &["in1", "0"], r#"{"v":3.3}"#),
            ("U1", "hbridge", &["vm", "0", "in1", "0", "o1", "o2"], r#"{"rds_on":0.5}"#),
            ("RL", "res", &["o1", "o2"], r#"{"r":11}"#),
        ];
        if ic {
            v.push(("C1", "cap", &["vm", "0"], r#"{"c":1e-9,"ic":0}"#));
        }
        analysis::tran(&net_var(&v, &[("U1", "in1_in2")]), 1e-5, 1e-8).unwrap_or_else(|d| panic!("{d:#?}"))
    };
    let (wd, wu) = (mk(false), mk(true));
    let i_load = |w: &Waves, t: f64| (wave_at(w, "V(o1)", t) - wave_at(w, "V(o2)", t)) / 11.0;
    assert!(close(i_load(&wd, 1e-8), 1.0, 1e-3), "dc load current at 10 ns: {}", i_load(&wd, 1e-8));
    assert!(i_load(&wu, 1e-8).abs() < 0.01, "uic load current at 10 ns: {}", i_load(&wu, 1e-8));
    assert!(close(i_load(&wu, 5e-6), 1.0, 1e-3), "uic load current at 5 us: {}", i_load(&wu, 5e-6));
    assert!(close(i_load(&wu, 1e-5), i_load(&wd, 1e-5), 1e-3), "load current at 10 us: uic {}, dc {}", i_load(&wu, 1e-5), i_load(&wd, 1e-5));
}
