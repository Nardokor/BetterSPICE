//! A user's own subcircuit in an LTspice or KiCad project: every node of its `.subckt` line gets the net its symbol pin is on.
//! The rules are the formats' own: LTspice's `SpiceOrder`, KiCad's `Sim.Pins` ("symbol pin=model pin", the name first, then the position,
//! as `kicad-cli sch export netlist` resolves it). The same projects run in Simulate in `bs-cli/tests/import_subckt_pins.rs`.
//! Run: cargo test -p bs-import --test subckt_pins
mod subckt_files;
use bs_import::{import, DirFiles, Files, ImportResult, MemFiles, Options};
use subckt_files::*;

/// The net on each of the `n` nodes, as Simulate reads `p.pinmap` (bs-models/src/accurate.rs): entry k is the node of pin k, a later pin
/// wins the node, `-` is an open node.
fn nets(r: &ImportResult, id: &str, n: usize) -> Vec<String> {
    let c = bs_engine::load(&r.doc.to_string()).unwrap_or_else(|d| panic!("the imported circuit does not load: {d:?}"));
    let p = c.parts.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id} is not in {}", r.doc));
    assert_eq!(p.kind, "subckt", "{id}");
    let mut out = vec!["-".to_string(); n];
    for (k, node) in p.p["pinmap"].as_array().expect("a pin map").iter().enumerate() {
        let node = node.as_u64().unwrap() as usize;
        assert!(node < n, "node {node} of {n}: {}", p.p["pinmap"]);
        out[node] = bs_engine::export::spice_net_name(&c, p.nets[k]);
    }
    out
}
fn want(order: &[usize], n: usize) -> Vec<String> {
    (1..=n).map(|node| order.iter().position(|&o| o == node).map_or("-".to_string(), |k| format!("P{k}"))).collect()
}
fn run(name: &str, text: &str, files: &[(&str, &str)]) -> ImportResult {
    let mut f = MemFiles::default();
    for (n, t) in files {
        f.insert(n, t.as_bytes().to_vec());
    }
    import(name, text.as_bytes(), &f, &Options::default()).unwrap_or_else(|d| panic!("{name}: {d:?}"))
}
fn lt(pins: &[Pin], order: &[usize], listed: &[usize], nodes: usize) -> ImportResult {
    let names: Vec<String> = (1..=nodes).map(|k| k.to_string()).collect();
    let (asc, asy) = ltspice(pins, order, listed);
    run("t.asc", &asc, &[("my.asy", &asy), ("my.lib", &lib("MYPART", &names.iter().map(|s| s.as_str()).collect::<Vec<_>>()))])
}
fn ki(pins: &[Pin], nodes: &[&str], map: &str) -> ImportResult {
    run("t.kicad_sch", &kicad(pins, "my.lib", map), &[("my.lib", &lib("MYPART", nodes))])
}
fn pin_warnings(r: &ImportResult) -> Vec<String> {
    r.diags.iter().filter(|d| d.code == "W_IMPORT_PIN" && d.message.contains("are not connected.")).map(|d| d.message.clone()).collect()
}

