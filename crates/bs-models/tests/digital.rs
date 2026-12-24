//! Digital devices (crate::digital) and the digital benches (crate::dbench): PSpice U-devices and
//! LTspice digital A-devices must convert to ngspice-native XSPICE and behave like the documented
//! primitive (truth table, edge, delay, output levels from the supply).

use bs_models::bench::y_at;
use bs_models::ng::{self, Mode, Plot};
use bs_models::parse::{DefRef, Library};
use std::path::Path;
use std::time::Duration;

/// Convert subcircuit `name` of `lib_text` and run it with `bench` (element lines + analysis) in
/// ngspice's native mode.
fn run(lib_text: &str, name: &str, dialect: &str, bench: &[&str]) -> (Plot, String) {
    let mut lib = Library::new();
    lib.load_text(Path::new("mem/dig.lib"), lib_text);
    let i = lib.find_subckt(name, None).unwrap_or_else(|| panic!("no {name}"));
    let deck = bs_models::deck::closure(&lib, DefRef::Subckt(i));
    let conv = bs_models::convert::convert(&lib, &deck, dialect);
    assert!(conv.unsupported().is_none(), "{:?}\n{}", conv.unsupported(), conv.deck.text());
    let mut lines = vec!["* digital test".to_string()];
    lines.extend(conv.deck.lines.iter().cloned());
    lines.extend(bench.iter().map(|s| s.to_string()));
    lines.push(".end".into());
    let text = lines.join("\n");
    match ng::run(&lines, Mode::Native, Duration::from_secs(60)) {
        Ok(p) => (p, text),
        Err(e) => panic!("ngspice: {}\n{text}", e.message),
    }
}

fn at(p: &Plot, v: &str, t: f64) -> f64 {
    y_at(&p.x, p.get(v).unwrap_or_else(|| panic!("no {v}")), t).unwrap()
}

/// First time after `from` where `v` crosses `level` (either direction).
fn cross(p: &Plot, v: &str, level: f64, from: f64) -> Option<f64> {
    let y = p.get(v)?;
    for k in 1..y.len() {
        if p.x[k] <= from {
            continue;
        }
        let (a, b) = (y[k - 1] - level, y[k] - level);
        if a * b <= 0.0 && a != b {
            return Some(p.x[k - 1] + (p.x[k] - p.x[k - 1]) * (a.abs() / (a.abs() + b.abs())));
        }
    }
    None
}

const NAND: &str = "* PSpice 7400-style, timing model after .ends, IO_STD not in the file
.subckt X00 A B Y
+ optional: DPWR=$G_DPWR DGND=$G_DGND
+ params: MNTYMXDLY=0 IO_LEVEL=0
U1 nand(2) DPWR DGND
+ A B Y
+ D_X00 IO_STD MNTYMXDLY={MNTYMXDLY} IO_LEVEL={IO_LEVEL}
.ends
.model D_X00 ugate (TPLHTY=11NS TPLHMX=22NS TPHLTY=7NS TPHLMX=15NS)
";

#[test]
fn pspice_nand_truth_table_and_delays() {
    bs_ngspice::require_ngspice!();
    // A: 0 0 1 1, B: 0 1 0 1 (1 us states)
    let (p, text) = run(NAND, "X00", "pspice", &["VA a 0 PULSE(0 5 2u 1n 1n 2u 4u)", "VB b 0 PULSE(0 5 1u 1n 1n 1u 2u)", "X1 a b y X00", "RL y 0 100k", ".tran 1n 4u"]);
    assert!(text.contains("d_nand") || text.contains("D_NAND"), "{text}");
    let y = |t: f64| at(&p, "v(y)", t);
    // TTL output high sits 1.4 V below the 5 V supply (no load), low at ground
    assert!(y(0.9e-6) > 3.4 && y(1.9e-6) > 3.4 && y(2.9e-6) > 3.4, "{} {} {}", y(0.9e-6), y(1.9e-6), y(2.9e-6));
    assert!(y(3.9e-6) < 0.2, "{}", y(3.9e-6));
    // A and B high from 3 us: output falls after TPHL (7 ns); B low at 4 us is outside the run
    let tf = cross(&p, "v(y)", 1.8, 3.0e-6).unwrap() - 3.0e-6;
    assert!((tf - 7e-9).abs() < 2.5e-9, "tphl {tf}");
    // the shared run: Y rose at 2 us when B fell (A rose): stays high -> check a rising edge by A falling
    let (p2, _) = run(NAND, "X00", "pspice", &["VA a 0 PULSE(5 0 1u 1n 1n 2u 4u)", "VB b 0 5", "X1 a b y X00", "RL y 0 100k", ".tran 1n 2u"]);
    let tr = cross(&p2, "v(y)", 1.8, 1.0e-6).unwrap() - 1.0e-6;
    assert!((tr - 11e-9).abs() < 2.5e-9, "tplh {tr}");
}

