//! The loss model of MOSFET, IGBT and diode (devices/loss.rs): the switching loss of a converter is the datasheet
//! energy per cycle, scaled with the switched current and voltage, times the frequency.
//!
//! Every expected number is worked out here from the circuit (inductor volt-second balance), not read from the engine.

use bs_engine::analysis::{tran_with, SimOptions};
use bs_engine::measure::{eval, Data, MeasureDef};
use bs_engine::{load, Live};
use bs_engine::types::Waves;

/// (value at the end) - (value at `t0`) of a series, per second.
fn slope(w: &Waves, name: &str, t0: f64) -> f64 {
    let s = w.get(name).unwrap_or_else(|| panic!("no {name}"));
    let k = w.t.iter().position(|&t| t >= t0).unwrap();
    let n = w.t.len() - 1;
    (s.values[n] - s.values[k]) / (w.t[n] - w.t[k])
}
fn last(w: &Waves, name: &str) -> f64 {
    *w.get(name).unwrap_or_else(|| panic!("no {name}")).values.last().unwrap()
}
fn close(what: &str, got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= rel * want.abs(), "{what}: got {got:e}, expected {want:e} ({:.3} %)", 100.0 * (got / want - 1.0));
}

const MOS: &str = r#""loss_model":1,"lm_ron":0.02,"lm_eon":4e-5,"lm_eoff":3e-5,"lm_vf":1.0,"lm_err":1e-5,"lm_itest":10,"lm_vtest":50,"vto":3"#;
const DIO: &str = r#""loss_model":1,"lm_vf":0.8,"lm_err":2e-5,"lm_itest":10,"lm_vtest":50"#;

/// 48 V buck, 100 kHz, duty 0.25 (2.5 us on), 100 uH, the output held at `vout` by a source so the current settles at
/// once: an ideal current-mode working point. The gate crosses 3 V (on) and 2.7 V (off) 2.5 us apart. `io` sets the starting inductor current.
fn buck(io: f64, vout: f64) -> String {
    format!(
        r#"{{"bsc":1,"name":"buck","parts":[
        {{"id":"VIN","type":"vdc","pins":[[0,0],[0,10]],"p":{{"v":48}}}},
        {{"id":"M1","type":"nmos","variant":"power","pins":[[0,0],[4,2],[8,0]],"p":{{{MOS}}}}},
        {{"id":"VG","type":"vpulse","pins":[[4,2],[8,0]],"p":{{"v1":0,"v2":12,"delay":0,"rise":1e-8,"fall":1e-8,"width":2.48475e-6,"period":1e-5}}}},
        {{"id":"D1","type":"diode","variant":"fast","pins":[[0,10],[8,0]],"p":{{{DIO}}}}},
        {{"id":"L1","type":"ind","pins":[[8,0],[14,0]],"p":{{"l":1e-4,"ic":{io}}}}},
        {{"id":"VO","type":"vdc","pins":[[14,0],[14,10]],"p":{{"v":{vout}}}}},
        {{"id":"G","type":"gnd","pins":[[0,10]]}},{{"id":"G2","type":"gnd","pins":[[14,10]]}}],"wires":[],"labels":[]}}"#
    )
}

fn run(json: &str, stop: f64, step: f64) -> Waves {
    let c = load(json).unwrap();
    // the inductor's `ic` starts the run without an operating point
    tran_with(&c, stop, step, &SimOptions::default()).unwrap()
}

