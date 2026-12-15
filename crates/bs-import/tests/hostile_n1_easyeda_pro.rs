//! Hostile EasyEDA Pro files (BRIEF-1215 N1, follow-up to the easyeda_pro fuzz target): a shown net name shaped like a
//! bus range with 64-bit extreme bounds (`D[-9223372036854775808..9223372036854775807]`) must be read as a plain
//! label. The bus-range guard in `netlist::expand_bus_with` computed `(x - y).abs() > 4096`, which overflows at the
//! i64 ends: the release `easyeda_pro` fuzz binary panics at `netlist.rs:164` ("attempt to subtract with overflow",
//! libFuzzer deadly signal on a 1,831 byte `.epro`), and with overflow checks off the subtraction wraps to 1, the
//! guard passes and the loop starts building `i64::MIN..=i64::MAX` members. The name comes straight from the file: a
//! wire's shown `NET` attribute (the visibility flag is 1) or a net port's name.
//! Run: cargo test -p bs-import --test hostile_n1_easyeda_pro
use std::collections::BTreeMap;

const MIN: i64 = i64::MIN;
const MAX: i64 = i64::MAX;

fn opts() -> bs_import::Options {
    bs_import::Options { add_supplies: true, flat: false, schematic: None }
}

/// Minimal stored (no compression) zip writer for tests. The importer's reader takes the central directory and does
/// not check CRCs.
fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (name, data) in entries {
        let off = out.len() as u32;
        out.extend([0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(*data);
        cd.extend([0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        cd.extend((data.len() as u32).to_le_bytes());
        cd.extend((data.len() as u32).to_le_bytes());
        cd.extend((name.len() as u16).to_le_bytes());
        cd.extend([0u8; 12]);
        cd.extend(off.to_le_bytes());
        cd.extend(name.as_bytes());
    }
    let cd_off = out.len() as u32;
    let n = entries.len() as u16;
    out.extend(&cd);
    out.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((cd.len() as u32).to_le_bytes());
    out.extend(cd_off.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

const PROJECT: &str = r#"{"schematics": {"s1": {"name": "Divider 10 V 10k 10k", "sheets": [{"name": "P1", "id": 1, "uuid": "u1"}]}}, "symbols": {"symR": {"title": "RES", "type": 2}, "symG": {"title": "GND", "type": 18}, "symV": {"title": "+10V", "type": 18}}, "devices": {"devR": {"title": "0603WAF", "attributes": {"Symbol": "symR", "Value": "", "Designator": "R?"}}, "devG": {"title": "GND", "attributes": {"Symbol": "symG", "Global Net Name": "GND"}}, "devV": {"title": "+10V", "attributes": {"Symbol": "symV", "Global Net Name": "+10V"}}}, "footprints": {}}"#;

const RES_SYM: &str = r#"["DOCTYPE","SYMBOL","1.1"]
["HEAD",{"symbolType":2,"originX":0,"originY":0,"version":"0.13.0"}]
["PART","RES.1",{"BBOX":[-10,-5,10,5]}]
["PIN","e4",1,1,-20,0,10,0,null,0,0,1]
["ATTR","e5","e4","NAME","1",false,false,-6,-1.9,0,"st4",0]
["ATTR","e6","e4","NUMBER","1",false,false,-14,2.1,0,"st5",0]
["PIN","e10",1,1,20,0,10,180,null,0,0,1]
["ATTR","e11","e10","NAME","2",false,false,6,-1.9,0,"st5",0]
["ATTR","e12","e10","NUMBER","2",false,false,14,2.1,0,"st4",0]
"#;

const GND_SYM: &str = r#"["DOCTYPE","SYMBOL","1.0"]
["HEAD",{"originX":0,"originY":0,"version":"1.5.21","symbolType":18}]
["PART","",{"BBOX":[-10,-10,10,-19]}]
["ATTR","e46","","Global Net Name","GND",0,1,0,-25,0,"st2",0]
["PIN","e15",1,1,0,0,10,270,null,0,0]
["ATTR","e16","e15","NAME","Pin1",0,0,0,-10,90,"st3",0]
["ATTR","e17","e15","NUMBER","1",0,0,-1,-10,90,"st4",0]
"#;

const VCC_SYM: &str = r#"["DOCTYPE","SYMBOL","1.0"]
["HEAD",{"originX":0,"originY":0,"version":"1.5.21","symbolType":18}]
["PART","",{"BBOX":[-10,10,10,19]}]
["ATTR","e46","","Global Net Name","+10V",0,1,0,25,0,"st2",0]
["PIN","e15",1,1,0,0,10,90,null,0,0]
["ATTR","e16","e15","NAME","Pin1",0,0,0,10,90,"st3",0]
["ATTR","e17","e15","NUMBER","1",0,0,-1,10,90,"st4",0]
"#;

/// The divider page of the fuzz seed: wire w5's `NET` attribute (`__LABEL__`) is shown (the flag was 0 in the seed),
/// so the reader keeps the net name as a label.
const SCH: &str = r#"["DOCTYPE","SCH","1.1"]
["HEAD",{"originX":0,"originY":0,"version":"2.1"}]
["COMPONENT","c1","RES.1",100,80,90,0,{},0]
["ATTR","a2","c1","Device","devR",0,0,null,null,0,"st1",0]
["ATTR","a3","c1","Designator","R1",0,1,100,80,0,"st1",0]
["ATTR","a4","c1","Value","10k",0,0,null,null,0,"st1",0]
["WIRE","w5",[[100,60,100,50]],"st9",0]
["ATTR","n6","w5","NET","__LABEL__",0,1,100,55,0,"st2",0]
["COMPONENT","c7","",100,50,0,0,{},0]
["ATTR","a8","c7","Device","devV",0,0,null,null,0,"st1",0]
["WIRE","w9",[[100,100,100,110]],"st9",0]
["ATTR","n10","w9","NET","MID",0,0,100,105,0,"st2",0]
["COMPONENT","c11","RES.1",160,80,90,0,{},0]
["ATTR","a12","c11","Device","devR",0,0,null,null,0,"st1",0]
["ATTR","a13","c11","Designator","R2",0,1,160,80,0,"st1",0]
["ATTR","a14","c11","Value","10k",0,0,null,null,0,"st1",0]
["WIRE","w15",[[160,60,160,50]],"st9",0]
["ATTR","n16","w15","NET","MID",0,0,160,55,0,"st2",0]
["WIRE","w17",[[160,100,160,110]],"st9",0]
["ATTR","n18","w17","NET","GND",0,0,160,105,0,"st2",0]
["COMPONENT","c19","",160,110,0,0,{},0]
["ATTR","a20","c19","Device","devG",0,0,null,null,0,"st1",0]
"#;

/// The EasyEDA Pro divider (same project as the fuzz seed `easyeda_divider.epro`) with the shown net name `label`.
fn epro_with_shown_net_label(label: &str) -> Vec<u8> {
    let sch = SCH.replace("__LABEL__", label);
    stored_zip(&[
        ("project.json", PROJECT.as_bytes()),
        ("SHEET/s1/1.esch", sch.as_bytes()),
        ("SYMBOL/symR.esym", RES_SYM.as_bytes()),
        ("SYMBOL/symG.esym", GND_SYM.as_bytes()),
        ("SYMBOL/symV.esym", VCC_SYM.as_bytes()),
    ])
}

#[test]
fn extreme_bus_range_bounds_are_a_plain_name_not_2_pow_64_members() {
    let none = BTreeMap::new();
    // before the fix `(x - y)` overflows for the first two (panic in a build with overflow checks, a wrap that passes
    // the size guard without them); the reversed range overflows too; the last one is refused by the size guard
    for name in [
        format!("D[{MIN}..{MAX}]"),
        format!("D[{MIN}..0]"),
        format!("D[0..{MIN}]"),
        format!("D[{MAX}..{MIN}]"),
        format!("D[{MAX}..0]"),
    ] {
        assert_eq!(bs_import::netlist::expand_bus_with(&name, &none), None, "{name}");
    }
    // real ranges still expand, at the limit too; one member past the limit is refused
    assert_eq!(bs_import::netlist::expand_bus_with("D[0..7]", &none), Some((0..=7).map(|k| format!("D{k}")).collect()));
    assert_eq!(bs_import::netlist::expand_bus_with("D[-2..2]", &none).map(|v| v.len()), Some(5));
    assert_eq!(bs_import::netlist::expand_bus_with("D[0..4096]", &none).map(|v| v.len()), Some(4097));
    assert_eq!(bs_import::netlist::expand_bus_with("D[4096..0]", &none).map(|v| v.len()), Some(4097));
    assert_eq!(bs_import::netlist::expand_bus_with("D[0..4097]", &none), None);
}

#[test]
fn epro_with_an_extreme_bus_range_net_label_imports() {
    for label in [format!("D[{MIN}..{MAX}]"), format!("D[{MIN}..0]")] {
        let data = epro_with_shown_net_label(&label);
        let r = bs_import::import("hostile_bus_range.epro", &data, &bs_import::MemFiles::default(), &opts())
            .unwrap_or_else(|d| panic!("{label}: import refused: {:?}", d.iter().map(|x| x.message.clone()).collect::<Vec<_>>()));
        assert!(r.diags.iter().all(|d| !d.is_error()), "{label}: {:?}", r.diags);
        assert_eq!(r.report["matchedCount"], 2, "{label}: {}", r.report["summary"]);
        // the shown net name is kept as the label text, not dropped or spliced into a bus
        assert!(r.doc.to_string().contains(label.as_str()), "{label}: the label name is missing from the document");
    }
}