#[test]
fn ltspice_spice_order_decides_in_every_order() {
    let mut bad = vec![];
    for o in SIX {
        for listed in [[0, 1, 2], [2, 0, 1]] {
            let r = lt(SWITCH, &o, &listed, 3);
            let got = nets(&r, "X1", 3);
            if got != want(&o, 3) {
                bad.push(format!("SpiceOrder {o:?}, listed {listed:?}: {got:?}"));
            }
            assert!(pin_warnings(&r).is_empty(), "{:?}", r.diags);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn ltspice_bigger_parts_and_a_number_no_pin_has() {
    let op = [3, 1, 5, 2, 4];
    assert_eq!(nets(&lt(OPAMP, &op, &[4, 2, 0, 3, 1], 5), "X1", 5), want(&op, 5));
    let eight = [6, 3, 8, 1, 4, 7, 2, 5];
    assert_eq!(nets(&lt(EIGHT, &eight, &[7, 1, 4, 0, 6, 2, 5, 3], 8), "X1", 8), want(&eight, 8));
    // LTspice's own AD8205 has 1 2 3 5 6 7 8: node 4 stays open (LTspice writes MP_01 for it)
    let gap = [5, 1, 2, 7, 3];
    assert_eq!(nets(&lt(OPAMP, &gap, &[0, 1, 2, 3, 4], 7), "X1", 7), want(&gap, 7));
}

#[test]
fn kicad_names_and_positions_as_kicad_reads_them() {
    // pins D G S of the symbol on the nodes g s d: by name, in three orders of the field, one in other letter cases
    for listed in [[0, 1, 2], [1, 2, 0], [2, 1, 0]] {
        assert_eq!(nets(&ki(SWITCH, &["g", "s", "d"], &sim_pins(&["d", "g", "s"], &listed)), "U1", 3), want(&[3, 1, 2], 3), "{listed:?}");
        // no node is called 1 2 3: positions
        assert_eq!(nets(&ki(SWITCH, &["g", "s", "d"], &sim_pins(&["3", "1", "2"], &listed)), "U1", 3), want(&[3, 1, 2], 3), "{listed:?}");
        // nodes called 3 1 2: `1=3` is the node called 3, the first one
        assert_eq!(nets(&ki(SWITCH, &["3", "1", "2"], &sim_pins(&["3", "1", "2"], &listed)), "U1", 3), want(&[1, 2, 3], 3), "{listed:?}");
    }
    assert_eq!(nets(&ki(SWITCH, &["G", "s", "D"], "1=d 2=g 3=S"), "U1", 3), want(&[3, 1, 2], 3));
    // the numbers of KiCad's AD8009 demo, on an op-amp symbol with a free row
    assert_eq!(nets(&ki(OPAMP, &["1", "2", "99", "50", "28"], "3=28 1=1 2=2 5=50 4=99"), "U1", 5), want(&[1, 2, 5, 3, 4], 5));
    assert_eq!(nets(&ki(EIGHT, &["h", "c", "a", "f", "b", "e", "g", "d"], "1=a 2=b 3=c 4=d 5=e 6=f 7=g 8=h"), "U1", 8), want(&[3, 5, 2, 8, 6, 4, 7, 1], 8));
    // a symbol pin the model does not use, in the middle of a side, is open
    assert_eq!(nets(&ki(EIGHT, &["h", "c", "a", "f", "e", "g", "d"], "1=a 3=c 4=d 5=e 6=f 7=g 8=h"), "U1", 7), want(&[3, 0, 2, 7, 5, 4, 6, 1], 7));
}

/// The library was not read, and the map has only numbers: positions, and one warning that says so.
fn by_position(r: &ImportResult, order: &[usize]) {
    let w: Vec<&str> = r.diags.iter().filter(|d| d.code == "W_IMPORT_PIN").map(|d| d.message.as_str()).collect();
    assert!(w.len() == 1 && w[0].starts_with("U1: cannot read the library '") && w[0].ends_with("'. The pins of MYPART are taken by position."), "{w:?}");
    assert_eq!(nets(r, "U1", 3), want(order, 3));
}

/// A map that cannot be trusted connects nothing and warns, once.
fn refused(r: &ImportResult, why: &str) {
    let w = pin_warnings(r);
    assert!(w.len() == 1 && w[0].contains(why), "wanted '{why}': {w:?}");
    assert_eq!(nets(r, "U1", 3), ["-", "-", "-"]);
}

#[test]
fn a_map_with_a_mistake_connects_nothing_and_warns() {
    let n = ["g", "s", "d"];
    refused(&ki(SWITCH, &n, "1=zz 2=g 3=s"), "MYPART has no pin 'zz'");
    refused(&ki(SWITCH, &n, "1=9 2=g 3=s"), "MYPART has no pin '9'");
    refused(&ki(SWITCH, &n, "1=0 2=g 3=s"), "MYPART has no pin '0'");
    refused(&ki(SWITCH, &n, "1=g 2=g 3=s"), "pin 'g' of MYPART is assigned twice");
    refused(&ki(SWITCH, &n, "1=g 2=1 3=s"), "pin '1' of MYPART is assigned twice");
    refused(&ki(SWITCH, &n, "1=g 1=d 3=s"), "symbol pin '1' is assigned twice");
    refused(&ki(SWITCH, &n, "7=g 1=d 3=s"), "the symbol has no pin '7'");
    // the same pair twice is no mistake (KiCad's demos have it)
    assert_eq!(nets(&ki(SWITCH, &n, "1=d 1=d 2=g 3=s"), "U1", 3), want(&[3, 1, 2], 3));
    // LTspice: two pins with one SpiceOrder, and a number the model does not have
    for (o, why) in [([1, 1, 2], "pin '1' of MYPART is assigned twice"), ([1, 2, 7], "MYPART has no pin '7'")] {
        let r = lt(SWITCH, &o, &[0, 1, 2], 3);
        assert!(pin_warnings(&r).iter().any(|w| w.contains(why)), "{o:?}: {:?}", r.diags);
        assert_eq!(nets(&r, "X1", 3), ["-", "-", "-"]);
    }
}

#[test]
fn a_library_that_cannot_be_read_warns() {
    let good = lib("MYPART", &["1", "2", "3"]);
    // the web app: the schematic alone. Numbers are positions, a name is not known
    by_position(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=1 2=2 3=3"), &[]), &[1, 2, 3]);
    by_position(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "3=2 1=3 2=1"), &[]), &[3, 1, 2]);
    refused(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=d 2=g 3=s"), &[]), "cannot read the library 'my.lib'");
    refused(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=1 2=2 3=s"), &[]), "cannot read the library 'my.lib'");
    refused(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=1 2=2 3=2"), &[]), "pin '2' of MYPART is assigned twice");
    // KiCad's own library, the usual case: the very map 1.2.0 stored
    let r = run("t.kicad_sch", &kicad(SWITCH, "${KICAD9_SYMBOL_DIR}/Simulation_SPICE.sp", "1=1 2=2 3=3"), &[]);
    by_position(&r, &[1, 2, 3]);
    let u1 = r.doc["parts"].as_array().unwrap().iter().find(|p| p["id"] == "U1").unwrap();
    assert_eq!(u1["p"]["pinmap"], serde_json::json!([1, 0, 2]));
    refused(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=1 2=2 3=3"), &[("my.lib", &lib("OTHER", &["1", "2", "3"]))]), "the library 'my.lib' has no .subckt MYPART");
    refused(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=1 2=2 3=3"), &[("my.lib", "\u{0}\u{1}.subckt\n.subckt\n+\n\u{fffd}")]), "has no .subckt MYPART");
    // an include is not followed
    refused(&run("t.kicad_sch", &kicad(SWITCH, "my.lib", "1=1 2=2 3=3"), &[("my.lib", ".include real.lib\n"), ("real.lib", &good)]), "has no .subckt MYPART");
    // KiCad's own libraries and other places are not opened, also when a file of that name is at hand
    for l in ["${KICAD10_SYMBOL_DIR}/my.lib", "../my.lib", "sub/../../my.lib", "/my.lib", "C:/my.lib", "//server/share/my.lib", "~/my.lib"] {
        let files = [("other/my.lib", good.as_str())];
        refused(&run("t.kicad_sch", &kicad(SWITCH, l, "1=a 2=2 3=3"), &files), "cannot read the library");
        by_position(&run("t.kicad_sch", &kicad(SWITCH, l, "1=1 2=2 3=3"), &files), &[1, 2, 3]);
    }
    // ${KIPRJMOD} is the project folder
    for l in ["${KIPRJMOD}/my.lib", "sub/../my.lib", "./my.lib"] {
        assert_eq!(nets(&run("t.kicad_sch", &kicad(SWITCH, l, "1=1 2=2 3=3"), &[("my.lib", &good)]), "U1", 3), want(&[1, 2, 3], 3), "{l}");
    }
    // two files of the same name: neither is taken by a guess
    refused(&run("t.kicad_sch", &kicad(SWITCH, "x/my.lib", "1=a 2=2 3=3"), &[("a/my.lib", &good), ("b/my.lib", &good)]), "cannot read the library");
}

#[test]
fn a_folder_is_not_left_by_dots_links_or_absolute_paths() {
    let dir = std::env::temp_dir().join(format!("bs_import_inside_{}", std::process::id()));
    let (proj, out) = (dir.join("proj"), dir.join("out"));
    std::fs::create_dir_all(proj.join("sub")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(proj.join("in.lib"), "in").unwrap();
    std::fs::write(out.join("out.lib"), "out").unwrap();
    let f = DirFiles { root: proj.clone() };
    for n in ["in.lib", "./in.lib", "sub/../in.lib", "sub\\..\\in.lib"] {
        assert_eq!(f.read_inside(n).as_deref(), Some(&b"in"[..]), "{n}");
    }
    let abs = out.join("out.lib").to_string_lossy().to_string();
    for n in ["../out/out.lib", "sub/../../out/out.lib", abs.as_str(), "sub", "missing.lib", ""] {
        assert!(f.read_inside(n).is_none(), "{n}");
    }
    // a link in the project that points out of it (Windows may not let this user make one)
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&out, proj.join("link"));
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(&out, proj.join("link"));
    match made {
        Ok(()) => {
            assert!(f.read_inside("link/out.lib").is_none(), "through a link");
            #[cfg(unix)]
            let _ = std::fs::remove_file(proj.join("link"));
            #[cfg(windows)]
            let _ = std::fs::remove_dir(proj.join("link"));
        }
        Err(e) => eprintln!("no link made ({e}), that case did not run"),
    }
    for p in [proj.join("in.lib"), out.join("out.lib")] {
        let _ = std::fs::remove_file(p);
    }
    for d in [proj.join("sub"), proj, out, dir] {
        let _ = std::fs::remove_dir(d);
    }
}
