//! Simulate (accurate mode) must run models whose raw vendor text ngspice rejects but whose conversion runs
//! (model-status `converted`: 36 k catalog entries). Before the fallback every one of them failed in Simulate.

#[test]
fn converted_models_run_in_simulate() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-acc-conv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Murata / TDK style LTspice inductor: `Rser=` on L inside a subcircuit, which ngspice rejects as written
    std::fs::write(dir.join("ind.lib"), "* vendor\n.subckt INDR a b\nL1 a n1 1u Rser=0 Rpar=0\nR1 n1 b 10 tc=0.001,0\n.ends INDR\n").unwrap();
    let json = r#"{"bsc":1,"name":"conv","parts":[
      {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},
      {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":990}},
      {"id":"U1","type":"subckt","pins":[[4,0],[0,4]],"p":{"model":"INDR","lib":"ind.lib","pinout":"a:l b:r"}},
      {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"A","at":[4,0]}]}"#;
    let r = bs_models::accurate::simulate_accurate(json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
    let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
    let v = w.get("V(A)").unwrap_or_else(|| panic!("no V(A): {r}")).values[0];
    // 1 V across 990 Ω + 10 Ω
    assert!((v - 0.01).abs() < 1e-4, "{v}");
    assert!(r["diags"].to_string().contains("Simulate converted"), "the raw text should have failed and the conversion run: {}", r["diags"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Power-MOSFET models with thermal pins (Infineon `drain gate source Tj Tcase`) placed on a 3-pin MOSFET: the
/// unmapped Tcase pin must sit at 25 °C (25 V), not float on 1 GΩ (the models diverged to 1e10 V).
#[test]
fn unmapped_case_pin_is_held_at_25c() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-acc-tc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("t.lib"), ".subckt TM a b Tj Tcase\nB1 a b I=V(Tcase)*0.1m\nR1 Tj Tcase 1k\n.ends TM\n").unwrap();
    let json = r#"{"bsc":1,"name":"tc","parts":[
      {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":10}},
      {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
      {"id":"U1","type":"subckt","pins":[[4,0],[0,4]],"p":{"model":"TM","lib":"t.lib","pinout":"a:l b:r","pinmap":[0,1]}},
      {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"A","at":[4,0]}]}"#;
    let r = bs_models::accurate::simulate_accurate(json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
    let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
    let v = w.get("V(A)").unwrap().values[0];
    assert!((v - 7.5).abs() < 1e-3, "{v}: Tcase should be 25 V (2.5 mA through 1 kΩ)");
    assert!(r["diags"].to_string().contains("25 °C"), "{}", r["diags"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file that defines the same name twice (2,873 catalog entries): `modelLine` picks the one the user placed.
#[test]
fn model_line_picks_the_placed_definition() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-acc-line-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("d.lib"), "* two versions\n.subckt DUP a b\nR1 a b 1k\n.ends\n.subckt DUP a b\nR1 a b 3k\n.ends\n").unwrap();
    let doc = |line: u32| format!(r#"{{"bsc":1,"name":"l","parts":[
      {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":4}}}},
      {{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{{"r":1000}}}},
      {{"id":"U1","type":"subckt","pins":[[4,0],[0,4]],"p":{{"model":"DUP","lib":"d.lib","modelLine":{line},"pinout":"a:l b:r"}}}},
      {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[],"labels":[{{"name":"A","at":[4,0]}}]}}"#);
    let v = |line| {
        let r = bs_models::accurate::simulate_accurate(&doc(line), "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
        let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
        w.get("V(A)").unwrap().values[0]
    };
    assert!((v(2) - 2.0).abs() < 1e-6, "line 2: 1k");
    assert!((v(5) - 3.0).abs() < 1e-6, "line 5: 3k");
    let _ = std::fs::remove_dir_all(&dir);
}

/// INA240A1 (TI, catalog id 04e3c42265d9db34) has no live-view fit; the library places it with its own seven pins
/// (OUT INP INN REF1 REF2 VCC GND, identity order). Simulate must give the datasheet gain: 20 V/V around REF.
#[test]
fn ina240a1_ic_box_has_gain_20() {
    bs_ngspice::require_ngspice!();
    let Some(dir) = bs_models::catalog::Catalog::find_default() else { bs_ngspice::skip_test!("no model catalog found") };
    let Ok(cat) = bs_models::catalog::Catalog::open(&dir) else { bs_ngspice::skip_test!("model catalog does not open") };
    if !cat.roots.get("raw").map(|r| r.join("ti-pspice/SBOMBE4/ina240a1.lib").is_file()).unwrap_or(false) {
        bs_ngspice::skip_test!("library/raw/ti-pspice/SBOMBE4/ina240a1.lib is missing");
    }
    let json = r#"{"bsc":1,"name":"ina240","parts":[
      {"id":"VCC","type":"vdc","pins":[[4,0],[0,0]],"p":{"v":5}},
      {"id":"VREF","type":"vdc","pins":[[8,0],[0,0]],"p":{"v":2.5}},
      {"id":"VCM","type":"vdc","pins":[[12,0],[0,0]],"p":{"v":12}},
      {"id":"VD","type":"vdc","pins":[[16,0],[12,0]],"p":{"v":0.01}},
      {"id":"RL","type":"res","pins":[[20,0],[0,0]],"p":{"r":10000}},
      {"id":"U1","type":"subckt","pins":[[20,0],[16,0],[12,0],[8,0],[8,0],[4,0],[0,0]],"p":{"model":"INA240A1","modelId":"04e3c42265d9db34","lib":"ti-pspice/SBOMBE4/ina240a1.lib","libSource":"raw","pinout":"OUT:r INP:l INN:l REF1:b REF2:b VCC:t GND:b"}},
      {"id":"G","type":"gnd","pins":[[0,0]]}],"wires":[],"labels":[{"name":"OUT","at":[20,0]}]}"#;
    let r = bs_models::accurate::simulate_accurate(json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
    let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
    let v = w.get("V(OUT)").unwrap().values[0];
    assert!((v - 2.7).abs() < 0.005, "INA240A1 out {v}, want 2.5 V + 20 x 10 mV");
}

/// HJ6: a `.model` whose name reads as a number (13003, 1109a: 3,709 catalog entries start with a digit) fails raw in
/// ngspice ("could not find a valid modelname"); the conversion renames the card to m_<name>, but the instance line kept
/// the old name, so the converted run failed the same way and Simulate gave up. Hand check: BF 100, Ib = (5 V - Vbe) /
/// 430 kohm, Ic = 100 Ib through 1 kohm.
#[test]
fn a_model_named_like_a_number_runs_converted() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-acc-num-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("q.lib"), "* numeric name\n.model 13003 NPN(IS=1e-14 BF=100)\n").unwrap();
    let json = r#"{"bsc":1,"name":"num","parts":[
      {"id":"V1","type":"vdc","pins":[[0,0],[0,20]],"p":{"v":5}},
      {"id":"RC","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
      {"id":"RB","type":"res","pins":[[0,0],[0,10]],"p":{"r":430000}},
      {"id":"Q1","type":"npn","pins":[[10,0],[0,10],[0,20]],"p":{"model":"13003","lib":"q.lib"}},
      {"id":"G","type":"gnd","pins":[[0,20]]}],"wires":[],"labels":[{"name":"C","at":[10,0]},{"name":"B","at":[0,10]}]}"#;
    let r = bs_models::accurate::simulate_accurate(json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
    let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
    let (vc, vb) = (w.get("V(C)").unwrap_or_else(|| panic!("{r}")).values[0], w.get("V(B)").unwrap().values[0]);
    let (ic, ib) = ((5.0 - vc) / 1000.0, (5.0 - vb) / 430e3);
    assert!((ic / ib / 100.0 - 1.0).abs() < 1e-3 && (0.6..0.75).contains(&vb), "vc {vc} vb {vb} ic/ib {}", ic / ib);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ngspice's line with a shunt conductance (TXL) passes nothing on in AC: the result says it is not reliable. A line without one is an LTRA
/// line: its AC result is right and carries no such warning, and neither does a transient run.
#[test]
fn an_ac_run_of_a_line_with_a_shunt_conductance_says_it_is_not_reliable() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-acc-line-g-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |g: &str, analysis: &str, params: serde_json::Value| {
        std::fs::write(dir.join("t.lib"), format!("* cable\n.subckt CAB A1 A2 B1 B2 params: len=1\n.model LL TRN (r=0.6 l=113.1n g={g} c=13p)\nT1 A1 A2 B1 B2 LL len={{len}}\n.ends\n")).unwrap();
        let json = r#"{"bsc":1,"name":"line","parts":[
          {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},
          {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":93}},
          {"id":"U1","type":"subckt","pins":[[4,0],[0,4],[8,0],[0,4]],"p":{"model":"CAB","lib":"t.lib","pinout":"A1:l A2:l B1:r B2:r"}},
          {"id":"R2","type":"res","pins":[[8,0],[0,4]],"p":{"r":93}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"B","at":[8,0]}]}"#;
        bs_models::accurate::simulate_accurate(json, analysis, &params, &dir).unwrap_or_else(|e| panic!("{e:?}"))["diags"].to_string()
    };
    let ac = || serde_json::json!({"source": "V1", "fStart": 1e6, "fStop": 1e8});
    let text = "AC result of this line is not reliable: its model has a shunt conductance.";
    let d = run("1p", "ac", ac());
    assert!(d.contains(text), "{d}");
    let d = run("0", "ac", ac());
    assert!(!d.contains(text), "{d}");
    let d = run("1p", "op", serde_json::json!({}));
    assert!(!d.contains(text), "{d}");
    let _ = std::fs::remove_dir_all(&dir);
}
