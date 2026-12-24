//! HX4-9: an operating point whose discrete devices keep switching (W_DC_CYCLE: a 555 astable, a latch, a comparator
//! with hysteresis) reported pin currents and powers of a different device state than the one the node voltages were
//! solved with: the settle loop stopped after `accept` flipped the states, without solving again. `bspice op
//! oscillators/555-astable.bsc` gave U1 out +0.709 A (the LED resistor takes 11.4 mA out of that net), dis +0.900 A,
//! vcc 3.6 mA (the source supplies 14.98 mA) and 13.2 W for the 555. The currents must obey Kirchhoff at every net and
//! each power must be the sum of v * i over the part's pins.
use bs_engine::analysis::op;

fn check(file: &str) -> bool {
    let json = std::fs::read_to_string(format!("{}/../../examples/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let c = bs_engine::load(&json).unwrap();
    let r = op(&c).unwrap_or_else(|d| panic!("{file}: {} {}", d[0].code, d[0].message));
    let cycle = r.diags.iter().any(|d| d.code == "W_DC_CYCLE");
    let n = r.node_v.len();
    let mut sum = vec![0.0f64; n];
    let mut big = vec![0.0f64; n];
    for (k, p) in c.parts.iter().enumerate() {
        let mut pw = 0.0;
        for (j, &net) in p.nets.iter().enumerate() {
            let i = r.pin_i[k].get(j).copied().unwrap_or(0.0);
            sum[net] += i;
            big[net] = big[net].max(i.abs());
            pw += r.node_v[net] * i;
        }
        assert!((pw - r.power[k]).abs() <= 1e-9 + 1e-9 * pw.abs(), "{file}: power of {} {} vs sum v*i {}", p.id, r.power[k], pw);
    }
    // net 0 (ground) is left out: a ground symbol carries no current of its own
    for net in 1..n {
        assert!(sum[net].abs() <= 1e-9 + 1e-6 * big[net], "{file}: the pin currents into net {} ({}) sum to {} A, not 0 (largest {} A)", net, c.nets[net].name, sum[net], big[net]);
    }
    cycle
}

#[test]
fn kirchhoff_holds_at_an_operating_point_that_keeps_switching() {
    let mut cycles = 0;
    for f in [
        "oscillators/555-astable.bsc",
        "timing/555-astable-duty-below-50-percent-steering-diode.bsc",
        "latches-and-flip-flops/master-slave-d-flip-flop.bsc",
        "logic-families/cmos-d-latch-transmission-gates.bsc",
        "control-systems/bang-bang-thermostat-hysteresis.bsc",
    ] {
        cycles += check(f) as usize;
    }
    // the case the test is about must be there
    assert!(cycles >= 2, "only {cycles} of the circuits had W_DC_CYCLE");
}

#[test]
fn the_555_astable_operating_point_currents_match_the_hand_values() {
    let json = std::fs::read_to_string(format!("{}/../../examples/oscillators/555-astable.bsc", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let c = bs_engine::load(&json).unwrap();
    let r = op(&c).unwrap();
    let k = c.parts.iter().position(|p| p.id == "U1").unwrap();
    let v = |net: usize| r.node_v[net];
    let u = &c.parts[k];
    // out (pin 2) drives R1 (470 ohm) and the LED: the current into the pin is minus R1's current
    let r1 = c.parts.iter().position(|p| p.id == "R1").unwrap();
    let i_r1 = (v(c.parts[r1].nets[0]) - v(c.parts[r1].nets[1])) / 470.0;
    assert!((r.pin_i[k][2] + i_r1).abs() < 1e-9, "U1 out {} A, R1 carries {} A", r.pin_i[k][2], i_r1);
    // vcc (pin 7) takes what V1 supplies, less RA's few nA
    let v1 = c.parts.iter().position(|p| p.id == "V1").unwrap();
    assert!((r.pin_i[k][7] + r.pin_i[v1][0]).abs() < 1e-7, "U1 vcc {} A, V1 {} A", r.pin_i[k][7], r.pin_i[v1][0]);
    // a 555 at 9 V dissipates tens of milliwatts here, not watts
    assert!(r.power[k] > 0.0 && r.power[k] < 0.2, "U1 power {} W", r.power[k]);
    let _ = u;
}

/// A gate driver saves no state. Beside a part that does, its first DC step is no cycle: the switch behind it closes.
#[test]
fn a_part_without_a_saved_state_is_no_cycle() {
    let gd = r#"{"vth":2.5,"vhys":0.5,"vdd_uvlo":3,"tpd":0}"#;
    let c = crate::common::net_var(
        &[
            ("V1", "vdc", &["vdd", "0"], r#"{"v":5}"#),
            ("U1", "gatedrv", &["vdd", "vdd", "0", "q"], gd),
            ("S1", "vswitch", &["o", "0", "q", "0"], r#"{"von":3,"voff":2,"ron":1,"roff":1e9}"#),
            ("RL", "res", &["vdd", "o"], r#"{"r":1000}"#),
            ("U2", "supervisor", &["vdd", "0", "r"], r#"{"vth":7}"#),
        ],
        &[("U1", "low"), ("U2", "reset")],
    );
    let r = bs_engine::analysis::op(&c).unwrap();
    let v = r.node_v[r.net_names.iter().position(|n| n == "o").unwrap()];
    assert!(!r.diags.iter().any(|d| d.code == "W_DC_CYCLE") && v < 0.01, "{v} V, {:?}", r.diags);
}

/// A controller reports a change at every DC step. Its point is settled all the same: no warning, and no 20 rounds.
#[test]
fn a_part_that_reports_a_change_every_time_is_settled() {
    let c = crate::common::net_var(
        &[
            ("V1", "vdc", &["vin", "0"], r#"{"v":12}"#),
            ("VC", "vdc", &["comp", "0"], r#"{"v":2}"#),
            ("U1", "pwmctl", &["vin", "0", "0", "comp", "0", "gate", "", "", ""], r#"{"fsw":1e5}"#),
            ("RG", "res", &["gate", "0"], r#"{"r":1000}"#),
        ],
        &[("U1", "cmode")],
    );
    let r = bs_engine::analysis::op(&c).unwrap();
    assert!(!r.diags.iter().any(|d| d.code == "W_DC_CYCLE") && r.iters < 15, "{} iterations, {:?}", r.iters, r.diags);
}

/// An ADC saves the voltage it sampled. Its last digits differ from round to round, which is no change of state: at 81 of 300
/// input voltages this amplifier and ADC gave a false W_DC_CYCLE.
#[test]
fn the_last_digits_of_a_sampled_voltage_are_no_cycle() {
    let json = std::fs::read_to_string(format!("{}/../../examples/data-converters/programmable-gain-amplifier-4052-adc-code-bar.bsc", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    let at = doc["parts"].as_array().unwrap().iter().position(|p| p["id"] == "VI").unwrap();
    for k in 0..60 {
        let v = 0.05 + 0.0155 * k as f64;
        doc["parts"][at]["p"]["v"] = serde_json::json!(v);
        let r = op(&bs_engine::load(&doc.to_string()).unwrap()).unwrap();
        assert!(!r.diags.iter().any(|d| d.code == "W_DC_CYCLE"), "{v} V: {:?}", r.diags);
    }
}

fn cycle_of(parts: &[(&str, &str, &[&str], &str)], variants: &[(&str, &str)]) -> bool {
    let r = bs_engine::analysis::op(&crate::common::net_var(parts, variants)).unwrap();
    r.diags.iter().any(|d| d.code == "W_DC_CYCLE")
}

/// Rings with no stable state still get the warning: one that saves its states, the same beside a gate driver, and one of
/// a gate driver alone, whose changes the saved states never show and which ends at the limit of rounds.
#[test]
fn a_ring_that_never_settles_is_a_cycle() {
    let supply = ("V1", "vdc", &["vdd", "0"][..], r#"{"v":5}"#);
    let ring = ("U3", "comparator", &["r", "o", "o", "vdd", "0"][..], r#"{"hyst":0.1}"#);
    let r1 = ("R1", "res", &["vdd", "r"][..], r#"{"r":10000}"#);
    let r2 = ("R2", "res", &["r", "0"][..], r#"{"r":10000}"#);
    assert!(cycle_of(&[supply, ring, r1, r2], &[]));
    let gd = ("U1", "gatedrv", &["vdd", "vdd", "0", "q"][..], r#"{"vth":2.5,"vhys":0.5,"vdd_uvlo":3,"tpd":0}"#);
    assert!(cycle_of(&[supply, ring, r1, r2, gd], &[("U1", "low")]));
    // beside an ADC on the same node
    let adc = ("U4", "adc", &["r", "vdd", "d0", "d1", "d2", "d3", "0"][..], r#"{"bits":4,"fs":0,"vref":5}"#);
    assert!(cycle_of(&[supply, ring, r1, r2, adc], &[]));
    let inv = ("B1", "bsrc", &["i", "0", "q", "0"][..], r#"{"out":"v","expr":"5-v(2,3)"}"#);
    let own = ("U1", "gatedrv", &["i", "vdd", "0", "q"][..], r#"{"vth":2.5,"vhys":0.5,"vdd_uvlo":3,"tpd":0}"#);
    assert!(cycle_of(&[supply, inv, own], &[("U1", "low")]));
}