/// The tracker's proof: P_sw = (Eon + Eoff) f and P_rr = Err f, scaled, against the hand calculation; the same at a
/// quarter of the step.
#[test]
fn a_buck_loses_energy_per_cycle_times_frequency() {
    // duty and the output voltage that balances the volt-seconds at about 10 A
    let (vin, f, ton, l) = (48.0, 1e5, 2.5e-6, 1e-4);
    let (ron, vd) = (0.02, 0.8);
    let vout = (ton * f) * (vin - ron * 10.0) - (1.0 - ton * f) * vd;
    // up slope during the on time: valley at turn-on, peak at turn-off
    let ripple = (vin - ron * 10.0 - vout) * ton / l;
    let valley = 10.0 - ripple / 2.0;
    let peak = 10.0 + ripple / 2.0;
    let json = buck(valley, vout);
    let mut got = vec![];
    for step in [2e-7, 1e-7, 5e-8] {
        let w = run(&json, 4e-4, step);
        let t0 = 1e-4 - 1e-9;
        let e = |s: &str| slope(&w, s, t0);
        let (sw, cond, rr) = (e("@M1[e_sw]"), e("@M1[e_cond]"), e("@D1[e_sw]"));
        // windows: 2 E / (V I) = 160 ns, 120 ns, 80 ns; the current moves by slope x window inside them
        let up = ripple / ton;
        let (von, voff) = (vin + vd, vin + vd);
        let eon = 4e-5 * (von / 50.0) * ((valley + up * 1.6e-7) / 10.0);
        let eoff = 3e-5 * (voff / 50.0) * (peak / 10.0);
        let down = ripple / (1e-5 - ton);
        // the diode's reverse voltage is what the switch leaves of the input
        let err = 2e-5 * ((vin - ron * valley) / 50.0) * ((valley + down * 0.8e-7) / 10.0);
        close("switching loss of M1", sw, f * (eon + eoff), 0.01);
        close("recovery loss of D1", rr, f * err, 0.01);
        let rms2 = 10.0f64.powi(2) + ripple * ripple / 12.0;
        close("conduction loss of M1", cond, ton * f * ron * rms2, 0.01);
        close("conduction loss of D1", e("@D1[e_cond]"), (1.0 - ton * f) * vd * 10.0, 0.01);
        // the live readouts say the same over one period
        close("p_sw", last(&w, "@M1[p_sw]"), sw, 0.01);
        close("p_loss", last(&w, "@M1[p_loss]"), sw + cond, 0.01);
        close("e_on", last(&w, "@M1[e_on]"), eon, 0.01);
        close("e_off", last(&w, "@M1[e_off]"), eoff, 0.01);
        close("e_rr", last(&w, "@D1[e_rr]"), err, 0.01);
        // the body diode of M1 never conducts: its recovery is not counted on top of D1's
        assert_eq!(last(&w, "@M1[e_rr]"), 0.0);
        got.push((sw, cond, rr));
    }
    for g in &got[1..] {
        close("half step, switching", g.0, got[0].0, 0.001);
        close("half step, conduction", g.1, got[0].1, 0.001);
        close("half step, recovery", g.2, got[0].2, 0.001);
    }
}

/// A leg of two switches on 400 V with 100 ns of dead time: `hi` and `lo` are the parts, the inductor carries `io` out of
/// the switch node into a source at half the input. Gate edges: `hi` on 0 .. 4.9 us, `lo` on 5 .. 9.9 us.
fn leg(kind: &str, extra: &str, io: f64, l: f64) -> String {
    let gate = |id: &str, a: &str, b: &str, delay: f64| {
        format!(r#"{{"id":"{id}","type":"vpulse","pins":[{a},{b}],"p":{{"v1":-5,"v2":15,"delay":{delay},"rise":1e-9,"fall":1e-9,"width":4.9e-6,"period":1e-5}}}}"#)
    };
    format!(
        r#"{{"bsc":1,"name":"leg","parts":[
        {{"id":"VIN","type":"vdc","pins":[[0,0],[0,20]],"p":{{"v":400}}}},
        {{"id":"HI","type":"{kind}","pins":[[0,0],[4,2],[8,10]],"p":{{{extra}}}}},
        {{"id":"LO","type":"{kind}","pins":[[8,10],[4,12],[0,20]],"p":{{{extra}}}}},
        {},{},
        {{"id":"L1","type":"ind","pins":[[8,10],[14,10]],"p":{{"l":{l},"ic":{io}}}}},
        {{"id":"VO","type":"vdc","pins":[[14,10],[0,20]],"p":{{"v":200}}}},
        {{"id":"G","type":"gnd","pins":[[0,20]]}}],"wires":[],"labels":[]}}"#,
        gate("VG1", "[4,2]", "[8,10]", 0.0),
        gate("VG2", "[4,12]", "[0,20]", 5e-6)
    )
}
const LEG: &str = r#""loss_model":1,"lm_ron":0.06,"lm_vce":1.5,"lm_eon":3e-4,"lm_eoff":4e-4,"lm_vf":1.6,"lm_err":1e-4,"lm_itest":20,"lm_vtest":400,"fwd":1,"vto":3,"vth":5"#;

