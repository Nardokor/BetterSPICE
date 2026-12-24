//! A user's own subcircuit of an LTspice or KiCad project, imported and run in Simulate: every pin must show the voltage of the node its
//! symbol pin is on (`bs-import/tests/subckt_files`: node k from 1 is at 10 V * k / (k + 1), a voltage no other node has).
//! Run: cargo test -p bs-cli --test import_subckt_pins
#[path = "../../bs-import/tests/subckt_files/mod.rs"]
mod subckt_files;
use std::path::Path;
use std::process::Command;
use subckt_files::*;

fn bspice(dir: &Path, args: &[&str]) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bspice"));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    let o = c.current_dir(dir).env("BSPICE_PORT", "1").env("BSPICE_PSPICE", "off").args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)
}

/// Import `file` of `dir`, run it, and compare the pins P0, P1, ... with the nodes they belong on.
fn check(dir: &Path, file: &str, order: &[usize]) -> Result<(), String> {
    let said = bspice(dir, &["import", file, "--out", "t.bsc"]);
    let out = bspice(dir, &["op", "t.bsc"]);
    let Some(v) = out.find('{').and_then(|i| serde_json::Deserializer::from_str(&out[i..]).into_iter::<serde_json::Value>().next()?.ok()) else {
        return Err(format!("no result: {said} {out}"));
    };
    let volt = |k: usize| {
        let i = v["net_names"].as_array()?.iter().position(|n| n == &format!("P{k}"))?;
        v["node_v"][i].as_f64()
    };
    let got: Vec<f64> = (0..order.len()).map(|k| volt(k).unwrap_or(f64::NAN)).collect();
    let ok = got.iter().zip(order).all(|(g, &o)| (g - volts(o)).abs() < 1e-3);
    if ok { Ok(()) } else { Err(format!("{got:.3?}, wanted {:.3?}", order.iter().map(|&o| volts(o)).collect::<Vec<_>>())) }
}

#[test]
fn every_pin_is_on_its_node_in_simulate() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs_import_pins_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut bad = vec![];
    let mut ran = 0;
    let mut go = |what: String, file: &str, text: &str, asy: Option<&str>, library: &str, order: &[usize]| {
        std::fs::write(dir.join(file), text).unwrap();
        std::fs::write(dir.join("my.lib"), library).unwrap();
        if let Some(a) = asy {
            std::fs::write(dir.join("my.asy"), a).unwrap();
        }
        ran += 1;
        if let Err(e) = check(&dir, file, order) {
            bad.push(format!("{what}: {e}"));
        }
    };
    let numbers = ["1", "2", "3", "4", "5", "6", "7", "8"];
    let mut lt: Vec<(&[Pin], Vec<usize>, Vec<usize>, usize)> = vec![];
    for o in SIX {
        lt.push((SWITCH, o.to_vec(), vec![0, 1, 2], 3));
        lt.push((SWITCH, o.to_vec(), vec![2, 0, 1], 3));
    }
    lt.push((OPAMP, vec![3, 1, 5, 2, 4], vec![4, 2, 0, 3, 1], 5));
    lt.push((OPAMP, vec![5, 1, 2, 7, 3], vec![0, 1, 2, 3, 4], 7));
    lt.push((EIGHT, vec![6, 3, 8, 1, 4, 7, 2, 5], vec![7, 1, 4, 0, 6, 2, 5, 3], 8));
    for (pins, order, listed, n) in &lt {
        let (asc, asy) = ltspice(pins, order, listed);
        go(format!("LTspice SpiceOrder {order:?} listed {listed:?}"), "t.asc", &asc, Some(&asy), &lib("MYPART", &numbers[..*n]), order);
    }
    let ki: Vec<(&[Pin], Vec<&str>, String, Vec<usize>)> = vec![
        (SWITCH, vec!["g", "s", "d"], "1=d 2=g 3=s".into(), vec![3, 1, 2]),
        (SWITCH, vec!["g", "s", "d"], "2=g 3=s 1=d".into(), vec![3, 1, 2]),
        (SWITCH, vec!["g", "s", "d"], "3=2 2=1 1=3".into(), vec![3, 1, 2]),
        (SWITCH, vec!["3", "1", "2"], "1=3 2=1 3=2".into(), vec![1, 2, 3]),
        (OPAMP, vec!["1", "2", "99", "50", "28"], "3=28 1=1 2=2 5=50 4=99".into(), vec![1, 2, 5, 3, 4]),
        (EIGHT, vec!["h", "c", "a", "f", "b", "e", "g", "d"], "1=a 2=b 3=c 4=d 5=e 6=f 7=g 8=h".into(), vec![3, 5, 2, 8, 6, 4, 7, 1]),
    ];
    for (pins, nodes, map, order) in &ki {
        go(format!("KiCad .subckt {nodes:?} Sim.Pins {map}"), "t.kicad_sch", &kicad(pins, "my.lib", map), None, &lib("MYPART", nodes), order);
    }
    for f in ["t.asc", "t.kicad_sch", "my.asy", "my.lib", "t.bsc"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let _ = std::fs::remove_dir(&dir);
    println!("{ran} projects run, {} wrong", bad.len());
    assert!(bad.is_empty(), "{bad:#?}");
}