const CMOS: &str = "* CD4000-style: OPTIONAL supply pins (default 5 V), and a part with real VDD / VSS pins
.subckt CD4081B A B J
+ optional: VDD=$G_CD4000_VDD VSS=$G_CD4000_VSS
+ params: MNTYMXDLY=0 IO_LEVEL=0
U1 and(2) VDD VSS A B J D_CD4081B IO_4000B MNTYMXDLY={MNTYMXDLY} IO_LEVEL={IO_LEVEL}
.ends
.model D_CD4081B ugate (TPLHTY=125NS TPHLTY=125NS)
.subckt CDX81 A B J VDD VSS
U1 and(2) VDD VSS A B J D_CD4081B IO_4000B
.ends
";

#[test]
fn cmos_outputs_follow_the_supply_and_threshold_is_half_vdd() {
    bs_ngspice::require_ngspice!();
    // default supply ($G_CD4000_VDD): 5 V, 1443 ohm drive (IO_4000B) into 1 Mohm
    let (p, _) = run(CMOS, "CD4081B", "pspice", &["VA a 0 PWL(0 0 1u 0 2u 5)", "VB b 0 5", "X1 a b j CD4081B", "RL j 0 1meg", ".tran 2n 3u"]);
    assert!((at(&p, "v(j)", 2.9e-6) - 5.0 * 1e6 / (1e6 + 1443.0)).abs() < 0.01, "{}", at(&p, "v(j)", 2.9e-6));
    // VDD pin at 10 V: output swings 10 V, input threshold 5 V
    let (p, _) = run(CMOS, "CDX81", "pspice", &["VDD vdd 0 10", "VA a 0 PWL(0 0 1u 0 2u 10)", "VB b 0 10", "X1 a b j vdd 0 CDX81", "RL j 0 1meg", ".tran 2n 3u"]);
    let j = |t: f64| at(&p, "v(j)", t);
    assert!(j(0.9e-6) < 0.1, "{}", j(0.9e-6));
    assert!((j(2.9e-6) - 10.0).abs() < 0.1, "high {}", j(2.9e-6));
    // A crosses 5 V at 1.5 us, the output rises 125 ns later
    let t = cross(&p, "v(j)", 5.0, 1.0e-6).unwrap();
    assert!((t - 1.5e-6 - 125e-9).abs() < 10e-9, "{t}");
}

const DFF: &str = "* PSpice dff(1): positive edge, active-low preset / clear
.subckt X74 PREB CLRB CLK D Q QB
+ optional: DPWR=$G_DPWR DGND=$G_DGND
U1 dff(1) DPWR DGND PREB CLRB CLK D Q QB D_X74 IO_LS
.ends
.model D_X74 ueff (TPPCQHLTY=20NS TPPCQLHTY=20NS TPCLKQLHTY=14NS TPCLKQHLTY=20NS)
";

