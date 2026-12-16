//! Linear-regulator / reference engine extensions.
//! - `psrr_fc`: the corner of the input average, so a PSRR curve that is flat or 20 dB per decade at 100 Hz..10 kHz
//!   fits (the old fixed 1 ms average made a 159 Hz high-pass).
//! - `vdo0`: the zero-current dropout of the pass element (Vdo(I) = vdo0 + I (vdo - vdo0) / ilim); without it the
//!   dropout was I vdo / ilim.
//! - `neg` on the enable and ground-referenced-adjustable variants (negative LDOs on `ldo`).
//! - the `reg` kind `ref` block's PSRR when `psrr_db` is set.
//! - the ngspice export of the same: the RC input average with the corner, the zero-current dropout and the ref PSRR.
use bs_engine::analysis;

fn net(parts: &[(&str, &str, &[&str], &str)]) -> bs_engine::Circuit {
    let mut names: Vec<String> = Vec::new();
    let mut labels = Vec::new();
    let mut ps = Vec::new();
    let mut x = 0;
    let mut gnd_done = false;
    for (id, ty, pins, p) in parts {
        let mut pp = Vec::new();
        for pn in pins.iter() {
            x += 1;
            let pt = [x * 2, 0];
            pp.push(format!("[{},{}]", pt[0], pt[1]));
            labels.push(format!("{{\"name\":\"{}\",\"at\":[{},{}]}}", pn, pt[0], pt[1]));
            if !names.contains(&pn.to_string()) {
                names.push(pn.to_string());
            }
            if *pn == "0" && !gnd_done {
                gnd_done = true;
                ps.push(format!("{{\"id\":\"GND\",\"type\":\"gnd\",\"pins\":[[{},{}]]}}", pt[0], pt[1]));
            }
        }
        ps.push(format!(
            "{{\"id\":\"{}\",\"type\":\"{}\"{},\"pins\":[{}],\"p\":{}}}",
            id,
            ty.split(':').next().unwrap(),
            ty.split_once(':').map(|(_, v)| format!(",\"variant\":\"{v}\"")).unwrap_or_default(),
            pp.join(","),
            if p.is_empty() { "{}" } else { p }
        ));
    }
    let json = format!("{{\"bsc\":1,\"name\":\"t\",\"parts\":[{}],\"wires\":[],\"labels\":[{}]}}", ps.join(","), labels.join(","));
    bs_engine::load(&json).unwrap_or_else(|d| panic!("{d:#?}"))
}

fn op_at(c: &bs_engine::Circuit, net: &str) -> f64 {
    let o = analysis::op(c).unwrap_or_else(|d| panic!("{d:#?}"));
    let i = o.net_names.iter().position(|n| n == net).unwrap_or_else(|| panic!("no net {net}"));
    o.node_v[i]
}

/// The documented shape: psrr x (j f / fc) / (1 + j f / fc), in dB (negative: the ratio of output to input ripple).
fn psrr_at(psrr_db: f64, fc: f64, f: f64) -> f64 {
    let r = f / fc;
    -psrr_db + 20.0 * (r / (1.0 + r * r).sqrt()).log10()
}

fn ac_out_db(c: &bs_engine::Circuit) -> (Vec<f64>, Vec<f64>) {
    let r = analysis::ac(c, "V1", 100.0, 100000.0, 10).unwrap_or_else(|d| panic!("{d:#?}"));
    let s = r.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(out)")).unwrap_or_else(|| panic!("{:?}", r.series.iter().map(|s| &s.name).collect::<Vec<_>>()));
    (r.f.clone(), s.mag_db.clone())
}

