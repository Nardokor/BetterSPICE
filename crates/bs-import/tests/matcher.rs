//! Unit tests per matching rule: build a tiny intermediate schematic by hand and check the device type,
//! variant, parameters and that every pin lands on the right BetterSPICE pin.

use std::collections::BTreeMap;

use bs_import::ir::*;
use bs_import::matcher::{self, Dev, Outcome};
use bs_import::netlist;

struct B {
    ir: Ir,
}

impl B {
    fn new() -> B {
        let mut ir = Ir { format: "kicad".into(), file: "test.kicad_sch".into(), iu_per_mm: 10000.0, iu_per_grid: 12700, ..Default::default() };
        ir.sheets.push(SheetInst { path: "/".into(), file: "test.kicad_sch".into(), name: "test".into(), parent: None, bbox: None });
        B { ir }
    }
    /// Add one placed unit. Pins: (number, name, electrical type); each pin gets its own point.
    fn sym(&mut self, reference: &str, lib_id: &str, value: &str, unit: i32, pins: &[(&str, &str, &str)], fields: &[(&str, &str)]) -> &mut B {
        let k = self.ir.syms.len() as i64;
        let mut f: BTreeMap<String, String> = fields.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        f.insert("Reference".into(), reference.into());
        f.insert("Value".into(), value.into());
        let footprint = f.get("Footprint").cloned().unwrap_or_default();
        let sp: Vec<SymPin> = pins
            .iter()
            .enumerate()
            .map(|(i, (n, nm, t))| SymPin { number: n.to_string(), name: nm.to_string(), etype: t.to_string(), at: (k * 1_000_000 + i as i64 * 25400, 0), hidden: false, side: if i % 2 == 0 { 'l' } else { 'r' } })
            .collect();
        self.ir.syms.push(Sym {
            sheet: 0,
            reference: reference.into(),
            unit,
            unit_count: 1,
            lib_id: lib_id.into(),
            value: value.into(),
            footprint,
            description: f.get("Description").cloned().unwrap_or_default(),
            fields: f,
            pins: sp,
            in_sim: true,
            at: (k * 1_000_000, 0),
            ..Default::default()
        });
        self
    }
    fn run(&self) -> Vec<matcher::Matched> {
        let nl = netlist::build(&self.ir);
        matcher::match_all(&self.ir, &nl)
    }
}

/// Our pin name -> source pin numbers ("1+2") for a device.
fn pins(m: &matcher::Matched, d: &Dev) -> BTreeMap<String, String> {
    d.names.iter().zip(d.map.iter()).map(|(n, v)| (n.clone(), v.iter().map(|&i| m.comp.pins[i].number.clone()).collect::<Vec<_>>().join("+"))).collect()
}

fn one(b: &B) -> (matcher::Matched, Dev) {
    let ms = b.run();
    assert_eq!(ms.len(), 1, "expected one component");
    let m = ms.into_iter().next().unwrap();
    let d = match &m.outcome {
        Outcome::Devices(d) => {
            assert_eq!(d.len(), 1, "expected one device, got {:?}", d.iter().map(|x| &x.ty).collect::<Vec<_>>());
            d[0].clone()
        }
        o => panic!("not matched: {o:?}"),
    };
    (m, d)
}

