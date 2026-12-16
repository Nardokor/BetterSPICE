//! Truth-table units (`gate` variant `lut<NI>x<NO>[_p]`, string parameters `tt` and `zt`) as a subcircuit equivalent.
use crate::common;
use bs_engine::analysis;
use common::*;

fn dcs(v: f64) -> String {
    format!(r#"{{"v":{v}}}"#)
}

fn run(equiv: &str, a: f64, b: f64) -> bs_engine::types::Waves {
    let xp = format!(r#"{{"pinout":"A:l B:l S:l C:l","model":"TEST","equiv":{equiv}}}"#);
    let (da, db) = (dcs(a), dcs(b));
    let c = net(&[
        ("X1", "subckt", &["a", "b", "s", "c"], xp.as_str()),
        ("VA", "vdc", &["a", "0"], da.as_str()),
        ("VB", "vdc", &["b", "0"], db.as_str()),
        ("RS", "res", &["s", "0"], r#"{"r":1e4}"#),
        ("RC", "res", &["c", "0"], r#"{"r":1e6}"#),
        ("RU", "res", &["c", "vp"], r#"{"r":1e4}"#),
        ("VP", "vdc", &["vp", "0"], r#"{"v":5}"#),
    ]);
    analysis::tran(&c, 2e-7, 1e-9).unwrap()
}

/// First 50 % crossing of `y` after `t0` (linear interpolation between points).
fn cross(t: &[f64], y: &[f64], h: f64, t0: f64) -> Option<f64> {
    let from = t.partition_point(|&x| x < t0).max(1);
    for k in from..t.len().min(y.len()) {
        let (a, b) = (y[k - 1] - h, y[k] - h);
        if (a < 0.0 && b >= 0.0) || (a >= 0.0 && b < 0.0) {
            return Some(t[k - 1] + (t[k] - t[k - 1]) * (-a) / (b - a));
        }
    }
    None
}

/// One input step at 50 ns (0.5 ns edge); `a` and `b` are the starting levels, `which` the input that steps. The
/// output is loaded with 10 kOhm to ground (`pull_up`: to 5 V instead).
fn step_bench(equiv: &str, which: &str, a: f64, b: f64, pull_up: bool) -> bs_engine::types::Waves {
    let xp = format!(r#"{{"pinout":"A:l B:l Y:l","model":"TEST","equiv":{equiv}}}"#);
    let pts = |net: &str| {
        let v0 = if net == "A" { a } else { b };
        let v1 = if net == which { if v0 > 2.5 { 0.0 } else { 5.0 } } else { v0 };
        format!(r#"{{"points":[[0,{v0}],[5e-8,{v0}],[5.05e-8,{v1}],[3e-7,{v1}]]}}"#)
    };
    let mut parts: Vec<(&str, &str, &[&str], String)> = vec![
        ("X1", "subckt", &["a", "b", "y"], xp.clone()),
        ("VA", "vpwl", &["a", "0"], pts("A")),
        ("VB", "vpwl", &["b", "0"], pts("B")),
    ];
    let load = r#"{"r":1e4}"#.to_string();
    if pull_up {
        parts.push(("RV", "vdc", &["V5", "0"], r#"{"v":5}"#.to_string()));
        parts.push(("RL", "res", &["y", "V5"], load));
    } else {
        parts.push(("RL", "res", &["y", "0"], load));
    }
    let refs: Vec<(&str, &str, &[&str], &str)> = parts.iter().map(|(i, t, p, q)| (*i, *t, *p, q.as_str())).collect();
    let c = net(&refs);
    analysis::tran(&c, 3e-7, 2e-10).unwrap()
}

/// The `tpd` of a truth-table unit delays the start of the output edge: the 50 % output crossing follows the 50 %
/// input crossing by `tpd` plus half the family's edge time (6 ns for `hc`).
#[test]
fn a_truth_table_unit_delays_its_output_edges_by_tpd() {
    // out = a: entries e = 1 (a=1, b=0) and e = 3 (a=1, b=1) high, little-endian hex "a"
    let equiv = r#"{"type":"gate","variant":"lut2x1","p":{"tt":"a","tpd":2e-8,"family":"hc"},"pins":[0,1,2]}"#;
    let w = step_bench(equiv, "A", 0.0, 0.0, false);
    let (a, y) = (w.get("V(a)").unwrap(), w.get("V(y)").unwrap());
    let t_in = cross(&w.t, &a.values, 2.5, 4e-8).expect("input crossing");
    let t_out = cross(&w.t, &y.values, 2.5, t_in).expect("output crossing");
    let d = t_out - t_in;
    // tpd 20 ns + half of the 6 ns hc edge
    assert!((d - 23e-9).abs() < 1.5e-9, "50 % delay {:.2} ns, expected 23 ns", d * 1e9);
    // and it stays high: the output follows the input for as long as the table says
    assert!(wave_at(&w, "V(y)", 2.5e-7) > 4.5);
}

/// An output released by the `zt` table: the enable input turns the output off and on again, and the release is
/// high impedance (0 V with a pull-down, 5 V with a pull-up).
#[test]
fn an_output_enable_releases_and_drives_the_output_again() {
    // out = a and not b: tt bit e=1 -> "2"; zt at e=2 and e=3 (b high) -> "c"; tpd 20 ns
    let equiv = r#"{"type":"gate","variant":"lut2x1","p":{"tt":"2","zt":"c","tpd":2e-8,"family":"hc"},"pins":[0,1,2]}"#;
    for pull_up in [false, true] {
        // b rises at 50 ns: the output is released. With a pull-down the output (a = 5 V, high) falls; with a
        // pull-up the output (a = 0 V, low) rises, so the 50 % crossing is visible in both cases.
        let a = if pull_up { 0.0 } else { 5.0 };
        let w = step_bench(equiv, "B", a, 0.0, pull_up);
        let b = w.get("V(b)").unwrap();
        let y = w.get("V(y)").unwrap();
        let t_in = cross(&w.t, &b.values, 2.5, 4e-8).expect("input crossing");
        let t_out = cross(&w.t, &y.values, 2.5, t_in).expect("output crossing on release");
        let d = t_out - t_in;
        assert!(d > 15e-9 && d < 45e-9, "release delay {:.1} ns (pull_up {pull_up})", d * 1e9);
        let released = wave_at(&w, "V(y)", 2.5e-7);
        if pull_up {
            assert!(released > 4.5, "released output with a pull-up reads {released:.2} V");
        } else {
            assert!(released < 0.5, "released output with a pull-down reads {released:.2} V");
        }
        // b falls at 50 ns: the output is driven again (a = 5 V: high; a = 0 V: low)
        let w = step_bench(equiv, "B", a, 5.0, pull_up);
        let b = w.get("V(b)").unwrap();
        let y = w.get("V(y)").unwrap();
        let t_in = cross(&w.t, &b.values, 2.5, 4e-8).expect("input crossing");
        let t_out = cross(&w.t, &y.values, 2.5, t_in).expect("output crossing on enable");
        assert!(t_out - t_in > 15e-9 && t_out - t_in < 45e-9, "enable delay {:.1} ns (pull_up {pull_up})", (t_out - t_in) * 1e9);
        let driven = wave_at(&w, "V(y)", 2.5e-7);
        if pull_up {
            assert!(driven < 0.5, "driven-low output reads {driven:.2} V");
        } else {
            assert!(driven > 4.5, "driven-high output reads {driven:.2} V");
        }
    }
}

/// A truth-table unit can carry its own edge time (`tr`): the 50 % delay follows the fitted `tpd` plus the share of
/// `tr` that the crossing takes (about half a driven edge: 0.556 tr rising, 0.465 tr falling for `hc`).
#[test]
fn a_truth_table_unit_can_have_its_edge_time_fitted() {
    // out = a: 1 ns edge, tpd 5 ns: the 50 % crossing is about 5.6 ns after the input crossing
    let equiv = r#"{"type":"gate","variant":"lut1x1","p":{"tt":"1","tr":1e-9,"tpd":5e-9,"family":"hc"},"pins":[0,1]}"#;
    let xp = format!(r#"{{"pinout":"A:l Y:l","model":"TEST","equiv":{equiv}}}"#);
    let c = net(&[
        ("X1", "subckt", &["a", "y"], xp.as_str()),
        ("VA", "vpwl", &["a", "0"], r#"{"points":[[0,0],[5e-8,0],[5.05e-8,5],[3e-7,5]]}"#),
        ("RL", "res", &["y", "0"], r#"{"r":1e4}"#),
    ]);
    let w = analysis::tran(&c, 3e-7, 2e-10).unwrap();
    let (a, y) = (w.get("V(a)").unwrap(), w.get("V(y)").unwrap());
    let t_in = cross(&w.t, &a.values, 2.5, 4e-8).expect("input crossing");
    let t_out = cross(&w.t, &y.values, 2.5, t_in).expect("output crossing");
    let d = t_out - t_in;
    assert!((d - 5.6e-9).abs() < 0.6e-9, "50 % delay {:.2} ns with tpd 5 ns and tr 1 ns, expected about 5.6 ns", d * 1e9);
}

/// Two inputs, two outputs. out1 = a xor b (sum), out2 = a and b (carry) but released when a and b are both high...
/// entry e = a + 2 b; bit e*2 + o. Sum: e=1,2 -> 1; carry: e=3 -> 1 (released at e=3, so the pull-up wins).
#[test]
fn half_adder_table_with_a_released_output() {
    // bits (e*2+o): e0: 00, e1: o0=1 -> bit 2, e2: o0=1 -> bit 4, e3: o0=0,o1=1 -> bit 7
    let tt = 0b1001_0100u32; // bits 2, 4, 7
    let zt = 0b1000_0000u32; // out2 released at e=3
    // the string is little-endian: digit c carries bits 4c..4c+3
    let hex = |v: u32| format!("{:x}{:x}", v & 15, v >> 4);
    let equiv = format!(r#"{{"type":"gate","variant":"lut2x2","p":{{"tt":"{}","zt":"{}"}},"pins":[0,1,2,3]}}"#, hex(tt), hex(zt));
    for (a, b, sum, c) in [(0.0, 0.0, false, false), (5.0, 0.0, true, false), (0.0, 5.0, true, false), (5.0, 5.0, false, true)] {
        let w = run(&equiv, a, b);
        let t = 1.9e-7;
        assert_eq!(wave_at(&w, "V(s)", t) > 2.5, sum, "sum at {a} {b}");
        // c is pulled to 5 V by RU when released, driven low when driven low (RU 10k vs a ~100 Ohm driver)
        assert_eq!(wave_at(&w, "V(c)", t) > 2.5, c || (a > 2.5 && b > 2.5) || false, "carry node at {a} {b}");
    }
}

/// The 74ALS258 record as the live block runs it (`lut10x4`, 10 inputs, 4 outputs; the measured `tt` and `zt` of the
/// vendor model, family ls): with GBAR high all four outputs are high-impedance (0 V against a 10 kOhm pull-down,
/// 5 V against a 10 kOhm pull-up); with GBAR low the part is an inverting 2:1 multiplexer, A selected when ABAR/B is
/// low and B when it is high, TTL levels (the 0.2 V low / 3.5 V high of the ls family), as the 74ALS258 datasheet
/// gives it.
#[test]
fn the_74als258_record_is_a_tristate_inverting_mux() {
    let tt = "ff00ef00fe00ee00df00cf00de00ce00fd00ed00fc00ec00dd00cd00dc00cc00bf00af00be00ae009f008f009e008e00bd00ad00bc00ac009d008d009c008c00fb00eb00fa00ea00db00cb00da00ca00f900e900f800e800d900c900d800c800bb00ab00ba00aa009b008b009a008a00b900a900b800a80099008900980088007f006f007e006e005f004f005e004e007d006d007c006c005d004d005c004c003f002f003e002e001f000f001e000e003d002d003c002c001d000d001c000c007b006b007a006a005b004b005a004a00790069007800680059004900580048003b002b003a002a001b000b001a000a0039002900380028001900090018000800f700e700f600e600d700c700d600c600f500e500f400e400d500c500d400c400b700a700b600a6009700870096008600b500a500b400a4009500850094008400f300e300f200e200d300c300d200c200f100e100f000e000d100c100d000c000b300a300b200a2009300830092008200b100a100b000a00091008100900080007700670076006600570047005600460075006500740064005500450054004400370027003600260017000700160006003500250034002400150005001400040073006300720062005300430052004200710061007000600051004100500040003300230032002200130003001200020031002100300020001100010010000000";
    let zt = "00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff";
    let xp = format!(
        r#"{{"pinout":"S:l G:l 1A:l 1B:l 2A:l 2B:l 3A:l 3B:l 4A:l 4B:l 1Y:r 2Y:r 3Y:r 4Y:r","model":"TEST","equiv":{{"type":"gate","variant":"lut10x4","p":{{"tt":"{tt}","zt":"{zt}","tpd":1.445e-8,"tr":1.8e-10,"family":"ls"}},"pins":[0,1,2,3,4,5,6,7,8,9,10,11,12,13]}}}}"#
    );
    // s = ABAR/B, g = GBAR, a1 / b1 the first channel's data inputs (2..4 are low); the outputs y1..y4 are loaded with
    // 10 kOhm to ground, or to 5 V with `up`: a released output then reads 0 V or 5 V
    let bench = |s: bool, g: bool, a1: bool, b1: bool, up: bool| -> [f64; 4] {
        let lvl = |b: bool| if b { "v5" } else { "0" };
        let pins = [lvl(s), lvl(g), lvl(a1), lvl(b1), "0", "0", "0", "0", "0", "0", "y1", "y2", "y3", "y4"];
        let load = if up { "v5" } else { "0" };
        let c = net(&[
            ("X1", "subckt", &pins, xp.as_str()),
            ("V5", "vdc", &["v5", "0"], r#"{"v":5}"#),
            ("R1", "res", &["y1", load], r#"{"r":1e4}"#),
            ("R2", "res", &["y2", load], r#"{"r":1e4}"#),
            ("R3", "res", &["y3", load], r#"{"r":1e4}"#),
            ("R4", "res", &["y4", load], r#"{"r":1e4}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        ["y1", "y2", "y3", "y4"].map(|n| v(&op, n))
    };
    // disabled: all outputs released, whatever the data (data high here: a driven table would show 5 V / 0.2 V)
    for up in [false, true] {
        let y = bench(false, true, true, true, up);
        for (k, &x) in y.iter().enumerate() {
            assert!(if up { x > 4.5 } else { x < 0.1 }, "disabled, pull {} , y{} = {x:.2} V", if up { "up" } else { "down" }, k + 1);
        }
    }
    // enabled, ABAR/B low: A selected -> y1 = not A1; the other channels have 0 V data -> high (TTL high ~3.5 V)
    let y = bench(false, false, true, false, false);
    assert!(y[0] < 0.6, "enable, A selected, A1 high: y1 = {:.2} V (expected low)", y[0]);
    for k in 1..4 {
        assert!(y[k] > 2.5 && y[k] < 4.2, "enable, A selected, channel {} data low: y{} = {:.2} V (expected TTL high)", k + 1, k + 1, y[k]);
    }
    // enabled, ABAR/B high: B selected -> the same data (A1 high, B1 low) gives y1 = not B1 = high
    let y = bench(true, false, true, false, false);
    assert!(y[0] > 2.5, "enable, B selected, B1 low: y1 = {:.2} V (expected high)", y[0]);
    // enabled, both data inputs low: all four outputs high
    let y = bench(false, false, false, false, false);
    for k in 0..4 {
        assert!(y[k] > 2.5, "enable, A selected, data low: y{} = {:.2} V (expected TTL high)", k + 1, y[k]);
    }
}

/// The 74LS353 record (`lut12x2`: select A, B, the data inputs 1C0..1C3 / 2C0..2C3 and the two enables 1GBAR / 2GBAR):
/// each output is released by its own enable (0 V against a 10 kOhm pull-down, 5 V against a pull-up); with the
/// enable low the output is the inverse of the selected data input (C0 for A B = 0 0, C1 for 1 0, C2 for 0 1, C3 for
/// 1 1), as the 74LS353 datasheet gives it.
#[test]
fn the_74ls353_record_releases_each_output_and_decodes_the_select() {
    let tt = "ffaaefaabfaaafaafeaaeeaabeaaaeaafbaaebaabbaaabaafaaaeaaabaaaaaaa5500450015000500540044001400040051004100110001005000400010000000df8acf8a9f8a8f8ade8ace8a9e8a8e8adb8acb8a9b8a8b8ada8aca8a9a8a8a8a55004500150005005400440014000400510041001100010050004000100000007f2a6f2a3f2a2f2a7e2a6e2a3e2a2e2a7b2a6b2a3b2a2b2a7a2a6a2a3a2a2a2a55004500150005005400440014000400510041001100010050004000100000005f0a4f0a1f0a0f0a5e0a4e0a1e0a0e0a5b0a4b0a1b0a0b0a5a0a4a0a1a0a0a0a5500450015000500540044001400040051004100110001005000400010000000fda8eda8bda8ada8fca8eca8bca8aca8f9a8e9a8b9a8a9a8f8a8e8a8b8a8a8a85500450015000500540044001400040051004100110001005000400010000000dd88cd889d888d88dc88cc889c888c88d988c98899888988d888c8889888888855004500150005005400440014000400510041001100010050004000100000007d286d283d282d287c286c283c282c287928692839282928782868283828282855004500150005005400440014000400510041001100010050004000100000005d084d081d080d085c084c081c080c08590849081908090858084808180808085500450015000500540044001400040051004100110001005000400010000000f7a2e7a2b7a2a7a2f6a2e6a2b6a2a6a2f3a2e3a2b3a2a3a2f2a2e2a2b2a2a2a25500450015000500540044001400040051004100110001005000400010000000d782c78297828782d682c68296828682d382c38293828382d282c2829282828255004500150005005400440014000400510041001100010050004000100000007722672237222722762266223622262273226322332223227222622232222222550045001500050054004400140004005100410011000100500040001000000057024702170207025602460216020602530243021302030252024202120202025500450015000500540044001400040051004100110001005000400010000000f5a0e5a0b5a0a5a0f4a0e4a0b4a0a4a0f1a0e1a0b1a0a1a0f0a0e0a0b0a0a0a05500450015000500540044001400040051004100110001005000400010000000d580c58095808580d480c48094808480d180c18091808180d080c0809080808055004500150005005400440014000400510041001100010050004000100000007520652035202520742064203420242071206120312021207020602030202020550045001500050054004400140004005100410011000100500040001000000055004500150005005400440014000400510041001100010050004000100000005500450015000500540044001400040051004100110001005000400010000000";
    let zt = "0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff0055005500550055005500550055005500550055005500550055005500550055aaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaffaaff";
    let xp = format!(
        r#"{{"pinout":"A:l B:l 1G:l 1C0:l 1C1:l 1C2:l 1C3:l 2G:l 2C0:l 2C1:l 2C2:l 2C3:l 1Y:r 2Y:r","model":"TEST","equiv":{{"type":"gate","variant":"lut12x2","p":{{"tt":"{tt}","zt":"{zt}","tpd":2.046e-8,"tr":1.77e-10,"family":"ls"}},"pins":[0,1,2,3,4,5,6,7,8,9,10,11,12,13]}}}}"#
    );
    // g1 / g2: the two enables (high = released); sel: 0..3 = A B; c1: which of 1C0..1C3 is high (None: all low); `up`:
    // the 10 kOhm output loads go to 5 V instead of ground
    let bench = |g1: bool, g2: bool, sel: u8, c1: Option<u8>, up: bool| -> [f64; 2] {
        let lvl = |b: bool| if b { "v5" } else { "0" };
        let c1 = |k: u8| c1 == Some(k);
        let pins = [
            lvl(sel & 1 == 1),
            lvl(sel & 2 == 2),
            lvl(g1),
            lvl(c1(0)),
            lvl(c1(1)),
            lvl(c1(2)),
            lvl(c1(3)),
            lvl(g2),
            "0",
            "0",
            "0",
            "0",
            "y1",
            "y2",
        ];
        let load = if up { "v5" } else { "0" };
        let c = net(&[
            ("X1", "subckt", &pins, xp.as_str()),
            ("V5", "vdc", &["v5", "0"], r#"{"v":5}"#),
            ("R1", "res", &["y1", load], r#"{"r":1e4}"#),
            ("R2", "res", &["y2", load], r#"{"r":1e4}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        [v(&op, "y1"), v(&op, "y2")]
    };
    // both enables high: both outputs released
    for up in [false, true] {
        let y = bench(true, true, 0, None, up);
        for (k, &x) in y.iter().enumerate() {
            assert!(if up { x > 4.5 } else { x < 0.1 }, "both disabled, pull {}, y{} = {x:.2} V", if up { "up" } else { "down" }, k + 1);
        }
    }
    // 1G low, 2G high: y1 driven (inverting: C10 = 0 -> high), y2 released: 0 V with the pull-down, 5 V with the pull-up
    let y = bench(false, true, 0, None, false);
    assert!(y[0] > 2.5 && y[0] < 4.2, "1G low, C10 low: y1 = {:.2} V (expected TTL high)", y[0]);
    assert!(y[1] < 0.1, "2G high, pull-down: y2 = {:.2} V (expected released)", y[1]);
    // with the pull-up an LS high output rises to the supply too: the Darlington pull-up sources current only down to
    // VCC - 1.5 V (LS_VOH_DROP), so the driven-high / released difference of y1 is read in the pull-down run above
    let y = bench(false, true, 0, None, true);
    assert!(y[0] > 4.5, "1G low, C10 low, pull-up: y1 = {:.2} V (expected the pull-up above the LS high drop)", y[0]);
    assert!(y[1] > 4.5, "2G high, pull-up: y2 = {:.2} V (expected released)", y[1]);
    // select decode: the selected data input high makes y1 low (inverting); an unselected high input does not
    for sel in 0..4u8 {
        let y = bench(false, false, sel, Some(sel), false);
        assert!(y[0] < 0.6, "sel {sel}, C{} high: y1 = {:.2} V (expected low)", sel, y[0]);
        let other = (sel + 1) % 4;
        let y = bench(false, false, sel, Some(other), false);
        assert!(y[0] > 2.5, "sel {sel}, C{} high: y1 = {:.2} V (expected high)", other, y[0]);
        let y = bench(false, false, sel, None, false);
        assert!(y[0] > 2.5 && y[1] > 2.5, "sel {sel}, data low: y1 = {:.2}, y2 = {:.2} V (expected TTL high)", y[0], y[1]);
    }
}

/// Powered gate records (`inv_p`, `nand2_p`) take their input threshold and output levels from the supply pins: at
/// the supplies of their family (SN74AUP1G00, lvc: 1.8 V, 3.3 V, 5 V; SN74AHC1G14, ahc: 3.3 V and 5 V) an input at
/// 20 % of VCC switches the output high and an input at 80 % switches it low, so the absolute thresholds and output
/// levels move with VCC (a fixed 5 V threshold would keep a 1.44 V input at 1.8 V low). Below the family minimum
/// (ahc: 2.0 V) the engine releases the output. The vendor models in ngspice (10 kOhm load) switch at 0.918 / 0.558 /
/// 0.595 VCC for SN74AHC1G14 (rising; 1.8 V is below the AHC minimum and the TI model reads 0.918 VCC there) and
/// 0.499 / 0.501 / 0.500 VCC for SN74AUP1G00, with output high 1.800 / 3.281 / 4.979 V and 1.772 / 3.266 /
/// 4.948 V: the level follows the supply there too.
#[test]
fn a_powered_gate_record_follows_the_supply() {
    let inv = r#"{"pinout":"A:l Y:r VCC:t GND:b","model":"TEST","equiv":{"type":"gate","variant":"inv_p","p":{"family":"ahc","tpd":4.078e-9,"schmitt":1},"pins":[1,0,2,3]}}"#;
    let nand = r#"{"pinout":"A:l B:l Y:r VCC:t GND:b","model":"TEST","equiv":{"type":"gate","variant":"nand2_p","p":{"family":"lvc","tpd":5.751e-9},"pins":[1,2,0,3,4]}}"#;
    // SN74AHC1G14 as inv_p: A in, Y out (10 kOhm to ground); family ahc runs from 2.0 V to 5.5 V (TI AHC).
    // The subckt pins are in the vendor model's order (SN74AHC1G14: Y A VCC AGND); the record's pins map the engine
    // pins (A, Y, VCC, GND) to them: [1, 0, 2, 3]
    let bench_inv = |vcc: f64, a: f64| -> f64 {
        let c = net(&[
            ("X1", "subckt", &["y", "a", "vcc", "0"], inv),
            ("VCC", "vdc", &["vcc", "0"], &format!(r#"{{"v":{vcc}}}"#)),
            ("VA", "vdc", &["a", "0"], &format!(r#"{{"v":{a}}}"#)),
            ("RL", "res", &["y", "0"], r#"{"r":1e4}"#),
        ]);
        v(&analysis::op(&c).unwrap(), "y")
    };
    for vcc in [3.3, 5.0] {
        let (lo, hi) = (bench_inv(vcc, 0.2 * vcc), bench_inv(vcc, 0.8 * vcc));
        assert!(lo > 0.85 * vcc, "inv_p at {vcc} V: 0.2 VCC in gives {lo:.3} V (expected high near VCC)");
        assert!(hi < 0.15 * vcc, "inv_p at {vcc} V: 0.8 VCC in gives {hi:.3} V (expected low)");
    }
    // below the family minimum (2.0 V) the engine releases the output: 0 V against the pull-down at 1.8 V, whatever
    // the input; the owner's 1.8 V check holds for the lvc part below (AHC is a 2 V to 5.5 V family)
    let released = bench_inv(1.8, 0.2 * 1.8);
    assert!(released < 0.1, "inv_p at 1.8 V: below the family minimum the output should be released, reads {released:.3} V");
    // SN74AUP1G00 as nand2_p with B at VCC: Y = not A; family lvc runs from 1.65 V to 5.5 V. The subckt pins are in
    // the vendor order (SN74AUP1G00: Y A B VCC AGND); the record's pins map the engine pins (A, B, Y, VCC, GND) to
    // them: [1, 2, 0, 3, 4]
    let bench_nand = |vcc: f64, a: f64| -> f64 {
        let c = net(&[
            ("X1", "subckt", &["y", "a", "vcc", "vcc", "0"], nand),
            ("VCC", "vdc", &["vcc", "0"], &format!(r#"{{"v":{vcc}}}"#)),
            ("VA", "vdc", &["a", "0"], &format!(r#"{{"v":{a}}}"#)),
            ("RL", "res", &["y", "0"], r#"{"r":1e4}"#),
        ]);
        v(&analysis::op(&c).unwrap(), "y")
    };
    for vcc in [1.8, 3.3, 5.0] {
        let (lo, hi) = (bench_nand(vcc, 0.2 * vcc), bench_nand(vcc, 0.8 * vcc));
        assert!(lo > 0.85 * vcc, "nand2_p at {vcc} V: 0.2 VCC in gives {lo:.3} V (expected high near VCC)");
        assert!(hi < 0.15 * vcc, "nand2_p at {vcc} V: 0.8 VCC in gives {hi:.3} V (expected low)");
    }
}

/// The 74LV126A record as the live block runs it (`lut2x1`, family lvc at 3.3 V, tt "8", zt "3"): the output follows
/// 1A while 1OE is high and is high-impedance when 1OE is low (0 V against a 10 kOhm pull-down, 3.3 V against a
/// pull-up); the old shipped table (tt "a", no zt) ignored the enable and drove the output always.
#[test]
fn the_74lv126a_record_is_a_tristate_buffer_with_an_active_high_enable() {
    let xp = r#"{"pinout":"1A:l 1OE:l 1Y:r","model":"TEST","equiv":{"type":"gate","variant":"lut2x1","p":{"tt":"8","zt":"3","tpd":6.44e-9,"tr":1.63e-10,"family":"lvc","vcc":3.3},"pins":[0,1,2]}}"#;
    // subckt pins in the vendor order 1A, 1OE, 1Y; Y loaded with 10 kOhm to ground or to 3.3 V
    let bench = |a: bool, oe: bool, up: bool| -> f64 {
        let load = if up { "v33" } else { "0" };
        let c = net(&[
            ("X1", "subckt", &["a", "oe", "y"], xp),
            ("V33", "vdc", &["v33", "0"], r#"{"v":3.3}"#),
            ("VA", "vdc", &["a", "0"], if a { r#"{"v":3.3}"# } else { r#"{"v":0}"# }),
            ("VOE", "vdc", &["oe", "0"], if oe { r#"{"v":3.3}"# } else { r#"{"v":0}"# }),
            ("RL", "res", &["y", load], r#"{"r":1e4}"#),
        ]);
        v(&analysis::op(&c).unwrap(), "y")
    };
    // enabled (1OE high): the output follows 1A, a driven high of about 3.29 V against the 10 kOhm pull-down
    let on_hi = bench(true, true, false);
    assert!(on_hi > 2.5, "1OE high, 1A high: y = {on_hi:.2} V (expected driven high near 3.3 V)");
    let on_lo = bench(false, true, false);
    assert!(on_lo < 0.1, "1OE high, 1A low: y = {on_lo:.2} V (expected low)");
    // disabled (1OE low): released, whatever 1A is
    for a in [false, true] {
        let down = bench(a, false, false);
        assert!(down < 0.1, "1OE low, 1A {}, pull-down: y = {down:.2} V (expected released)", if a { "high" } else { "low" });
        let up = bench(a, false, true);
        assert!(up > 2.5, "1OE low, 1A {}, pull-up: y = {up:.2} V (expected the pull-up to win)", if a { "high" } else { "low" });
    }
}