#[test]
fn pspice_dff_is_edge_triggered() {
    bs_ngspice::require_ngspice!();
    // D high from 0.5 us; clock rises at 1 us (Q -> 1), D low at 1.5 us (no change), clock falls at
    // 2 us (no change), rises at 3 us (Q -> 0); CLRB low at 3.6 us clears (already 0)
    let (p, _) = run(DFF, "X74", "pspice", &["VP preb 0 5", "VC clrb 0 5", "VD d 0 PWL(0 0 0.5u 0 0.501u 5 1.5u 5 1.501u 0)", "VK clk 0 PULSE(0 5 1u 1n 1n 1u 2u)", "X1 preb clrb clk d q qb X74", "RL q 0 100k", "RL2 qb 0 100k", ".tran 2n 3.5u"]);
    let q = |t: f64| at(&p, "v(q)", t);
    assert!(q(0.9e-6) < 0.3, "{}", q(0.9e-6));
    assert!(q(1.4e-6) > 3.0 && q(1.9e-6) > 3.0 && q(2.9e-6) > 3.0, "{} {} {}", q(1.4e-6), q(1.9e-6), q(2.9e-6));
    assert!(q(3.4e-6) < 0.3, "{}", q(3.4e-6));
    assert!(at(&p, "v(qb)", 2.0e-6) < 0.3);
    let t = cross(&p, "v(q)", 1.8, 0.9e-6).unwrap() - 1.0e-6;
    assert!((t - 14e-9).abs() < 3e-9, "clk->q {t}");
}

const LOGICEXP: &str = "* PSpice LOGICEXP + PINDLY (74HC42 style) and a CONSTRAINT
.SUBCKT X42 A_I B_I Y0_O Y1_O Y2_O Y3_O
+ OPTIONAL: DPWR=$G_DPWR DGND=$G_DGND
+ PARAMS: MNTYMXDLY=0 IO_LEVEL=0
U1 LOGICEXP (2,6) DPWR DGND
+ A_I B_I
+ A B Y0 Y1 Y2 Y3
+ D0_GATE IO_HC
+ LOGIC:
+   A = { A_I }
+   B = { B_I }
+   ABAR = { ~A }
+   BBAR = { ~B }
+   Y0 = { ~(BBAR & ABAR) }
+   Y1 = { ~(BBAR & A) }
+   Y2 = { ~(B & ABAR) }
+   Y3 = { ~(B & A) }
U2 PINDLY (4,0,2) DPWR DGND
+ Y0 Y1 Y2 Y3
+ A B
+ Y0_O Y1_O Y2_O Y3_O
+ IO_HC
+ MNTYMXDLY={MNTYMXDLY} IO_LEVEL={IO_LEVEL}
+ PINDLY:
+   Y0_O Y1_O Y2_O Y3_O = { DELAY(-1,18NS,38NS) }
U3 CONSTRAINT(2) DPWR DGND A_I B_I IO_HC
+ WIDTH: NODE = A_I MIN_HI = 10NS
.ENDS
";

#[test]
fn logicexp_pindly_decoder() {
    bs_ngspice::require_ngspice!();
    let (p, text) = run(LOGICEXP, "X42", "pspice", &["VA a 0 PULSE(0 5 1u 1n 1n 1u 2u)", "VB b 0 PULSE(0 5 2u 1n 1n 2u 4u)", "X1 a b y0 y1 y2 y3 X42", ".tran 1n 4u"]);
    assert!(!text.to_ascii_lowercase().contains("\nu3 "), "CONSTRAINT dropped");
    // state (B,A) = 00, 01, 10, 11 -> the selected output is low (HC: 0 / 5 V)
    for (s, low) in [(0usize, "v(y0)"), (1, "v(y1)"), (2, "v(y2)"), (3, "v(y3)")] {
        let t = s as f64 * 1e-6 + 0.9e-6;
        for o in ["v(y0)", "v(y1)", "v(y2)", "v(y3)"] {
            let x = at(&p, o, t);
            if o == low {
                assert!(x < 0.1, "{o} at state {s}: {x}");
            } else {
                assert!(x > 4.9, "{o} at state {s}: {x}");
            }
        }
    }
    let t = cross(&p, "v(y1)", 2.5, 0.99e-6).unwrap() - 1e-6;
    assert!((t - 18e-9).abs() < 2e-9, "PINDLY delay {t}");
}