fn pm(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn resistor_value_and_pins() {
    let mut b = B::new();
    b.sym("R1", "Device:R", "4k7", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "res");
    assert_eq!(d.p["r"], 4700.0);
    assert_eq!(pins(&m, &d), pm(&[("a", "1"), ("b", "2")]));
}

#[test]
fn value_from_part_number_when_value_is_a_footprint_string() {
    let mut b = B::new();
    b.sym("C3", "Lib:CL05A105KA5NQNC", "CL05A105KA5NQNC", 1, &[("1", "1", "passive"), ("2", "2", "passive")], &[]);
    let (_, d) = one(&b);
    assert_eq!(d.ty, "cap");
    assert!((d.p["c"].as_f64().unwrap() - 1e-6).abs() < 1e-12);
}

#[test]
fn polarized_capacitor_pin1_is_plus() {
    let mut b = B::new();
    b.sym("C1", "Device:C_Polarized", "100u", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "cap");
    assert_eq!(d.variant.as_deref(), Some("polarized"));
    assert_eq!(pins(&m, &d), pm(&[("a", "1"), ("b", "2")]));
}

#[test]
fn unpolarized_description_is_not_polarized() {
    let mut b = B::new();
    b.sym("C2", "Device:C", "100n", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[("Description", "Unpolarized capacitor")]);
    let (_, d) = one(&b);
    assert_eq!(d.variant, None);
}

#[test]
fn kicad_diode_pin1_is_cathode() {
    let mut b = B::new();
    b.sym("D1", "Device:D", "1N4148", 1, &[("1", "K", "passive"), ("2", "A", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "diode");
    assert_eq!(pins(&m, &d), pm(&[("anode", "2"), ("cathode", "1")]));
}

#[test]
fn unnamed_diode_pins_use_the_package_table() {
    let mut b = B::new();
    b.sym("D2", "Lib:SS34", "SS34", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[("Footprint", "Diode_SMD:D_SMA")]);
    let (m, d) = one(&b);
    assert_eq!(d.variant.as_deref(), Some("schottky"));
    assert_eq!(pins(&m, &d), pm(&[("anode", "2"), ("cathode", "1")]));
}

#[test]
fn to126_bjt_numbering_is_e_c_b() {
    // BD139 / D882 in TO-126: pin 1 emitter, 2 collector, 3 base (TO-220 TIP31: base, collector, emitter)
    for (val, lib) in [("BD139", "Lib:BD139"), ("D882", "Lib:D882")] {
        let mut b = B::new();
        b.sym("Q1", lib, val, 1, &[("1", "~", "passive"), ("2", "~", "passive"), ("3", "~", "passive")], &[("Footprint", "Package_TO_SOT_THT:TO-126-3_Vertical")]);
        let (m, d) = one(&b);
        assert_eq!(d.ty, "npn", "{val}");
        assert_eq!(pins(&m, &d), pm(&[("b", "3"), ("c", "2"), ("e", "1")]), "{val}");
    }
    let mut b = B::new();
    b.sym("Q2", "Lib:TIP31C", "TIP31C", 1, &[("1", "~", "passive"), ("2", "~", "passive"), ("3", "~", "passive")], &[("Footprint", "Package_TO_SOT_THT:TO-220-3_Vertical")]);
    let (m, d) = one(&b);
    assert_eq!(pins(&m, &d), pm(&[("b", "1"), ("c", "2"), ("e", "3")]));
}

#[test]
fn zener_voltage_from_name() {
    let mut b = B::new();
    b.sym("D3", "Diode:BZV55B9V1", "BZV55B9V1", 1, &[("1", "K", "passive"), ("2", "A", "passive")], &[]);
    let (_, d) = one(&b);
    assert_eq!(d.variant.as_deref(), Some("zener"));
    assert!((d.p["bv"].as_f64().unwrap() - 9.1).abs() < 1e-9);
}

#[test]
fn bjt_by_names_any_order() {
    let mut b = B::new();
    b.sym("Q1", "Device:Q_NPN_EBC", "BC547", 1, &[("1", "E", "passive"), ("2", "B", "input"), ("3", "C", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "npn");
    assert_eq!(pins(&m, &d), pm(&[("c", "3"), ("b", "2"), ("e", "1")]));
}

#[test]
fn kicad_q_name_suffix_order_when_pins_are_unnamed() {
    let mut b = B::new();
    b.sym("Q2", "Device:Q_PNP_BCE", "BC557", 1, &[("1", "~", "passive"), ("2", "~", "passive"), ("3", "~", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "pnp");
    assert_eq!(pins(&m, &d), pm(&[("b", "1"), ("c", "2"), ("e", "3")]));
}

#[test]
fn p_channel_mosfet() {
    let mut b = B::new();
    b.sym("Q3", "Transistor_FET:AO3401A", "AO3401A", 1, &[("1", "G", "input"), ("2", "S", "passive"), ("3", "D", "passive")], &[("Description", "-4A Id, -30V Vds, P-Channel MOSFET")]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "pmos");
    assert_eq!(pins(&m, &d), pm(&[("d", "3"), ("g", "1"), ("s", "2")]));
}

#[test]
fn power_mosfet_with_several_source_pins_joins_them() {
    let mut b = B::new();
    b.sym("Q4", "Transistor_FET:CSD18540Q5B", "CSD18540Q5B", 1, &[("1", "S", "passive"), ("2", "S", "passive"), ("3", "S", "passive"), ("4", "G", "input"), ("5", "D", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "nmos");
    assert_eq!(d.variant.as_deref(), Some("power"));
    assert_eq!(pins(&m, &d)["s"], "1+2+3");
}

#[test]
fn dual_opamp_units_share_supply() {
    let mut b = B::new();
    b.sym("U1", "Amplifier_Operational:LM358", "LM358", 1, &[("1", "~", "output"), ("2", "-", "input"), ("3", "+", "input")], &[]);
    b.sym("U1", "Amplifier_Operational:LM358", "LM358", 2, &[("5", "+", "input"), ("6", "-", "input"), ("7", "~", "output")], &[]);
    b.sym("U1", "Amplifier_Operational:LM358", "LM358", 3, &[("4", "V-", "power_in"), ("8", "V+", "power_in")], &[]);
    let ms = b.run();
    assert_eq!(ms.len(), 1);
    let m = &ms[0];
    let Outcome::Devices(ds) = &m.outcome else { panic!("not matched") };
    assert_eq!(ds.len(), 2, "two op-amps");
    for d in ds {
        assert_eq!(d.ty, "opamp");
        assert_eq!(d.variant.as_deref(), Some("5pin"));
        let p = pins(m, d);
        assert_eq!(p["v+"], "8");
        assert_eq!(p["v−"], "4");
    }
    let a = ds.iter().find(|d| d.id == "U1A").unwrap();
    assert_eq!(pins(m, a), pm(&[("in+", "3"), ("in−", "2"), ("out", "1"), ("v+", "8"), ("v−", "4")]));
    let bb = ds.iter().find(|d| d.id == "U1B").unwrap();
    assert_eq!(pins(m, bb), pm(&[("in+", "5"), ("in−", "6"), ("out", "7"), ("v+", "8"), ("v−", "4")]));
}

#[test]
fn single_symbol_dual_opamp_split_by_channel_tags() {
    let mut b = B::new();
    b.sym("U2", "Lib:TLV9062IDGKR", "TLV9062IDGKR", 1, &[("1", "OUT1", "output"), ("2", "IN1-", "input"), ("3", "IN1+", "input"), ("4", "V-", "power_in"), ("5", "IN2+", "input"), ("6", "IN2-", "input"), ("7", "OUT2", "output"), ("8", "V+", "power_in")], &[]);
    let ms = b.run();
    let m = &ms[0];
    let Outcome::Devices(ds) = &m.outcome else { panic!("not matched: {:?}", m.outcome) };
    assert_eq!(ds.len(), 2);
    let d2 = ds.iter().find(|d| d.id == "U22").unwrap();
    assert_eq!(pins(m, d2), pm(&[("in+", "5"), ("in−", "6"), ("out", "7"), ("v+", "8"), ("v−", "4")]));
}

#[test]
fn quad_nand_per_unit_gates() {
    let mut b = B::new();
    for (u, (a, bb, y)) in [(1, ("1", "2", "3")), (2, ("4", "5", "6")), (3, ("9", "10", "8")), (4, ("12", "13", "11"))] {
        b.sym("U3", "74xx:74HC00", "74HC00", u, &[(a, "~", "input"), (bb, "~", "input"), (y, "~", "output")], &[]);
    }
    b.sym("U3", "74xx:74HC00", "74HC00", 5, &[("14", "VCC", "power_in"), ("7", "GND", "power_in")], &[]);
    let ms = b.run();
    let m = &ms[0];
    let Outcome::Devices(ds) = &m.outcome else { panic!("not matched: {:?}", m.outcome) };
    assert_eq!(ds.len(), 4);
    let c = ds.iter().find(|d| d.id == "U3C").unwrap();
    assert_eq!(c.ty, "gate");
    assert_eq!(c.variant.as_deref(), Some("nand2_p"));
    assert_eq!(pins(m, c), pm(&[("in1", "9"), ("in2", "10"), ("out", "8"), ("VCC", "14"), ("GND", "7")]));
}

#[test]
fn ams1117_from_value_and_package() {
    let mut b = B::new();
    b.sym("U4", "Regulator_Linear:AMS1117-3.3", "AMS1117-3.3", 1, &[("1", "GND", "power_in"), ("2", "VO", "power_out"), ("3", "VI", "power_in")], &[("Footprint", "Package_TO_SOT_SMD:SOT-223-3_TabPin2")]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "ldo");
    assert_eq!(d.p["vset"], 3.3);
    let p = pins(&m, &d);
    assert_eq!(p["IN"], "3");
    assert_eq!(p["OUT"], "2");
    assert_eq!(p["GND"], "1");
}

#[test]
fn sot23_5_ldo_with_enable() {
    let mut b = B::new();
    b.sym("U5", "Lib:LP5907MFX-3.3", "LP5907MFX-3.3", 1, &[("1", "IN", "power_in"), ("2", "GND", "power_in"), ("3", "EN", "input"), ("4", "NC", "no_connect"), ("5", "OUT", "power_out")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "ldo");
    assert_eq!(d.variant.as_deref(), Some("en5"));
    // the NC pin stays open on our side (it is not connected inside the part)
    assert_eq!(pins(&m, &d), pm(&[("IN", "1"), ("GND", "2"), ("EN", "3"), ("NC", ""), ("OUT", "5")]));
}

#[test]
fn timer_555_by_names() {
    let mut b = B::new();
    b.sym("U6", "Timer:NE555P", "NE555P", 1, &[("1", "GND", "power_in"), ("2", "TR", "input"), ("3", "Q", "output"), ("4", "R", "input"), ("5", "CV", "input"), ("6", "THR", "input"), ("7", "DIS", "input"), ("8", "VCC", "power_in")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "timer555");
    assert_eq!(pins(&m, &d), pm(&[("GND", "1"), ("TRIG", "2"), ("OUT", "3"), ("RESET", "4"), ("CTRL", "5"), ("THR", "6"), ("DIS", "7"), ("VCC", "8")]));
}

#[test]
fn relay_spdt_by_names() {
    let mut b = B::new();
    b.sym("K1", "Relay:G5LE-1", "G5LE-1", 1, &[("1", "A1", "passive"), ("2", "A2", "passive"), ("3", "COM", "passive"), ("4", "NC", "passive"), ("5", "NO", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "relay");
    assert_eq!(d.variant.as_deref(), Some("spdt"));
    assert_eq!(pins(&m, &d), pm(&[("coil+", "1"), ("coil−", "2"), ("com", "3"), ("no", "5"), ("nc", "4")]));
}

#[test]
fn push_button_and_header() {
    let mut b = B::new();
    b.sym("SW1", "Switch:SW_Push", "SW_Push", 1, &[("1", "1", "passive"), ("2", "2", "passive")], &[]);
    let (m, d) = one(&b);
    assert_eq!((d.ty.as_str(), d.variant.as_deref()), ("sw", Some("push_no")));
    assert_eq!(pins(&m, &d), pm(&[("com", "1"), ("a", "2")]));
    let mut b = B::new();
    b.sym("J1", "Connector_Generic:Conn_01x04", "Conn_01x04", 1, &[("1", "Pin_1", "passive"), ("2", "Pin_2", "passive"), ("3", "Pin_3", "passive"), ("4", "Pin_4", "passive")], &[]);
    for (k, p) in b.ir.syms[0].pins.iter_mut().enumerate() {
        p.side = 'l';
        p.at = (0, k as i64 * 25400);
    }
    let (_, d) = one(&b);
    assert_eq!((d.ty.as_str(), d.variant.as_deref()), ("conn", Some("1xN")));
    assert_eq!(d.p["n"], 4);
}

#[test]
fn unknown_ic_is_a_box_with_every_pin() {
    let mut b = B::new();
    b.sym("U7", "Lib:XYZ123", "XYZ123", 1, &[("1", "VDD", "power_in"), ("2", "GND", "power_in"), ("3", "SDA", "bidirectional"), ("4", "SCL", "input"), ("5", "INT", "output"), ("6", "~{RESET}", "input")], &[]);
    let ms = b.run();
    match &ms[0].outcome {
        Outcome::Unmatched(d, why) => {
            assert_eq!(d.ty, "subckt");
            assert_eq!(d.names.len(), 6);
            assert!(why.contains("U7") && why.contains("XYZ123") && why.contains("not recognised"), "{why}");
            assert!(d.p["pinout"].as_str().unwrap().contains("RESET:"));
        }
        o => panic!("expected a box, got {o:?}"),
    }
}

#[test]
fn kicad_sim_fields_sine_source() {
    let mut b = B::new();
    b.sym("V1", "Simulation_SPICE:VSIN", "VSIN", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[("Sim.Device", "V"), ("Sim.Type", "SIN"), ("Sim.Params", "dc=0 ampl=1 f=1k"), ("Sim.Pins", "1=+ 2=-")]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "vsin");
    assert_eq!(d.p["amp"], 1.0);
    assert_eq!(d.p["freq"], 1000.0);
    assert_eq!(d.confidence, 1.0);
    assert_eq!(pins(&m, &d), pm(&[("+", "1"), ("−", "2")]));
}

#[test]
fn kicad_sim_pins_reorder_a_transistor() {
    let mut b = B::new();
    b.sym("Q5", "Lib:MyNPN", "2N3904", 1, &[("1", "~", "passive"), ("2", "~", "passive"), ("3", "~", "passive")], &[("Sim.Device", "NPN"), ("Sim.Pins", "1=E 2=B 3=C"), ("Sim.Library", "models/bjt.lib"), ("Sim.Name", "2N3904")]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "npn");
    assert_eq!(pins(&m, &d), pm(&[("c", "3"), ("b", "2"), ("e", "1")]));
    assert_eq!(d.p["model"], "2N3904");
    assert_eq!(d.p["lib"], "models/bjt.lib");
}

#[test]
fn legacy_spice_fields_dc_source() {
    let mut b = B::new();
    b.sym("V2", "pspice:VSOURCE", "dc 12", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[("Spice_Primitive", "V"), ("Spice_Model", "dc 12")]);
    let (_, d) = one(&b);
    assert_eq!(d.ty, "vdc");
    assert_eq!(d.p["v"], 12.0);
}

#[test]
fn easyeda_style_u_prefix_inductor_by_value_unit() {
    let mut b = B::new();
    b.sym("U9", "FCH0650-330M", "33uH", 1, &[("1", "1", "passive"), ("2", "2", "passive")], &[]);
    let (_, d) = one(&b);
    assert_eq!(d.ty, "ind");
    assert!((d.p["l"].as_f64().unwrap() - 33e-6).abs() < 1e-12);
}

#[test]
fn test_point_and_mounting_hole_pass_through() {
    let mut b = B::new();
    b.sym("TP1", "Connector:TestPoint", "TP", 1, &[("1", "1", "passive")], &[]);
    let (_, d) = one(&b);
    assert_eq!(d.ty, "tp");
}

#[test]
fn zero_ohm_resistor_is_a_link() {
    let mut b = B::new();
    b.sym("R9", "Device:R", "0R", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[]);
    let (_, d) = one(&b);
    assert_eq!((d.ty.as_str(), d.variant.as_deref()), ("jumper", Some("link0")));
}

/// B-16: a Wurth part number in the Value field is not a capacitance.
#[test]
fn part_number_in_value_field_keeps_the_default_and_warns() {
    let mut b = B::new();
    b.sym("C1", "Device:C", "865080545012", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[]);
    let (_, d) = one(&b);
    assert_eq!(d.ty, "cap");
    assert!(d.p.get("c").is_none(), "c must stay the default, got {:?}", d.p.get("c"));
    assert_eq!(d.p["mpn"], "865080545012");
    assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
    assert!(d.warnings[0].contains("C1") && d.warnings[0].contains("865080545012"), "{}", d.warnings[0]);
    // implausible values by kind
    use bs_import::values::Kind;
    assert!(matcher::implausible_value("2", Kind::Cap, Some(2.0), false).is_some());
    assert!(matcher::implausible_value("2", Kind::Cap, Some(2.0), true).is_none(), "supercaps may exceed 1 F");
    assert!(matcher::implausible_value("10T", Kind::Res, Some(1e13), false).is_some());
    assert!(matcher::implausible_value("2k", Kind::Ind, Some(2e3), false).is_some());
    assert!(matcher::implausible_value("4k7", Kind::Res, Some(4.7e3), false).is_none());
    assert!(matcher::implausible_value("12345678", Kind::Res, Some(1.2345678e7), false).is_none(), "8 digits is still a value");
    // a real value still works
    let mut b2 = B::new();
    b2.sym("R1", "Device:R", "4k7", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[]);
    let (_, d2) = one(&b2);
    assert!(d2.warnings.is_empty());
}

/// HU1: SPICE's current source drives from n+ through itself to n-, so the current leaves n-. Ours leaves its + pin, so
/// symbol pin 1 (+, SPICE n+) lands on our - pin. Before, every imported current source ran backwards (ngspice: +1 V
/// across a 1 k load, the import: -1 V).
#[test]
fn a_current_source_leaves_its_spice_n_minus() {
    let mut b = B::new();
    b.sym("I1", "Simulation_SPICE:ISOURCE", "1m", 1, &[("1", "~", "passive"), ("2", "~", "passive")], &[("Sim.Device", "I"), ("Sim.Type", "DC"), ("Sim.Params", "dc=1m"), ("Sim.Pins", "1=+ 2=-")]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "idc");
    assert_eq!(pins(&m, &d), pm(&[("+", "2"), ("−", "1")]));
}

/// Altium's reader writes `Sim.Pins` as schematic pin = position in the netlist template. Rows of the box without a pin take no node of
/// their own, and a pin the model does not use stays open.
#[test]
fn an_altium_subcircuit_takes_the_position_of_each_pin() {
    let mut b = B::new();
    b.ir.format = "altium".into();
    b.sym("U1", "own:MYPART", "MYPART", 1, &[("1", "T1", "passive"), ("2", "T2", "passive"), ("3", "T3", "passive"), ("4", "T4", "passive")], &[("Sim.Device", "SUBCKT"), ("Sim.Name", "MYPART"), ("Sim.Pins", "2=1 4=2 1=3")]);
    let (m, d) = one(&b);
    assert_eq!(d.ty, "subckt");
    let map: Vec<usize> = d.p["pinmap"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect();
    let mut nodes = vec![String::new(); 3];
    for (k, &n) in map.iter().enumerate() {
        nodes[n] = d.map[k].first().map(|&i| m.comp.pins[i].number.clone()).unwrap_or_default();
    }
    assert_eq!(nodes, ["2", "4", "1"], "{map:?}");
}