/// An open switch leaks 1 nS at the operating point too, as in the transient and the SPICE export: 48 nA at 48 V. The smooth
/// share of the channel ended at 1 nS beside the leak, so the operating point had 96 nA (ngspice 48 nA). On, it is the channel
/// and the leak.
#[test]
fn an_open_switch_leaks_once_at_the_operating_point() {
    for (kind, pol) in [("nmos", 1.0), ("pmos", -1.0), ("igbt", 1.0)] {
        let i = |vg: f64| {
            let c = load(&format!(
                r#"{{"bsc":1,"parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,9]],"p":{{"v":{}}}}},{{"id":"VG","type":"vdc","pins":[[2,0],[0,9]],"p":{{"v":{}}}}},
                {{"id":"M1","type":"{kind}","pins":[[0,0],[2,0],[0,9]],"p":{{{MOS},"vto":{},"vth":3,"lm_vce":1.5}}}},{{"id":"G","type":"gnd","pins":[[0,9]]}}],"wires":[],"labels":[]}}"#,
                48.0 * pol,
                vg * pol,
                3.0 * pol
            ))
            .unwrap();
            let r = bs_engine::analysis::op(&c).unwrap();
            r.pin_i[2][0] * pol
        };
        close(kind, i(0.0), 48e-9, 1e-9);
        assert!(i(10.0) > 1.0, "{kind} on: {}", i(10.0));
    }
}

/// Hard switching happens in the switch that takes the current from the other's diode, whichever way it flows: with the
/// current out of the leg the upper one pays Eon and Eoff and the lower one's diode Err, with it reversed the other way
/// round. The synchronous switch turns on and off at (almost) no voltage and pays nothing.
#[test]
fn a_leg_pays_each_transition_once_in_both_current_directions() {
    for kind in ["nmos", "igbt"] {
        // 100 mH: the current stands still at 20 A
        for (io, hard, soft) in [(20.0, "HI", "LO"), (-20.0, "LO", "HI")] {
            let w = run(&leg(kind, LEG, io, 0.1), 2e-4, 1e-7);
            let e = |id: &str, k: &str| last(&w, &format!("@{id}[{k}]"));
            // 400 V plus the diode's 1.6 V
            close(&format!("{kind} {hard} e_on"), e(hard, "e_on"), 3e-4 * 401.6 / 400.0, 0.01);
            close(&format!("{kind} {hard} e_off"), e(hard, "e_off"), 4e-4 * 401.6 / 400.0, 0.01);
            close(&format!("{kind} {soft} e_rr"), e(soft, "e_rr"), 1e-4, 0.01);
            assert_eq!((e(soft, "e_on"), e(soft, "e_off"), e(hard, "e_rr")), (0.0, 0.0, 0.0), "{kind} {io}");
            close("whole leg", e("HI", "p_sw") + e("LO", "p_sw"), 1e5 * (7e-4 * 401.6 / 400.0 + 1e-4), 0.01);
            // conduction: 5 us each; the soft side has its diode for the two dead times, a MOSFET its channel in between,
            // an IGBT its diode for the whole half period
            let hard_drop = if kind == "nmos" { 0.06 * 20.0 } else { 1.5 };
            close(&format!("{kind} {hard} p_cond"), e(hard, "p_cond"), 0.49 * hard_drop * 20.0, 0.01);
            let soft_loss = if kind == "nmos" { 0.02 * 1.6 * 20.0 + 0.49 * 0.06 * 400.0 } else { 0.51 * 1.6 * 20.0 };
            close(&format!("{kind} {soft} p_cond"), e(soft, "p_cond"), soft_loss, 0.01);
        }
    }
}

