//! beta F13: the `uc384x` PWM latch is set by the oscillator pulse (the discharge) whenever the current comparator
//! releases it during that pulse (set = oscillator and not reset, reset wins), as the vendor model's SRFLOP and the
//! datasheet's latch do. Reference: the UC3843 block diagram (TI SLUS223) and the vendor model (bordodynov uc3843:
//! A3 SRFLOP set by the oscillator Schmitt A7, reset by the current comparator A2). With COMP at its low clamp the
//! threshold is 0 V and an AC-coupled ramp on CS is still above it when each discharge starts: the part gives a pulse
//! every cycle (once CS falls below the threshold during the discharge); the stand-in skipped every such cycle.

#[test]
fn an_ac_coupled_cs_ramp_at_the_comp_clamp_gives_a_pulse_every_cycle() {
    // FB on VREF: COMP at its 0.7 V clamp, threshold 0 V. CS = RTCT through 2.2 nF into 1 kohm (a high-pass of 2.2 us
    // against a period near 9 us): above 0 V at the top of the ramp, below it after the fall.
    let doc = r#"{"bsc":1,"name":"uc","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":12}},
        {"id":"G1","type":"gnd","pins":[[0,4]]},
        {"id":"U1","type":"uc384x","pins":[[10,0],[10,2],[10,4],[10,6],[10,8],[14,0],[14,2],[14,4]],"p":{"tpd":0}},
        {"id":"G2","type":"gnd","pins":[[10,8]]},
        {"id":"RT","type":"res","pins":[[20,0],[20,4]],"p":{"r":10000}},
        {"id":"CT","type":"cap","pins":[[22,0],[22,4]],"p":{"c":1.5e-9}},
        {"id":"G3","type":"gnd","pins":[[22,4]]},
        {"id":"CR","type":"cap","pins":[[24,0],[24,4]],"p":{"c":1e-7}},
        {"id":"G4","type":"gnd","pins":[[24,4]]},
        {"id":"RG","type":"res","pins":[[26,0],[26,4]],"p":{"r":1000}},
        {"id":"G5","type":"gnd","pins":[[26,4]]},
        {"id":"CSL","type":"cap","pins":[[28,0],[28,4]],"p":{"c":2.2e-9}},
        {"id":"RCS","type":"res","pins":[[30,0],[30,4]],"p":{"r":1000}},
        {"id":"G6","type":"gnd","pins":[[30,4]]}],
        "wires":[],"labels":[
        {"name":"VCC","at":[0,0]},{"name":"VCC","at":[14,2]},
        {"name":"COMP","at":[10,0]},{"name":"VREF","at":[10,2]},{"name":"CS","at":[10,4]},{"name":"RTCT","at":[10,6]},
        {"name":"OUT","at":[14,0]},{"name":"VREF","at":[14,4]},
        {"name":"VREF","at":[20,0]},{"name":"RTCT","at":[20,4]},{"name":"RTCT","at":[22,0]},{"name":"VREF","at":[24,0]},{"name":"OUT","at":[26,0]},
        {"name":"RTCT","at":[28,0]},{"name":"CS","at":[28,4]},{"name":"CS","at":[30,0]}],
        "probes":[]}"#;
    let c = bs_engine::load(doc).unwrap();
    let w = bs_engine::analysis::tran(&c, 3e-4, 2e-8).unwrap();
    let get = |n: &str| &w.series.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("no {n}")).values;
    let (rt, out, cs) = (get("V(RTCT)"), get("V(OUT)"), get("V(CS)"));
    let up = |v: &[f64], lvl: f64| (1..w.t.len()).filter(|&k| w.t[k] > 1e-4 && v[k - 1] < lvl && v[k] >= lvl).count();
    let cycles = up(rt, 1.8);
    let pulses = up(out, 5.0);
    // CS is above the 0 V threshold when the discharge starts (the case the latch must not skip)
    let at_peak: Vec<f64> = (1..w.t.len()).filter(|&k| w.t[k] > 1e-4 && rt[k - 1] > 2.5 && rt[k] < rt[k - 1] && rt[k - 1] >= rt[k.saturating_sub(2)]).map(|k| cs[k]).collect();
    assert!(!at_peak.is_empty() && at_peak.iter().all(|&v| v > 2e-3), "CS at the discharge starts: {at_peak:?}");
    assert!(cycles >= 15, "oscillator cycles {cycles}");
    assert_eq!(pulses, cycles, "a pulse in every cycle: {pulses} pulses in {cycles} cycles");
}