const LT: &str = "* LTspice digital A-devices
.subckt LTDFF d clk q qn
A1 d 0 clk 0 0 qn q 0 DFLOP Vhigh=5 Td=10n
.ends
.subckt LTSR s r q
A1 s r 0 0 0 0 q 0 SRFLOP Vhigh=5 Ref=2.5
.ends
.subckt LTAND a b y
A1 a b 0 0 0 0 y 0 AND Vhigh=5 Td=20n Rout=10
.ends
.subckt LTDIV clk q
A1 clk 0 0 0 0 0 q 0 COUNTER cycles=4 duty=0.5 Vhigh=5
.ends
";

#[test]
fn ltspice_dflop_srflop_and_counter() {
    bs_ngspice::require_ngspice!();
    let (p, text) = run(LT, "LTDFF", "ltspice", &["VD d 0 PWL(0 0 0.5u 0 0.501u 5 1.5u 5 1.501u 0)", "VK clk 0 PULSE(0 5 1u 1n 1n 1u 2u)", "X1 d clk q qn LTDFF", ".tran 2n 3.5u"]);
    assert!(text.to_ascii_lowercase().contains("d_dff"), "{text}");
    let q = |t: f64| at(&p, "v(q)", t);
    assert!(q(0.9e-6) < 0.1 && q(1.9e-6) > 4.9 && q(2.9e-6) > 4.9 && q(3.4e-6) < 0.1, "{} {} {} {}", q(0.9e-6), q(1.9e-6), q(2.9e-6), q(3.4e-6));
    assert!(at(&p, "v(qn)", 1.9e-6) < 0.1);
    let t = cross(&p, "v(q)", 2.5, 0.9e-6).unwrap() - 1.0e-6;
    assert!((t - 10e-9).abs() < 2e-9, "Td {t}");

    let (p, _) = run(LT, "LTSR", "ltspice", &["VS s 0 PULSE(0 5 1u 1n 1n 0.2u 10u)", "VR r 0 PULSE(0 5 2u 1n 1n 0.2u 10u)", "X1 s r q LTSR", ".tran 2n 3u"]);
    let q = |t: f64| at(&p, "v(q)", t);
    assert!(q(0.9e-6) < 0.1 && q(1.5e-6) > 4.9 && q(2.5e-6) < 0.1, "{} {} {}", q(0.9e-6), q(1.5e-6), q(2.5e-6));

    let (p, _) = run(LT, "LTAND", "ltspice", &["VA a 0 PULSE(0 5 1u 1n 1n 1u 2u)", "VB b 0 5", "X1 a b y LTAND", "RL y 0 1k", ".tran 1n 2u"]);
    // 5 V through Rout 10 ohm into 1 kohm
    assert!((at(&p, "v(y)", 1.5e-6) - 5.0 * 1000.0 / 1010.0).abs() < 0.02, "{}", at(&p, "v(y)", 1.5e-6));
    let t = cross(&p, "v(y)", 2.5, 0.99e-6).unwrap() - 1.0e-6;
    assert!((t - 20e-9).abs() < 2e-9, "AND Td {t}");

    // divide by 4: one output period per four clock periods
    let (p, _) = run(LT, "LTDIV", "ltspice", &["VK clk 0 PULSE(0 1 0.5u 1n 1n 0.5u 1u)", "X1 clk q LTDIV", ".tran 5n 20u"]);
    let mut rises = vec![];
    let mut t = 0.0;
    while let Some(x) = cross(&p, "v(q)", 2.5, t) {
        if at(&p, "v(q)", (x + 1e-8).min(20e-6)) > 2.5 {
            rises.push(x);
        }
        t = x + 1e-8;
    }
    assert!(rises.len() >= 3, "{rises:?}");
    let per = rises[2] - rises[1];
    assert!((per - 4e-6).abs() < 0.1e-6, "counter period {per}");
}