#[test]
fn ldo_psrr_fc_moves_the_corner() {
    let ckt = |fc: Option<f64>| {
        let p = match fc {
            Some(fc) => format!(r#"{{"vset":3.3,"psrr_db":60,"psrr_fc":{fc}}}"#),
            None => r#"{"vset":3.3,"psrr_db":60}"#.to_string(),
        };
        net(&[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "ldo:fixed3", &["in", "0", "out"], &p),
            ("CO", "cap", &["out", "0"], r#"{"c":2.2e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":33}"#),
        ])
    };
    // corner at 1 MHz: below it the ripple falls as f / fc. 100 Hz: 60 - 80 = -20 dB of attenuation -> -140 dB ripple.
    let (f, m) = ac_out_db(&ckt(Some(1e6)));
    for (k, &fk) in f.iter().enumerate() {
        let want = psrr_at(60.0, 1e6, fk);
        assert!((m[k] - want).abs() < 0.5, "fc 1 MHz, {fk} Hz: {} dB, want {want}", m[k]);
    }
    assert!(m[0] < -120.0, "100 Hz at a 1 MHz corner: {} dB", m[0]);
    // the default corner is the old 1 ms average (159.155 Hz): the documented high-pass, unchanged
    let (f, m) = ac_out_db(&ckt(None));
    for (k, &fk) in f.iter().enumerate().filter(|(_, &fk)| fk <= 1e3) {
        let want = psrr_at(60.0, 1.0 / (2.0 * std::f64::consts::PI * 1e-3), fk);
        assert!((m[k] - want).abs() < 0.3, "default corner, {fk} Hz: {} dB, want {want}", m[k]);
    }
    // a flat curve: a corner far below 100 Hz keeps psrr_db at every frequency (an AMS1117-ADJ-class model: 74 dB flat)
    let (f, m) = ac_out_db(&ckt(Some(0.05)));
    for (k, &fk) in f.iter().enumerate() {
        assert!((m[k] + 60.0).abs() < 0.6, "fc 0.05 Hz, {fk} Hz: {} dB, want -60", m[k]);
    }
}

#[test]
fn ldo_vdo0_is_the_zero_current_dropout() {
    // fixed3, 5 V, vdo0 0.2 V, vdo 0.3 V at 1 A, 100 ohm load (50 mA): in the follower the output is VIN - vdo0 - I rdo
    let ckt = |p: &str| {
        net(&[
            ("V1", "vdc", &["in", "0"], r#"{"v":3}"#),
            ("U1", "ldo:fixed3", &["in", "0", "out"], p),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
        ])
    };
    let new = op_at(&ckt(r#"{"vset":5,"vdo0":0.2,"vdo":0.3,"ilim":1}"#), "out");
    assert!((new - (3.0 - 0.2 - 0.05 * 0.1)).abs() < 0.01, "vdo0 0.2: {new}");
    // without vdo0 the old shape: Vdo(I) = I vdo / ilim
    let old = op_at(&ckt(r#"{"vset":5,"vdo":0.3,"ilim":1}"#), "out");
    assert!((old - (3.0 - 0.05 * 0.3)).abs() < 0.01, "no vdo0: {old}");
    // in regulation at 6 V both give 5 V
    let reg = |p: &str| {
        op_at(
            &net(&[
                ("V1", "vdc", &["in", "0"], r#"{"v":6}"#),
                ("U1", "ldo:fixed3", &["in", "0", "out"], p),
                ("RL", "res", &["out", "0"], r#"{"r":100}"#),
            ]),
            "out",
        )
    };
    assert!((reg(r#"{"vset":5,"vdo0":0.2,"vdo":0.3,"ilim":1}"#) - 5.0).abs() < 0.01);
    assert!((reg(r#"{"vset":5,"vdo":0.3,"ilim":1}"#) - 5.0).abs() < 0.01);
}

#[test]
fn ldo_negative_enable_and_ground_referenced_adjust() {
    // en5 negative: pin order IN, GND, EN, NC, OUT; VIN -5.5, EN 3.3 -> -3.3 V; EN 0 -> off
    let ckt = |ven: f64| {
        net(&[
            ("V1", "vdc", &["in", "0"], r#"{"v":-5.5}"#),
            ("VE", "vdc", &["en", "0"], &format!(r#"{{"v":{ven}}}"#)),
            ("U1", "ldo:en5", &["in", "0", "en", "nc", "out"], r#"{"vset":3.3,"neg":1,"vdo0":0.2,"vdo":0.3,"ilim":0.5}"#),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
        ])
    };
    let on = op_at(&ckt(3.3), "out");
    assert!((on + 3.3).abs() < 0.02, "EN 3.3: {on}");
    let off = op_at(&ckt(0.0), "out");
    assert!(off.abs() < 0.02, "EN 0: {off}");
    // adj5 negative (TPS72301-like): EN, IN, GND, OUT, ADJ; divider 240/720 -> -1.6 V; lnr on the target moves the output
    // by (1 + 240/720) x lnr x (|VIN| - vin_nom): 1.333 x 2 mV/V x 10 V = 26.7 mV
    let adj = |vin: f64| {
        op_at(
            &net(&[
                ("V1", "vdc", &["in", "0"], &format!(r#"{{"v":{vin}}}"#)),
                ("VE", "vdc", &["en", "0"], r#"{"v":3.3}"#),
                ("U1", "ldo:adj5", &["en", "in", "0", "out", "adj"], r#"{"vref":1.2,"gm":1e4,"neg":1,"vdo0":0.2,"vdo":0.25,"ilim":0.3,"lnr":2,"vin_nom":5}"#),
                ("RA1", "res", &["out", "adj"], r#"{"r":240}"#),
                ("RA2", "res", &["adj", "0"], r#"{"r":720}"#),
                ("RL", "res", &["out", "0"], r#"{"r":100}"#),
            ]),
            "out",
        )
    };
    let a = adj(-5.0);
    assert!((a + 1.6).abs() < 0.01, "adj5 at -5 V: {a}");
    let b = adj(-15.0);
    let want = -(1.6 + (1.0 + 240.0 / 720.0) * 2e-3 * 10.0);
    assert!((b - want).abs() < 0.01, "adj5 at -15 V: {b}, want {want}");
}

#[test]
fn adj5_psrr_rejects_with_a_zero_db_parameter() {
    // adj5 negative (EN, IN, GND, OUT, ADJ), divider 240/720, gm 1e4: psrr_db 0 with a corner far above the band is the
    // fit of a part whose 100 Hz rejection sits at its line-regulation floor (64.5/54.2/34.8 dB against a 65 dB floor).
    // At 100 Hz the engine's ripple feedthrough is psrr x (f / 1e6) x 1.333: about -77.5 dB, not the input itself.
    let ckt = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":-4.6}"#),
        ("VE", "vdc", &["en", "0"], r#"{"v":3.3}"#),
        ("U1", "ldo:adj5", &["en", "in", "0", "out", "adj"], r#"{"vref":1.2,"gm":1e4,"neg":1,"vdo0":0.2,"vdo":0.25,"ilim":0.3,"psrr_db":0,"psrr_fc":1e6}"#),
        ("RA1", "res", &["out", "adj"], r#"{"r":240}"#),
        ("RA2", "res", &["adj", "0"], r#"{"r":720}"#),
        ("RL", "res", &["out", "0"], r#"{"r":100}"#),
    ]);
    let (f, db) = ac_out_db(&ckt);
    let at = |fq: f64| db[f.iter().position(|x| (x - fq).abs() / fq < 0.02).unwrap()];
    let lo = at(100.0);
    assert!(lo < -60.0, "100 Hz rejection {lo:.1} dB: the output must not follow the input");
    let hi = at(10000.0);
    assert!((hi + 37.5).abs() < 3.0, "10 kHz rejection {hi:.1} dB, want about -37.5");
}

#[test]
fn reg_ref_psrr_uses_the_same_corner() {
    // reg kind ref: vset 10 V, vdo 1.5 V, PSRR 70 dB with a 10 kHz corner, 25 V of headroom (the smooth dropout corner
    // leaks about -130 dB there, far below the PSRR at every frequency)
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":35}"#),
        ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ref","vset":10,"vdo":1.5,"psrr_db":70,"psrr_fc":1e4}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
    ]);
    let (f, m) = ac_out_db(&c);
    for (k, &fk) in f.iter().enumerate() {
        let want = psrr_at(70.0, 1e4, fk);
        assert!((m[k] - want).abs() < 0.5, "{fk} Hz: {} dB, want {want}", m[k]);
    }
    // the dropout: at VIN 8 V the output is VIN - 1.5 V; at 15 V it is 10 V
    let drop = |vin: f64| {
        op_at(
            &net(&[
                ("V1", "vdc", &["in", "0"], &format!(r#"{{"v":{vin}}}"#)),
                ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ref","vset":10,"vdo":1.5,"psrr_db":70,"psrr_fc":1e4}"#),
                ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
            ]),
            "out",
        )
    };
    assert!((drop(8.0) - 6.5).abs() < 0.05, "in dropout: {}", drop(8.0));
    assert!((drop(15.0) - 10.0).abs() < 0.05, "in regulation: {}", drop(15.0));
}

fn ng_out_db(w: &bs_ngspice::NgWaves, f: f64) -> f64 {
    let s = w.get("V(out)").unwrap_or_else(|| panic!("no V(out) in {:?}", w.series.iter().map(|s| &s.name).collect::<Vec<_>>()));
    let k = w.x.iter().position(|&x| (x - f).abs() / f < 0.01).unwrap_or_else(|| panic!("no point at {f} Hz: {:?}", w.x));
    let re = s.values[k];
    let im = s.imag.as_ref().map_or(0.0, |v| v[k]);
    20.0 * (re * re + im * im).sqrt().max(1e-30).log10()
}

#[test]
fn ldo_export_matches_the_engine_with_psrr_fc_and_vdo0() {
    bs_ngspice::require_ngspice!();
    let p = r#"{"vset":5,"psrr_db":60,"psrr_fc":1e6,"vdo0":0.2,"vdo":0.3,"ilim":1,"rout":0.02}"#;
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":9}"#),
        ("U1", "ldo:fixed3", &["in", "0", "out"], p),
        ("CO", "cap", &["out", "0"], r#"{"c":2.2e-6}"#),
        ("RL", "res", &["out", "0"], r#"{"r":100}"#),
    ]);
    // AC on the export: the input low-pass is an RC with tau = 1 / (2 pi psrr_fc)
    let deck = bs_engine::export::to_spice_ac(&c, Some("V1"));
    let w = bs_ngspice::run_ngspice(&deck, Some(".ac dec 10 100 100000")).unwrap_or_else(|e| panic!("ngspice: {} {:?}", e.message, e.log));
    let (f, m) = ac_out_db(&c);
    for &fk in &[100.0f64, 1000.0, 10000.0, 100000.0] {
        let ng = ng_out_db(&w, fk);
        let want = psrr_at(60.0, 1e6, fk);
        assert!((ng - want).abs() < 0.6, "ngspice {fk} Hz: {ng} dB, want {want}");
        let ek = f.iter().position(|&x| (x - fk).abs() / fk < 0.01).unwrap_or_else(|| panic!("no engine point at {fk} Hz"));
        assert!((ng - m[ek]).abs() < 0.6, "ngspice {ng} dB vs engine {} dB at {fk} Hz", m[ek]);
    }
    // DC dropout on the export: vdo0 0.2 V, 100 ohm load (50 mA), rdo = (0.3 - 0.2) / 1 A = 0.1 ohm -> VIN 3 V gives 2.795 V
    let c2 = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":3}"#),
        ("U1", "ldo:fixed3", &["in", "0", "out"], p),
        ("RL", "res", &["out", "0"], r#"{"r":100}"#),
    ]);
    let deck = bs_engine::export::to_spice(&c2);
    let w = bs_ngspice::run_ngspice(&deck, Some(".op")).unwrap_or_else(|e| panic!("ngspice: {} {:?}", e.message, e.log));
    let ng = w.get("V(out)").map(|s| s.values[0]).unwrap_or(f64::NAN);
    let eng = op_at(&c2, "out");
    assert!((eng - 2.795).abs() < 0.01, "engine: {eng}");
    assert!((ng - 2.795).abs() < 0.02, "ngspice: {ng}");
}

#[test]
fn reg_ref_export_has_psrr() {
    bs_ngspice::require_ngspice!();
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":35}"#),
        ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ref","vset":10,"vdo":1.5,"psrr_db":70,"psrr_fc":1e4}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
    ]);
    let (f, m) = ac_out_db(&c);
    let deck = bs_engine::export::to_spice_ac(&c, Some("V1"));
    let w = bs_ngspice::run_ngspice(&deck, Some(".ac dec 10 100 100000")).unwrap_or_else(|e| panic!("ngspice: {} {:?}", e.message, e.log));
    for &fk in &[100.0f64, 1000.0, 10000.0, 100000.0] {
        let ng = ng_out_db(&w, fk);
        let want = psrr_at(70.0, 1e4, fk);
        assert!((ng - want).abs() < 0.6, "ngspice {fk} Hz: {ng} dB, want {want}");
        let ek = f.iter().position(|&x| (x - fk).abs() / fk < 0.01).unwrap_or_else(|| panic!("no engine point at {fk} Hz"));
        assert!((ng - m[ek]).abs() < 0.6, "ngspice {ng} dB vs engine {} dB at {fk} Hz", m[ek]);
    }
}
