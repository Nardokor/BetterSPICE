// Very low resistances next to tiny capacitors. References: a 60-digit nodal solve of the exported netlist.
use bs_engine::analysis;

fn series<'a>(r: &'a bs_engine::types::AcResult, n: &str) -> &'a bs_engine::types::AcSeries {
    r.series.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("no {n}"))
}

fn phasor(s: &bs_engine::types::AcSeries, k: usize) -> (f64, f64) {
    let m = 10f64.powf(s.mag_db[k] / 20.0);
    let p = s.phase_deg[k].to_radians();
    (m * p.cos(), m * p.sin())
}

fn dif(r: &bs_engine::types::AcResult, a: &str, b: &str, k: usize) -> (f64, f64) {
    let (x, y) = (phasor(series(r, a), k), phasor(series(r, b), k));
    let d = (x.0 - y.0, x.1 - y.1);
    (d.0.hypot(d.1), d.1.atan2(d.0).to_degrees())
}

#[test]
fn probe_fixture_with_uohm_jumpers_matches_the_exact_solve() {
    // 185 R/L/C parts, 1 uohm jumpers, 50 fF stubs, 1 A between EP and EN: was +3 % / 1.2 deg at 15.6 MHz
    let c = bs_engine::load(include_str!("../circuits/lowr_fixture.bsc")).unwrap();
    for (f, mag, deg) in [
        (1e3, 4990.369495408358, -0.005050892072524649),
        (1e4, 4990.367298550819, -0.050380906788037555),
        (1.56e6, 4943.944946717342, -7.810330237535975),
        (15.6e6, 2935.461750253823, -53.858644710380005),
    ] {
        let r = analysis::ac(&c, "V1", f, f * 10.0, 1).unwrap();
        let (m, p) = dif(&r, "V(EP)", "V(EN)", 0);
        assert!((20.0 * (m / mag).log10()).abs() < 1e-3, "{f} Hz: |Z| {m} for {mag}");
        assert!((p - deg).abs() < 1e-2, "{f} Hz: phase {p} for {deg}");
    }
}

const LOWR: &str = r#"{"bsc":1,"name":"lowr","parts":[
  {"id":"V1","type":"isin","pins":[[0,-8],[4,-8]],"p":{"amp":1,"freq":1000}},
  RG1
  {"id":"R1","type":"res","pins":[[24,0],[28,0]],"p":{"r":1e-6}},{"id":"R2","type":"res","pins":[[32,0],[36,0]],"p":{"r":4990}}],
  "wires":[],"labels":[{"name":"EP","at":[0,-8]},{"name":"EN","at":[4,-8]},{"name":"EP","at":[8,0]},{"name":"EN","at":[16,0]},
  {"name":"EP","at":[24,0]},{"name":"x","at":[28,0]},{"name":"x","at":[32,0]},{"name":"EN","at":[36,0]}]}"#;

#[test]
fn uohm_in_series_with_gohm_shunts_is_not_singular() {
    let shunts = r#"{"id":"RG1","type":"res","pins":[[8,0],[12,0]],"p":{"r":1e9}},{"id":"G1","type":"gnd","pins":[[12,0]]},
      {"id":"RG2","type":"res","pins":[[16,0],[20,0]],"p":{"r":1e9}},{"id":"G2","type":"gnd","pins":[[20,0]]},"#;
    let c = bs_engine::load(&LOWR.replace("RG1", shunts)).unwrap();
    let r = analysis::ac(&c, "V1", 1e3, 1e4, 1).unwrap();
    for k in 0..r.f.len() {
        let (m, _) = dif(&r, "V(EP)", "V(EN)", k);
        // 4990 ohm + 1 uohm parallel 2 Gohm
        assert!((m / 4989.98755 - 1.0).abs() < 1e-5, "{} Hz: {m}", r.f[k]);
    }
}

#[test]
fn a_floating_low_r_island_stays_singular() {
    // the same resistors with only a capacitor to ground: no DC path, the 1e6 S row cancels to round-off
    let shunt = r#"{"id":"C9","type":"cap","pins":[[8,0],[12,0]],"p":{"c":1e-12}},{"id":"G1","type":"gnd","pins":[[12,0]]},"#;
    let r = bs_engine::load(&LOWR.replace("RG1", shunt)).map(|c| analysis::ac(&c, "V1", 1e3, 1e4, 1).is_err());
    assert!(r.unwrap_or(true), "EP, EN and x have no DC path to ground");
}

#[test]
fn small_capacitor_survives_a_20_siemens_entry() {
    let json = r#"{"bsc":1,"name":"s","parts":[
      {"id":"V1","type":"isin","pins":[[0,0],[4,0]],"p":{"amp":1,"freq":1000}},{"id":"G1","type":"gnd","pins":[[0,0]]},
      {"id":"R1","type":"res","pins":[[4,0],[8,0]],"p":{"r":0.05}},
      {"id":"R2","type":"res","pins":[[8,0],[8,4]],"p":{"r":4990}},{"id":"C1","type":"cap","pins":[[8,0],[12,4]],"p":{"c":1e-12}},
      {"id":"G2","type":"gnd","pins":[[8,4]]},{"id":"G3","type":"gnd","pins":[[12,4]]}],"wires":[],"labels":[{"name":"IN","at":[4,0]},{"name":"A","at":[8,0]}]}"#;
    let c = bs_engine::load(json).unwrap();
    let r = analysis::ac(&c, "V1", 3e7, 3e8, 1).unwrap();
    let s = series(&r, "V(IN)");
    for k in 0..r.f.len() {
        let y = (1.0 / 4990.0, 2.0 * std::f64::consts::PI * r.f[k] * 1e-12);
        let d = y.0 * y.0 + y.1 * y.1;
        let z = (0.05 + y.0 / d, -y.1 / d);
        assert!((s.mag_db[k] - 20.0 * z.0.hypot(z.1).log10()).abs() < 1e-6, "{} Hz: {} dB", r.f[k], s.mag_db[k]);
    }
}

#[test]
fn a_tie_across_one_net_leaves_the_capacitance_beside_it_alone() {
    // 1 kohm into 159.155 pF: 0.7071 at 1 MHz. Four 10 uohm ties with both ends on the net took part of the capacitance
    let ties: String = (0..4).map(|k| format!(r#",{{"id":"T{k}","type":"res","pins":[[{x},0],[{x},4]],"p":{{"r":1e-5}}}}"#, x = 30 + 10 * k)).collect();
    let labs: String = (0..4).map(|k| format!(r#",{{"name":"A","at":[{x},0]}},{{"name":"A","at":[{x},4]}}"#, x = 30 + 10 * k)).collect();
    let c = bs_engine::load(&format!(
        r#"{{"bsc":1,"name":"tie","parts":[
          {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},{{"id":"R1","type":"res","pins":[[10,0],[10,4]],"p":{{"r":1000}}}},
          {{"id":"C1","type":"cap","pins":[[20,0],[20,4]],"p":{{"c":1.59155e-10}}}},{{"id":"G1","type":"gnd","pins":[[0,4]]}}{ties}],
          "wires":[],"labels":[{{"name":"S","at":[0,0]}},{{"name":"S","at":[10,0]}},{{"name":"A","at":[10,4]}},{{"name":"A","at":[20,0]}},{{"name":"0","at":[20,4]}}{labs}],"probes":[]}}"#
    ))
    .unwrap();
    let r = analysis::ac(&c, "V1", 1e6, 1e7, 1).unwrap();
    let m = phasor(series(&r, "V(A)"), 0);
    assert!((m.0.hypot(m.1) - 0.70711).abs() < 1e-5, "{m:?}");
}