#[test]
fn ltspice_digital_library_symbol_params_get_defaults() {
    bs_ngspice::require_ngspice!();
    // 74HC_v-style: the header default names the symbol parameter the library never defines
    let lib = ".subckt 74HCX00 A B Y VCC VGND vcc1={vcc} speed1={speed} tripdt1={tripdt}\n.param td1=1e-9*(9-3-3)*4.0/({vcc1}-0.5)*{speed1}\nA1 A B 0 0 0 Y 0 0 AND Vhigh={vcc1} Ref={vcc1/2} td={td1}\n.ends\n";
    let (p, text) = run(lib, "74HCX00", "ltspice", &["VCC vcc 0 5", "VA a 0 PULSE(0 5 1u 1n 1n 1u 2u)", "VB b 0 5", "X1 a b y vcc 0 74HCX00", "RL y 0 100k", ".tran 1n 2u"]);
    assert!(text.contains("vcc1=5"), "{text}");
    // pin 6 is the inverted output: `A1 A B 0 0 0 Y 0 0 AND` is the NAND of the 74HC00 model
    assert!(at(&p, "v(y)", 0.9e-6) > 4.9 && at(&p, "v(y)", 1.5e-6) < 0.05, "{text}");
    let t = cross(&p, "v(y)", 2.5, 0.99e-6).unwrap() - 1.0e-6;
    // td1 = 1e-9*3*4/4.5 = 2.67 ns
    assert!((t - 2.67e-9).abs() < 1.5e-9, "{t}");
}

/// The whole validation path on the logic and timer benches (Worker -> dbench).
#[test]
fn logic_and_timer_benches() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-dig-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("x00.lib"), NAND).unwrap();
    // a 555 as LTspice libraries model it: two comparators (B-sources) and an SRFLOP, discharge switch
    let t555 = "* behavioural 555
.subckt T555 GND TRIG OUT RESET CTRL THRES DISCH VCC
R1 VCC CTRL 5k
R2 CTRL n1 5k
R3 n1 GND 5k
B1 s GND V=(V(n1)>V(TRIG))?5:0
B2 r GND V=((V(THRES)>V(CTRL))|(V(RESET)<0.7))?5:0
A1 s r 0 0 0 qn q GND SRFLOP Vhigh=5 Ref=2.5
E1 OUT GND q GND 1
S1 DISCH GND qn GND SDIS
.model SDIS SW(Vt=2.5 Vh=0.1 Ron=10 Roff=1e9)
.ends
";
    std::fs::write(dir.join("t555.lib"), t555).unwrap();
    let mut w = bs_models::validate::Worker::new(vec![]);
    let job = |kind: &str, file: &str, mpn: &str, line: usize, pins: &[&str]| bs_models::validate::Job { id: mpn.into(), mpn: mpn.into(), kind: kind.into(), ty: "subckt".into(), path: dir.join(file), line, pins: pins.iter().map(|s| s.to_string()).collect(), raw_failed: None, relax: 0, skip: Vec::new() };
    let o = w.validate(&job("logic", "x00.lib", "74X00", 2, &["A", "B", "Y"]));
    assert!(o.status == "converted" || o.status == "works", "{o:?}");
    assert_eq!(o.m.get("tt"), Some(&1.0), "{o:?}");
    assert_eq!(o.m.get("n_out"), Some(&1.0), "{o:?}");
    let tpd = o.m["tpd"];
    assert!(tpd > 5e-9 && tpd < 14e-9, "{tpd}");
    let o = w.validate(&job("timer", "t555.lib", "T555", 2, &["GND", "TRIG", "OUT", "RESET", "CTRL", "THRES", "DISCH", "VCC"]));
    assert!(o.status == "converted" || o.status == "works", "{o:?}");
    let f = o.m["f"];
    assert!((f / 6.86e3 - 1.0).abs() < 0.15, "{f} {o:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Simulate runs PSpice U-devices through the conversion (IO model levels), not ngspice's ps mode
/// (0 / 3.3 V outputs).
#[test]
fn simulate_uses_the_converted_udevices() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-dig-acc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("x00.lib"), NAND).unwrap();
    let json = r#"{"bsc":1,"name":"nand","parts":[
      {"id":"U1","type":"subckt","pins":[[0,4],[0,4],[8,0]],"p":{"model":"X00","lib":"x00.lib","pinout":"A:l B:l Y:r"}},
      {"id":"R1","type":"res","pins":[[8,0],[0,4]],"p":{"r":100000}},
      {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[{"name":"Y","at":[8,0]}]}"#;
    let r = bs_models::accurate::simulate_accurate(json, "op", &serde_json::json!({}), &dir).unwrap_or_else(|e| panic!("{e:?}"));
    let w: bs_ngspice::NgWaves = serde_json::from_value(r["waves"].clone()).unwrap();
    let v = w.get("V(Y)").unwrap_or_else(|| panic!("no V(Y): {r}")).values[0];
    // inputs low: NAND high, TTL output 1.4 V below the 5 V supply through 96.4 ohm into 100 kohm
    assert!((v - 3.6 * 1e5 / (1e5 + 96.4)).abs() < 0.02, "{v} {}", r["diags"]);
    assert!(r["diags"].to_string().contains("XSPICE"), "{}", r["diags"]);
    let _ = std::fs::remove_dir_all(&dir);
}

