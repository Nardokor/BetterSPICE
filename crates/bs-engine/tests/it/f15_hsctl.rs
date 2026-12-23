//! `hsctl`: external-FET power-path controllers - hot-swap (turn-on, current limit, fault timer, power good) and
//! ideal-diode (forward drop, reverse blocking, forward-drop flag).
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);

const HOT: &str = r#"{"ig_on":20e-6,"ig_off":2e-3,"ig_flt":80e-3,"r_off":1.0,"vg_max":16.8,"vcl":0.05,"k_cl":0.054,"iq":1e-3,"iq_off":30e-6,"v_en":1.6,"v_en_hys":0.1,"v_ovlo":0,"v_por":0,"it_chg":6e-6,"it_dis":6e-3,"v_timer":2.0,"v_timer_rst":0.3,"i_sense":0,"pgd_src":0,"pgd_low":0,"v_pgd":1.17,"retry":0,"timer_src":0}"#;

fn hot_bench(en: &str, load: &str, u: &str) -> Circuit {
    let parts: Vec<P> = vec![
        ("V1", "vdc", &["vin", "0"], r#"{"v":12}"#),
        ("CIN", "cap", &["vin", "0"], r#"{"c":10e-6}"#),
        ("RCTRL", "res", &["vin", "vinc"], r#"{"r":0.1}"#),
        ("RSNS", "res", &["vin", "sense"], r#"{"r":0.02}"#),
        ("M1", "nmos", &["sense", "gate", "out"], r#"{"vto":1.8,"kp":30,"lambda":0.01,"bodyDiode":1}"#),
        ("CGATE", "cap", &["gate", "out"], r#"{"c":2.2e-9}"#),
        ("COUT", "cap", &["out", "0"], r#"{"c":100e-6}"#),
        ("RLOAD", "res", &["out", "0"], load),
        ("RTOP", "res", &["out", "fb"], r#"{"r":100e3}"#),
        ("RBOT", "res", &["fb", "0"], r#"{"r":12e3}"#),
        ("CTIMER", "cap", &["timer", "0"], r#"{"c":47e-9}"#),
        ("RPGD", "res", &["pgd", "vinc"], r#"{"r":100e3}"#),
        ("VEN", "vpulse", &["en", "0"], en),
        ("U1", "hsctl:hotswap", &["vinc", "0", "gate", "sense", "out", "en", "timer", "pgd", "fb", "0", "0"], u),
    ];
    net(&parts)
}

#[test]
fn hotswap_turn_on_current_limit_and_power_good() {
    // EN steps 0 -> 3.3 V at 0.2 ms; R_sense 20 mOhm, limit 50 mV -> 2.5 A; load 10 Ohm (1.2 A)
    let c = hot_bench(r#"{"v1":0,"v2":3.3,"delay":0.2e-3,"rise":1e-6,"width":5e-3,"period":10}"#, r#"{"r":10}"#, HOT);
    let w = analysis::tran(&c, 4e-3, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // off before the enable: gate at ground, output at zero
    assert!(wave_at(&w, "V(out)", 0.1e-3) < 0.05, "off out {}", wave_at(&w, "V(out)", 0.1e-3));
    assert!(wave_at(&w, "V(gate)", 0.1e-3) < 0.5, "off gate {}", wave_at(&w, "V(gate)", 0.1e-3));
    // power good (active high, FB 1.17 V -> 10.9 V): pulled low while off, released when the output is up
    assert!(wave_at(&w, "V(pgd)", 0.1e-3) < 1.0, "pgd off {}", wave_at(&w, "V(pgd)", 0.1e-3));
    assert!(wave_at(&w, "V(pgd)", 3.8e-3) > 11.0, "pgd on {}", wave_at(&w, "V(pgd)", 3.8e-3));
    // in-rush is held by the current-limit loop at vcl/R = 2.5 A (an un-limited FET would pass over 6 A)
    let is = wave(&w, "I(RSNS)");
    let peak = is.iter().cloned().fold(0.0, f64::max);
    assert!(peak > 2.2 && peak < 2.9, "in-rush peak {peak}");
    // steady state: output at the input less the shunt and the FET drop; load current 1.2 A
    assert!(close(wave_at(&w, "V(out)", 3.8e-3), 11.96, 0.05), "on out {}", wave_at(&w, "V(out)", 3.8e-3));
    let i_end = wave_at(&w, "I(RSNS)", 3.8e-3);
    assert!(close(i_end, 1.2, 0.05), "load current {i_end}");
    // the gate is driven to V(OUT) + vg_max and the low end of the ramp was near the threshold
    assert!(close(wave_at(&w, "V(gate)", 3.8e-3) - wave_at(&w, "V(out)", 3.8e-3), 16.8, 0.15), "vgs {}", wave_at(&w, "V(gate)", 3.8e-3) - wave_at(&w, "V(out)", 3.8e-3));
}

#[test]
fn hotswap_fault_timer_turns_the_gate_off() {
    // overload 1 Ohm (12 A asked) -> current limit 2.5 A -> TIMER 47 nF charged at 6 uA reaches 2 V in 15.7 ms; use
    // a 2 nF timer so the trip lands inside a short run: 2 V * 2 nF / 6 uA = 0.67 ms.
    let parts: Vec<P> = vec![
        ("V1", "vdc", &["vin", "0"], r#"{"v":12}"#),
        ("RCTRL", "res", &["vin", "vinc"], r#"{"r":0.1}"#),
        ("RSNS", "res", &["vin", "sense"], r#"{"r":0.02}"#),
        ("M1", "nmos", &["sense", "gate", "out"], r#"{"vto":1.8,"kp":30,"lambda":0.01,"bodyDiode":1}"#),
        ("CGATE", "cap", &["gate", "out"], r#"{"c":2.2e-9}"#),
        ("COUT", "cap", &["out", "0"], r#"{"c":100e-6}"#),
        ("RLOAD", "res", &["out", "0"], r#"{"r":1}"#),
        ("RTOP", "res", &["out", "fb"], r#"{"r":100e3}"#),
        ("RBOT", "res", &["fb", "0"], r#"{"r":12e3}"#),
        ("CTIMER", "cap", &["timer", "0"], r#"{"c":2e-9}"#),
        ("RPGD", "res", &["pgd", "vinc"], r#"{"r":100e3}"#),
        ("VEN", "vpulse", &["en", "0"], r#"{"v1":0,"v2":3.3,"delay":0.1e-3,"rise":1e-6,"width":5e-3,"period":10}"#),
        ("U1", "hsctl:hotswap", &["vinc", "0", "gate", "sense", "out", "en", "timer", "pgd", "fb", "0", "0"], HOT),
    ];
    let w = analysis::tran(&net(&parts), 3e-3, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // current limit is active early on: the shunt voltage sits near 50 mV
    let vs = wave(&w, "V(vin)");
    let vsn = wave(&w, "V(sense)");
    let n = vs.len();
    let k = (0..n).find(|&i| w.t[i] > 0.55e-3).unwrap_or(n - 1);
    assert!(vs[k] - vsn[k] > 0.045 && vs[k] - vsn[k] < 0.065, "not in current limit at 0.55 ms: {}", vs[k] - vsn[k]);
    assert!(close(wave_at(&w, "I(RSNS)", 0.55e-3), 2.52, 0.12), "limit current {}", wave_at(&w, "I(RSNS)", 0.55e-3));
    // the timer trips and the gate is pulled down: output collapses; the fault latches (retry 0) until EN is released
    assert!(wave_at(&w, "V(timer)", 0.6e-3) > 0.5, "timer {}", wave_at(&w, "V(timer)", 0.6e-3));
    assert!(wave_at(&w, "V(out)", 1.8e-3) < 0.5, "output after fault {}", wave_at(&w, "V(out)", 1.8e-3));
    assert!(wave_at(&w, "V(gate)", 1.8e-3) < 0.5, "gate after fault {}", wave_at(&w, "V(gate)", 1.8e-3));
    // fault latch: still off later, the timer discharged
    assert!(wave_at(&w, "V(out)", 2.8e-3) < 0.5, "latch {}", wave_at(&w, "V(out)", 2.8e-3));
    assert!(wave_at(&w, "V(timer)", 2.8e-3) < 0.5, "timer reset {}", wave_at(&w, "V(timer)", 2.8e-3));
}

#[test]
fn ideal_diode_forward_drop_and_reverse_blocking() {
    // 12 V input ramps in at 0.05 ms and collapses at 1.001 ms; VS stays at 12 V; 10 Ohm load + 100 uF
    let u = r#"{"ig_on":32e-6,"ig_off":1.0,"r_off":1.5,"vg_max":18.0,"iq":102e-6,"iq_off":0,"v_en":1.47,"v_en_hys":0.16,"v_por":4.8,"v_rev":0.027,"v_rev_hys":0.010,"v_fwd":0.020,"k_fb":0.050,"i_fb_max":50e-6}"#;
    let parts: Vec<P> = vec![
        ("V1", "vpwl", &["in", "0"], r#"{"points":[[0,0],[0.05e-3,12],[1.0e-3,12],[1.001e-3,0]]}"#),
        ("CIN", "cap", &["in", "0"], r#"{"c":10e-6}"#),
        ("VS", "vdc", &["vs", "0"], r#"{"v":12}"#),
        ("VOFF", "vdc", &["off", "0"], r#"{"v":0}"#),
        ("M1", "nmos", &["out", "gate", "in"], r#"{"vto":1.8,"kp":30,"lambda":0.01,"bodyDiode":1}"#),
        ("CGATE", "cap", &["gate", "in"], r#"{"c":1e-9}"#),
        ("COUT", "cap", &["out", "0"], r#"{"c":100e-6}"#),
        ("RLOAD", "res", &["out", "0"], r#"{"r":10}"#),
        ("U1", "hsctl:ideal_diode", &["vs", "0", "gate", "in", "out", "off", "0", "0", "0", "0", "0"], u),
    ];
    let w = analysis::tran(&net(&parts), 1.4e-3, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // forward: the gate is up and the output sits 20 mV below the input at 1.2 A
    let vin = wave_at(&w, "V(in)", 0.9e-3);
    let vout = wave_at(&w, "V(out)", 0.9e-3);
    assert!(close(vin - vout, 0.020, 0.012), "forward drop {} at {vin} -> {vout}", vin - vout);
    assert!(wave_at(&w, "V(gate)", 0.9e-3) - vin > 3.0, "gate on {}", wave_at(&w, "V(gate)", 0.9e-3));
    // reverse: the input is at 0 V, the output holds, and the FET blocks the reverse current
    let io = wave(&w, "I(V1)");
    let rev = (0..io.len()).filter(|&i| w.t[i] > 1.05e-3).map(|i| io[i].abs()).fold(0.0, f64::max);
    assert!(rev < 1e-3, "reverse current {rev}");
    assert!(wave_at(&w, "V(out)", 1.2e-3) > 9.0, "output held {}", wave_at(&w, "V(out)", 1.2e-3));
    assert!(wave_at(&w, "V(gate)", 1.1e-3) < 0.2, "gate off {}", wave_at(&w, "V(gate)", 1.1e-3));
}

#[test]
fn hotswap_operating_point_is_regular_and_live_start_is_quiet() {
    // the LM5060-shaped bench (VIN 12 V, 0 V source in series with VIN, 33 kOhm VIN to SENSE, NFET drain VIN and
    // source OUT, 1 nF gate capacitor, 100 uF and 10 Ohm output, 47 nF timer, nPGD pull-up, OVP grounded): the
    // operating point must solve without a gmin shunt and the live start must run four cases with no diagnostic.
    // The gate node is held by the 100 MOhm gate-source bleed, the timer by its 100 MOhm bleed and upper clamp.
    let u = r#"{"ig_on":24e-6,"ig_off":2.2e-3,"ig_flt":80e-3,"r_off":1.0,"vg_max":16.83,"vcl":0.0,"k_cl":0.0,"iq":1400e-6,"iq_off":9e-6,"v_en":1.594,"v_en_hys":0.1,"v_ovlo":2.0,"v_por":5.1,"it_chg":6.01e-6,"it_norm":0.0,"it_dis":6e-3,"v_timer":2.0,"v_timer_rst":0.3,"i_sense":16e-6,"pgd_src":1.0,"v_pgd":0.0,"pgd_low":1.0,"retry":0.0,"timer_src":1.0,"r_pgd_on":1.0,"r_pgd_off":100e6}"#;
    for (en, on) in [(0.0_f64, false), (3.3, true)] {
        let e = format!(r#"{{"v":{en}}}"#);
        let parts: Vec<P> = vec![
            ("V1", "vdc", &["vin", "0"], r#"{"v":12}"#),
            ("VCTRL", "vdc", &["vin", "vinc"], r#"{"v":0}"#),
            ("CIN", "cap", &["vin", "0"], r#"{"c":10e-6}"#),
            ("RS", "res", &["vin", "sense"], r#"{"r":33e3}"#),
            ("M1", "nmos", &["vin", "gate", "out"], r#"{"vto":1.8,"kp":30,"lambda":0.01,"bodyDiode":1}"#),
            ("CGATE", "cap", &["gate", "out"], r#"{"c":1e-9}"#),
            ("COUT", "cap", &["out", "0"], r#"{"c":100e-6}"#),
            ("RLOAD", "res", &["out", "0"], r#"{"r":10}"#),
            ("CTIMER", "cap", &["timer", "0"], r#"{"c":47e-9}"#),
            ("RPGD", "res", &["pgd", "vinc"], r#"{"r":100e3}"#),
            ("VEN", "vdc", &["en", "0"], &e),
            ("U1", "hsctl:hotswap", &["vinc", "0", "gate", "sense", "out", "en", "timer", "pgd", "0", "0", "0"], u),
        ];
        let c = net(&parts);
        let op = analysis::op(&c).expect("operating point");
        let w: Vec<String> = op.diags.iter().map(|d| format!("{}: {}", d.code, d.message)).collect();
        assert!(w.is_empty(), "en {en}: operating point diagnostics: {w:?}");
        let mut live = bs_engine::Live::new_with(&c, &analysis::SimOptions { rescue: false, ..Default::default() }).expect("live start");
        let mut diags = vec![];
        for _ in 0..40 {
            let rep = live.advance(2.4e-3 / 40.0, 200.0);
            diags.extend(rep.diags.iter().map(|d| format!("{}: {}", d.code, d.message)));
            assert!(!rep.stopped, "en {en}: the live run stopped");
        }
        assert!(diags.is_empty(), "en {en}: live diagnostics: {diags:?}");
        let f = live.frame();
        let v = |n: &str| f.node_v[f.net_names.iter().position(|x| x == n).expect(n)];
        let (out, gate, pgd) = (v("out"), v("gate"), v("pgd"));
        if on {
            assert!((out - 12.0).abs() < 0.05, "on: out {out}");
            assert!(gate - out > 15.0, "on: gate {gate} out {out}");
            assert!(pgd < 0.5, "on: nPGD {pgd} must be low");
        } else {
            assert!(out < 0.05, "off: out {out}");
            assert!(gate < 0.5, "off: gate {gate}");
            assert!(pgd > 10.0, "off: nPGD {pgd} must be released");
        }
    }
}