/// VREF's line regulation (`ref_lnr` V per V of VCC away from `ref_vnom`): the vendor model's reference follows its UVLO
/// Schmitt output N004, which R1 (8 Mohm from VCC) lifts through the Schmitt's 1 kohm output: 2 x 1k / 8M = 0.25 mV per V.
#[test]
fn vref_moves_with_vcc_by_its_line_regulation() {
    let vref_at = |vcc: f64| {
        let doc = format!(
            r#"{{"bsc":1,"name":"uc","parts":[
            {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":{vcc}}}}},{{"id":"G1","type":"gnd","pins":[[0,4]]}},
            {{"id":"U1","type":"uc384x","pins":[[10,0],[10,2],[10,4],[10,6],[10,8],[14,0],[14,2],[14,4]],"p":{{"ref_lnr":2.5e-4,"ref_vnom":12,"vref":4.994}}}},
            {{"id":"G2","type":"gnd","pins":[[10,8]]}},{{"id":"RV","type":"res","pins":[[20,0],[20,4]],"p":{{"r":1e6}}}},{{"id":"G3","type":"gnd","pins":[[20,4]]}},
            {{"id":"RF","type":"res","pins":[[22,0],[22,4]],"p":{{"r":1e4}}}},{{"id":"G4","type":"gnd","pins":[[22,4]]}}],
            "wires":[],"labels":[{{"name":"VCC","at":[0,0]}},{{"name":"VCC","at":[14,2]}},{{"name":"VREF","at":[14,4]}},{{"name":"VREF","at":[20,0]}},
            {{"name":"FB","at":[10,2]}},{{"name":"FB","at":[22,0]}}],"probes":[]}}"#
        );
        let c = bs_engine::load(&doc).unwrap();
        let w = bs_engine::analysis::tran(&c, 1e-4, 1e-6).unwrap();
        *w.series.iter().find(|s| s.name == "V(VREF)").unwrap().values.last().unwrap()
    };
    let (a, b) = (vref_at(12.0), vref_at(20.0));
    assert!((a - 4.994).abs() < 1e-4, "VREF at 12 V {a}");
    assert!(((b - a) - 8.0 * 2.5e-4).abs() < 1e-5, "VREF 12 V -> 20 V moved {} V, want 2 mV", b - a);
}

/// `half`: the toggle of the 50 % types leaves out every other pulse.
#[test]
fn half_leaves_out_every_other_pulse() {
    let doc = r#"{"bsc":1,"name":"uc","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":12}},
        {"id":"G1","type":"gnd","pins":[[0,4]]},
        {"id":"U1","type":"uc384x","pins":[[10,0],[10,2],[10,4],[10,6],[10,8],[14,0],[14,2],[14,4]],"p":{"tpd":0,"half":1}},
        {"id":"G2","type":"gnd","pins":[[10,8]]},
        {"id":"RT","type":"res","pins":[[20,0],[20,4]],"p":{"r":10000}},
        {"id":"CT","type":"cap","pins":[[22,0],[22,4]],"p":{"c":1.5e-9}},
        {"id":"G3","type":"gnd","pins":[[22,4]]},
        {"id":"CR","type":"cap","pins":[[24,0],[24,4]],"p":{"c":1e-7}},
        {"id":"G4","type":"gnd","pins":[[24,4]]},
        {"id":"RG","type":"res","pins":[[26,0],[26,4]],"p":{"r":1000}},
        {"id":"G5","type":"gnd","pins":[[26,4]]},
        {"id":"CSL","type":"cap","pins":[[28,0],[28,4]],"p":{"c":2.2e-9}},
        {"id":"RCS","type":"res","pins":[[30,0],[30,4]],"p":{"r":1000}},
        {"id":"G6","type":"gnd","pins":[[30,4]]}],
        "wires":[],"labels":[
        {"name":"VCC","at":[0,0]},{"name":"VCC","at":[14,2]},
        {"name":"COMP","at":[10,0]},{"name":"VREF","at":[10,2]},{"name":"CS","at":[10,4]},{"name":"RTCT","at":[10,6]},
        {"name":"OUT","at":[14,0]},{"name":"VREF","at":[14,4]},
        {"name":"VREF","at":[20,0]},{"name":"RTCT","at":[20,4]},{"name":"RTCT","at":[22,0]},{"name":"VREF","at":[24,0]},{"name":"OUT","at":[26,0]},
        {"name":"RTCT","at":[28,0]},{"name":"CS","at":[28,4]},{"name":"CS","at":[30,0]}],
        "probes":[]}"#;
    let w = bs_engine::analysis::tran(&bs_engine::load(doc).unwrap(), 3e-4, 2e-8).unwrap();
    let get = |n: &str| &w.series.iter().find(|s| s.name == n).unwrap().values;
    let up = |v: &[f64], lvl: f64| (1..w.t.len()).filter(|&k| w.t[k] > 1e-4 && v[k - 1] < lvl && v[k] >= lvl).count();
    let (cycles, pulses) = (up(get("V(RTCT)"), 1.8), up(get("V(OUT)"), 5.0));
    assert!(cycles >= 15 && pulses.abs_diff(cycles / 2) <= 1, "{pulses} pulses in {cycles} cycles");
}