const STIM: &str = "* TI-style internal clock (STIM with REPEAT FOREVER) and an input pull-down
.subckt CLKBUF EN Y
+ optional: DPWR=$G_DPWR DGND=$G_DGND
U_CLK STIM(1,1) $G_DPWR $G_DGND DCLK IO_STM IO_LEVEL=0 0 0 +0us 1 REPEAT FOREVER +50ns 0 +50ns 1 ENDREPEAT
UPD pulldn(1) DPWR DGND EN IO_STD
U1 and(2) DPWR DGND DCLK EN Y D0_GATE IO_HC
.ends
";

#[test]
fn stim_repeat_and_pulldown() {
    bs_ngspice::require_ngspice!();
    // EN open (pulled down): Y low; EN driven high: Y is the 10 MHz clock
    let (p, _) = run(STIM, "CLKBUF", "pspice", &["X1 en y CLKBUF", "RL y 0 1meg", "REN en 0 1meg", ".tran 1n 1u"]);
    assert!(p.get("v(y)").unwrap().iter().all(|v| *v < 0.1), "EN pulled down: Y must stay low");
    let (p, _) = run(STIM, "CLKBUF", "pspice", &["VEN en 0 5", "X1 en y CLKBUF", "RL y 0 1meg", ".tran 1n 1u"]);
    let mut n = 0;
    let mut t = 0.0;
    while let Some(x) = cross(&p, "v(y)", 2.5, t) {
        n += 1;
        t = x + 1e-9;
    }
    assert!((18..=21).contains(&n), "{n} edges in 1 us (10 MHz)");
}

const ADCDAC: &str = "* PSpice dc_prim-style 4-bit ADC feeding a 4-bit DAC
.subckt ADC4 IN REF GND CNVRT STAT OVR DB3 DB2 DB1 DB0
+ optional: DPWR=$G_DPWR DGND=$G_DGND
U1 ADC(4) DPWR DGND IN REF GND CNVRT STAT OVR DB3 DB2 DB1 DB0 ADC4_TIMING IO_HCT
.MODEL ADC4_TIMING UADC
.ends
.subckt DAC4 OUT REF GND DB3 DB2 DB1 DB0
+ optional: DPWR=$G_DPWR DGND=$G_DGND
U1 DAC(4) DPWR DGND OUT REF GND DB3 DB2 DB1 DB0 DAC4_TIMING IO_HCT
.MODEL DAC4_TIMING UDAC
.ends
.subckt ROUNDTRIP IN OUT
VR ref 0 1.6
X1 IN ref 0 0 st ov d3 d2 d1 d0 ADC4
X2 OUT ref 0 d3 d2 d1 d0 DAC4
.ends
";

#[test]
fn adc_dac_roundtrip() {
    bs_ngspice::require_ngspice!();
    // 1.6 V full scale, 16 codes of 0.1 V: 0.73 V -> code 7 -> 0.7 V
    let (p, text) = run(ADCDAC, "ROUNDTRIP", "pspice", &["VI in 0 PWL(0 0.73 1u 0.73 1.001u 1.25)", "X1 in out ROUNDTRIP", "RL out 0 1meg", ".tran 10n 2u"]);
    assert!((at(&p, "v(out)", 0.9e-6) - 0.7).abs() < 1e-3, "{} {text}", at(&p, "v(out)", 0.9e-6));
    assert!((at(&p, "v(out)", 1.9e-6) - 1.2).abs() < 1e-3, "{}", at(&p, "v(out)", 1.9e-6));
}