/// A P-channel high side with everything mirrored loses exactly what the N-channel one does.
#[test]
fn a_p_channel_part_mirrors_the_n_channel_one() {
    let n = buck(9.0, 11.0);
    let p = n
        .replace(r#""type":"nmos","variant":"power","pins":[[0,0],[4,2],[8,0]]"#, r#""type":"pmos","variant":"power","pins":[[8,0],[4,2],[0,0]]"#)
        .replace(r#""pins":[[4,2],[8,0]],"p":{"v1":0,"v2":12"#, r#""pins":[[4,2],[0,0]],"p":{"v1":0,"v2":-12"#)
        .replace(r#""vto":3"#, r#""vto":-3"#);
    assert_ne!(n, p);
    let (a, b) = (run(&n, 1e-4, 1e-7), run(&p, 1e-4, 1e-7));
    for k in ["@M1[e_sw]", "@M1[e_cond]", "@D1[e_sw]"] {
        close(k, last(&b, k), last(&a, k), 1e-3);
    }
}

/// The diode of a converter in discontinuous mode has carried its current down to zero: nothing is left to recover.
#[test]
fn a_diode_that_ran_empty_has_no_recovery() {
    // 10 uH and 24 V out: the current is back at zero 2.4 us after turn-off
    let json = buck(0.0, 24.0).replace(r#""l":1e-4"#, r#""l":1e-5"#);
    let w = run(&json, 2e-4, 5e-8);
    let peak = w.get("I(L1)").unwrap().values.iter().fold(0.0f64, |m, &x| m.max(x));
    assert!(peak > 5.5 && peak < 6.5, "peak {peak}");
    let hard = 2e-5 * (peak / 10.0) * (24.0 / 50.0);
    let rr = last(&w, "@D1[e_rr]");
    assert!(rr < 0.05 * hard, "e_rr {rr:e}, a hard turn-off at the peak {hard:e}");
    // turn-on at zero current costs nothing either: the figure is the current 160 ns in
    let (on, off) = (last(&w, "@M1[e_on]"), last(&w, "@M1[e_off]"));
    assert!(on < 0.1 * off, "e_on {on:e}, e_off {off:e}");
    close("e_off", off, 3e-5 * (48.8 / 50.0) * (peak / 10.0), 0.01);
}

/// Junction temperature: ambient plus the whole loss times Rth, switching loss included; with a heat capacity it gets
/// there with the time constant.
#[test]
fn the_junction_heats_by_conduction_and_switching() {
    let with = |k: &str| leg("nmos", &format!("{LEG},{k}"), 20.0, 0.01);
    let w = run(&with(r#""rth_ja":0.5,"tamb":40"#), 1e-4, 1e-7);
    let p = last(&w, "@HI[p_loss]");
    assert!(p > 80.0, "p {p}");
    close("tj", last(&w, "@HI[tj]"), 40.0 + 0.5 * p, 1e-6);
    // tau = 0.5 K/W x 4 mJ/K = 2 ms: after 1 ms 1 - exp(-0.5) of the way (within a pulse of E / Cth)
    let w = run(&with(r#""rth_ja":0.5,"cth":4e-3,"tamb":40"#), 1e-3, 1e-7);
    let p = last(&w, "@HI[p_loss]");
    close("rise with Cth", last(&w, "@HI[tj]") - 40.0, 0.5 * p * (1.0 - (-0.5f64).exp()), 0.02);
}

/// A bridge rectifier of four loss-model diodes finds its solution at every step and drops two forward voltages.
#[test]
fn a_bridge_rectifier_of_loss_diodes() {
    let d = |id: &str, a: &str, k: &str| format!(r#"{{"id":"{id}","type":"diode","pins":[{a},{k}],"p":{{"loss_model":1,"lm_vf":1,"lm_itest":1,"lm_err":0}}}}"#);
    let json = format!(
        r#"{{"bsc":1,"name":"bridge","parts":[
        {{"id":"V1","type":"vsin","pins":[[0,0],[0,8]],"p":{{"amp":20,"freq":50}}}},{},{},{},{},
        {{"id":"C1","type":"cap","pins":[[8,0],[8,8]],"p":{{"c":1e-3}}}},{{"id":"R1","type":"res","pins":[[8,0],[8,8]],"p":{{"r":18}}}},
        {{"id":"G","type":"gnd","pins":[[8,8]]}}],"wires":[],"labels":[]}}"#,
        d("D1", "[0,0]", "[8,0]"),
        d("D2", "[0,8]", "[8,0]"),
        d("D3", "[8,8]", "[0,0]"),
        d("D4", "[8,8]", "[0,8]")
    );
    let c = load(&json).unwrap();
    let w = tran_with(&c, 0.2, 1e-4, &SimOptions::default()).unwrap();
    let k = w.t.iter().position(|&t| t > 0.16).unwrap();
    let v = &w.series[0..].iter().find(|s| s.name == "I(R1)").unwrap().values;
    let peak = v[k..].iter().fold(0.0f64, |m, &x| m.max(x)) * 18.0;
    assert!(peak > 17.7 && peak < 18.1, "peak {peak}");
    // each diode carries half the load charge at about 1 V
    let mean = v[k..].iter().sum::<f64>() / (v.len() - k) as f64;
    let e = slope(&w, "@D1[e_cond]", 0.16);
    close("diode loss", e, 0.5 * mean * 1.02, 0.05);
}

/// Off is off: with `loss_model` = 0 the figures beside it change no bit of the analog model's run.
#[test]
fn switched_off_nothing_changes() {
    let plain = buck(9.0, 11.0).replace(MOS, r#""vto":3"#).replace(DIO, r#""tt":1e-8"#);
    let off = buck(9.0, 11.0).replace(MOS, &MOS.replace(r#""loss_model":1"#, r#""loss_model":0"#)).replace(DIO, &format!("{},{}", DIO.replace(r#""loss_model":1"#, r#""loss_model":0"#), r#""tt":1e-8"#));
    let (a, b) = (run(&plain, 3e-5, 1e-7), run(&off, 3e-5, 1e-7));
    assert_eq!(a.t, b.t);
    assert_eq!(a.series.len(), b.series.len());
    for (x, y) in a.series.iter().zip(&b.series) {
        assert_eq!((&x.name, &x.values), (&y.name, &y.values));
    }
    assert!(a.get("@M1[p_loss]").is_none());
}

/// A gate that is driven against ground while the source flies up with the drain cannot hold the switch on: it says so.
#[test]
fn a_source_that_follows_the_gate_is_reported() {
    let json = r#"{"bsc":1,"name":"follower","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{"v":24}},
        {"id":"VG","type":"vpulse","pins":[[2,2],[0,8]],"p":{"v1":0,"v2":12,"delay":1e-6,"rise":1e-8,"fall":1e-8,"width":1,"period":2}},
        {"id":"M1","type":"nmos","variant":"power","pins":[[0,0],[2,2],[4,4]],"p":{"loss_model":1,"vto":3}},
        {"id":"R1","type":"res","pins":[[4,4],[0,8]],"p":{"r":10}},
        {"id":"G","type":"gnd","pins":[[0,8]]}],"wires":[],"labels":[]}"#;
    let c = load(json).unwrap();
    let w = tran_with(&c, 1.5e-6, 1e-7, &SimOptions::default()).unwrap();
    assert!(w.diags.iter().any(|d| d.code == "W_LOSS_GATE" && d.parts == ["M1"]), "{:?}", w.diags);
}

/// The `loss` measurement: a part's average loss in W, or that of every loss-model part when no part is named. Over whole
/// periods it is the energy per cycle times the frequency.
#[test]
fn the_loss_measurement_reads_energy_over_time() {
    let w = run(&buck(9.0, 11.0), 1e-4, 1e-7);
    let m = |signal: &str, from: Option<f64>, to: Option<f64>| {
        let r = eval(&MeasureDef { name: "P".into(), kind: "loss".into(), signal: signal.into(), from, to, ..Default::default() }, &Data::Waves(&w));
        assert_eq!(r.unit, "W");
        r.value.ok_or(r.note.unwrap_or_default())
    };
    let e = |s: &str| slope(&w, s, 5e-5);
    let m1 = m("M1", Some(5e-5), None).unwrap();
    close("M1", m1, e("@M1[e_cond]") + e("@M1[e_sw]"), 2e-3);
    let d1 = m("D1", Some(5e-5), None).unwrap();
    close("all", m("", Some(5e-5), None).unwrap(), m1 + d1, 1e-9);
    assert_eq!(m("L1", None, None).unwrap_err(), "L1 has no losses in this result. Turn on its loss model.");
}

/// The live view steps the same device: after the same time its totals are the transient's. A switch of the loss model
/// while the circuit runs takes effect at once, both ways.
#[test]
fn the_live_view_agrees_with_the_transient_and_switches_on_the_fly() {
    let json = buck(9.0, 11.0);
    let c = load(&json).unwrap();
    let mut l = Live::new(&c).unwrap();
    l.set_dt(1e-7);
    let read = |l: &Live, id: &str, key: &str| {
        let i = l.circuit().part_index(id).unwrap();
        let f = l.frame();
        f.extra_names[i].iter().position(|n| n == key).map(|k| f.extra[i][k])
    };
    while l.frame().t < 2e-4 - 1e-9 {
        let r = l.advance(1e-6, 1e4);
        assert!(!r.diags.iter().any(|d| d.severity == bs_engine::Severity::Error), "{:?}", r.diags);
    }
    // the live view stops at its own step: the transient runs to that very time
    let w = run(&json, l.frame().t, 1e-7);
    for (id, k) in [("M1", "e_sw"), ("M1", "e_cond"), ("D1", "e_sw"), ("D1", "e_cond"), ("M1", "p_loss")] {
        close(&format!("{id} {k}"), read(&l, id, k).unwrap(), last(&w, &format!("@{id}[{k}]")), 0.01);
    }
    l.set_param("M1", "loss_model", 0.0).unwrap();
    l.advance(2e-5, 1e4);
    assert_eq!(read(&l, "M1", "p_loss"), None, "the analog model has no loss readout");
    l.set_param("M1", "loss_model", 1.0).unwrap();
    let t0 = l.frame().t;
    while l.frame().t < t0 + 3e-5 {
        l.advance(1e-6, 1e4);
    }
    assert!(read(&l, "M1", "p_sw").unwrap() > 1.0);
}

/// Every current sample is one that flowed: at the instant of a flip the pins show the old state's current, never the new
/// channel at the old voltage (400 V / 60 mOhm = 6.7 kA).
#[test]
fn no_current_spike_at_a_switching_instant() {
    for kind in ["nmos", "igbt"] {
        let w = run(&leg(kind, LEG, 20.0, 0.1), 1e-4, 1e-7);
        for s in w.series.iter().filter(|s| s.name.starts_with("I(")) {
            let peak = s.values.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            assert!(peak < 20.1, "{kind}: {} peaks at {peak} A", s.name);
        }
    }
}

/// The power rating counts the switching loss: 20 A through 60 mOhm for half the time are 12 W, with 70 W of switching.
#[test]
fn a_power_rating_sees_the_switching_loss() {
    // the rating is a note beside `p`
    let rated = |w: f64| load(&leg("nmos", LEG, 20.0, 0.1).replace(r#""type":"nmos","#, &format!(r#""type":"nmos","pmax":{w},"#))).unwrap();
    let over = |c: &bs_engine::Circuit| {
        // the rating judges the average over 1 % of the run: ten periods here
        let w = tran_with(c, 1e-2, 1e-7, &SimOptions::default()).unwrap();
        bs_engine::stress::check_waves(c, &w).into_iter().filter(|d| d.code == "W_OVER_POWER").flat_map(|d| d.parts).collect::<Vec<_>>()
    };
    assert_eq!(over(&rated(60.0)), ["HI"]);
    assert!(over(&rated(100.0)).is_empty());
}

/// The ngspice deck has the ideal switch and says once that the losses stay behind; Faust has no such part.
#[test]
fn the_exports_carry_the_ideal_switch_only() {
    let c = load(&leg("igbt", LEG, 20.0, 0.1)).unwrap();
    let deck = bs_engine::export::to_spice(&c);
    assert_eq!(deck.matches("loss models").count(), 1, "{deck}");
    assert_eq!(deck.matches(" SW(VT=").count(), 2, "{deck}");
    assert!(!deck.contains("NMOS"), "{deck}");
    assert!(!bs_engine::export::to_spice(&load(&buck(9.0, 11.0).replace("\"loss_model\":1", "\"loss_model\":0")).unwrap()).contains("loss models"));
}

/// A slope that takes more than the whole drop has no knee: the part is refused with the value to stay below.
#[test]
fn a_slope_above_the_whole_drop_is_refused() {
    let d = load(&leg("igbt", &format!("{LEG},{:?}:0.1", "lm_rd"), 20.0, 0.1)).unwrap_err();
    assert!(d.iter().any(|d| d.code == "E_PARAM" && d.parts == ["HI"] && d.fix.contains("lm_rd")), "{d:?}");
}

/// The figures of each class against tests/fixtures/parity-loss.json, which ui/tests/loss-model.test.mjs reads for the UI copy.
#[test]
fn the_figures_of_a_class_are_the_shared_vectors() {
    let path = format!("{}/../../tests/fixtures/parity-loss.json", env!("CARGO_MANIFEST_DIR"));
    let f: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = f["cases"].as_array().unwrap();
    assert!(cases.len() >= 14, "{} cases", cases.len());
    for c in cases {
        let (kind, variant) = (c["type"].as_str().unwrap(), c["variant"].as_str().unwrap());
        let part = bs_engine::circuit::Part {
            id: "X".into(),
            kind: kind.into(),
            variant: Some(variant.into()),
            pins: vec![],
            nets: vec![],
            p: Default::default(),
        };
        let got = bs_engine::devices::loss::figures(&part);
        for (k, v) in [
            ("ron", got.ron), ("vce", got.vce), ("vf", got.vf), ("eon", got.eon),
            ("eoff", got.eoff), ("err", got.err), ("itest", got.itest), ("vtest", got.vtest),
        ] {
            let want = c["figures"][k].as_f64().unwrap();
            assert!((v - want).abs() <= 1e-12 + 1e-9 * want.abs(), "{kind} {variant} {k}: {v} against {want}");
        }
    }
}