const LTSPECIAL: &str = "* LTspice special-function A-devices
.subckt LTMOD fm am c s
A1 fm am 0 0 0 c s 0 MODULATOR mark=2meg space=1meg
.ends
.subckt LTSH in clk out
A1 in 0 clk 0 0 0 out 0 SAMPLEHOLD
.ends
.subckt LTTH in sh out
A1 in 0 0 sh 0 0 out 0 SAMPLEHOLD
.ends
.subckt LTVAR vb out
A1 0 vb 0 0 0 0 out 0 VARISTOR rclamp=10
.ends
";

#[test]
fn ltspice_modulator_samplehold_varistor() {
    bs_ngspice::require_ngspice!();
    // FM = 1 -> mark 2 MHz, amplitude V(AM) = 2: SIN starts at 0, COS at 2, period 0.5 us
    let (p, _) = run(LTSPECIAL, "LTMOD", "ltspice", &["VF fm 0 1", "VA am 0 2", "X1 fm am c s LTMOD", ".tran 1n 1u"]);
    assert!(at(&p, "v(s)", 0.0).abs() < 1e-6 && (at(&p, "v(c)", 0.0) - 2.0).abs() < 1e-6);
    assert!((at(&p, "v(s)", 0.125e-6) - 2.0).abs() < 0.02, "{}", at(&p, "v(s)", 0.125e-6));
    assert!((at(&p, "v(c)", 0.25e-6) + 2.0).abs() < 0.02, "{}", at(&p, "v(c)", 0.25e-6));
    // sampled on the rising CLK edge at 1 us (input ramp 1 V/us): holds 1 V until the next edge at 3 us
    let (p, _) = run(LTSPECIAL, "LTSH", "ltspice", &["VI in 0 PWL(0 0 4u 4)", "VK clk 0 PULSE(0 1 1u 1n 1n 1u 2u)", "X1 in clk out LTSH", ".tran 5n 4u"]);
    assert!((at(&p, "v(out)", 2.5e-6) - 1.0).abs() < 0.02, "{}", at(&p, "v(out)", 2.5e-6));
    assert!((at(&p, "v(out)", 3.5e-6) - 3.0).abs() < 0.02, "{}", at(&p, "v(out)", 3.5e-6));
    // track while S/H is high (until 2 us), then hold 2 V
    let (p, _) = run(LTSPECIAL, "LTTH", "ltspice", &["VI in 0 PWL(0 0 4u 4)", "VS sh 0 PWL(0 1 2u 1 2.001u 0)", "X1 in sh out LTTH", ".tran 5n 4u"]);
    assert!((at(&p, "v(out)", 1.5e-6) - 1.5).abs() < 0.02 && (at(&p, "v(out)", 3.5e-6) - 2.0).abs() < 0.02, "{} {}", at(&p, "v(out)", 1.5e-6), at(&p, "v(out)", 3.5e-6));
    // clamp at 5 V through 10 ohm: 10 V through 100 ohm -> 5 + 5 V * 10/110
    let (p, _) = run(LTSPECIAL, "LTVAR", "ltspice", &["VB vb 0 5", "VD d 0 10", "RD d out 100", "X1 vb out LTVAR", ".op"]);
    let v = p.get("v(out)").unwrap()[0];
    assert!((v - (5.0 + 5.0 * 10.0 / 110.0)).abs() < 1e-3, "{v}");
}

/// A PULLUP / PULLDN takes its resistance from its I/O model (`DRVH`, `DRVL`): 330 Ohm to 5 V and 100 Ohm to ground, not
/// a fixed 10 kOhm.
#[test]
fn a_pull_resistor_has_the_resistance_of_its_io_model() {
    const LIB: &str = "* pulls
.subckt PU330 A
+ optional: DPWR=$G_DPWR DGND=$G_DGND
U1 pullup(1) DPWR DGND
+ A
+ IO_PU330 IO_LEVEL=1
.ends
.model IO_PU330 uio (DRVH=330 DRVL=1MEG)
.subckt PD100 A
+ optional: DPWR=$G_DPWR DGND=$G_DGND
U1 pulldn(1) DPWR DGND
+ A
+ IO_PD100 IO_LEVEL=1
.ends
.model IO_PD100 uio (DRVL=100 DRVH=1MEG)
";
    let load = |name: &str| run(LIB, name, "pspice", &["RL a 0 330", "VS s 0 5", "RS s a 1e9", &format!("X1 a {name}"), ".op"]).0.get("v(a)").unwrap()[0];
    assert!((load("PU330") - 2.5).abs() < 0.01, "{}", load("PU330"));
    let p = run(LIB, "PD100", "pspice", &["VS s 0 5", "RS s a 400", "X1 a PD100", ".op"]).0;
    assert!((p.get("v(a)").unwrap()[0] - 1.0).abs() < 0.01, "{:?}", p.get("v(a)"));
}

/// 74HC378: the gate that feeds the flip-flop writes its output `IN`, beside a tri-state buffer on the same node. The gate's output kept
/// its capitals, so the node had two halves and the flip-flop read only the buffer: Q never went high.
#[test]
fn an_and_or_gate_and_a_tristate_buffer_share_one_node() {
    bs_ngspice::require_ngspice!();
    let lib = "* 74HC378 cell
.subckt REG GB CLK D Q
+ optional: DPWR=$G_DPWR DGND=$G_DGND
+ params: MNTYMXDLY=0 IO_LEVEL=0
USET inva(2) DPWR DGND
+ GB D   G2 DBAR
+ D_1 IO_HC MNTYMXDLY={MNTYMXDLY} IO_LEVEL={IO_LEVEL}
UNXOR nxor DPWR DGND
+ GB G2   EN
+ D0_GATE IO_HC
UIN buf3 DPWR DGND
+ $D_X   EN   IN
+ D0_TGATE IO_HC
UINV inva(2) DPWR DGND
+ GB DBAR   G DD
+ D0_GATE IO_HC
UAO ao(2,2) DPWR DGND
+ G DD GB QBUF   IN
+ D0_GATE IO_HC IO_LEVEL={IO_LEVEL}
UDFF dff(1) DPWR DGND
+ $D_HI $D_HI CLK   IN   QBUF $D_NC
+ D_2 IO_HC MNTYMXDLY={MNTYMXDLY}
UQOUT buf DPWR DGND
+ QBUF   Q
+ D_3 IO_HC MNTYMXDLY={MNTYMXDLY} IO_LEVEL={IO_LEVEL}
.ends
.model D_1 ugate (tplhmn=5ns tphlmn=5ns)
.model D_2 ueff (twclklmn=25ns twclkhmn=25ns tsudclkmn=20ns thdclkmn=5ns)
.model D_3 ugate (tplhty=15ns tplhmx=40ns tphlty=15ns tphlmx=40ns)
";
    // enabled: D is taken at the edges at 1 us (1) and 3 us (0); not enabled from 4.2 us: D high at the edge at 5 us changes nothing
    let bench = ["VG gb 0 PWL(0 0 4.2u 0 4.201u 5)", "VD d 0 PWL(0 5 2u 5 2.001u 0 4.2u 0 4.201u 5)", "VK clk 0 PULSE(0 5 1u 1n 1n 1u 2u)", "X1 gb clk d q REG", "RL q 0 100k", ".tran 1n 6u"];
    let (p, text) = run(lib, "REG", "pspice", &bench);
    let q = |t: f64| at(&p, "v(q)", t);
    assert!(q(1.5e-6) > 4.0 && q(2.9e-6) > 4.0, "{} {}\n{text}", q(1.5e-6), q(2.9e-6));
    assert!(q(3.5e-6) < 0.5 && q(5.5e-6) < 0.5, "{} {}", q(3.5e-6), q(5.5e-6));
}
