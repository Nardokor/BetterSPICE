//! Model files a circuit or a model text names are read from this PC or from the user's own folders only (`src/local.rs`): a name that
//! leads to another computer is not looked up at all. Looking up a computer that does not exist takes Windows more than a second, and
//! that is what is measured. The host names here are made up.

use bs_models::accurate::{missing_model_files, model_text_json, simulate_accurate};
use bs_models::parse::Library;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MODEL: &str = ".subckt MY 1 2\nR1 1 2 1k\n.ends\n";

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-named-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("sub")).unwrap();
    d
}

fn circuit(p: Value) -> String {
    let mut q = json!({"pinout": "A:l B:r", "pinmap": [0, 1], "model": "MY"});
    q.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
    json!({"bsc": 1, "name": "t", "wires": [], "labels": [], "probes": [], "parts": [
        {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": {"v": 5}},
        {"id": "G1", "type": "gnd", "pins": [[0, 4]]},
        {"id": "X1", "type": "subckt", "pins": [[0, 0], [0, 4]], "p": q},
    ]})
    .to_string()
}

#[test]
fn a_model_file_on_another_computer_is_not_looked_up() {
    bs_ngspice::require_ngspice!();
    let dir = folder("host");
    let op = |j: &str| simulate_accurate(j, "op", &json!({}), &dir);
    // the first run loads ngspice and the catalog
    op(&circuit(json!({"modelText": MODEL}))).expect("the plain model runs");
    let share = |k: usize, r: usize| format!("\\\\no-such-pc-{k}{r}-{}\\share", std::process::id());
    type Case = (&'static str, Box<dyn Fn(String) -> Value>);
    let cases: [Case; 4] = [
        ("p.lib", Box::new(|h| json!({"lib": format!("{h}\\my.lib")}))),
        ("p.lib with slashes", Box::new(|h| json!({"lib": format!("{h}\\my.lib").replace('\\', "/")}))),
        (".include", Box::new(|h| json!({"modelText": format!(".include \"{h}\\x.lib\"\n{MODEL}")}))),
        (".inc in the subcircuit", Box::new(|h| json!({"modelText": format!(".subckt MY 1 2\n.inc {h}\\x.lib\nR1 1 2 1k\n.ends\n")}))),
    ];
    let mut slow = vec![];
    for (k, (what, p)) in cases.iter().enumerate() {
        // reading the model text finds the files as a run does, one case is run as well
        let run = |name: String| {
            let j = circuit(p(name));
            let t = Instant::now();
            let _ = model_text_json(&j, "X1", &dir);
            if *what == ".include" {
                let _ = op(&j);
            }
            t.elapsed()
        };
        // the same with a folder of this PC that is not there
        let plain = run(dir.join("none").display().to_string());
        let late = |t: Duration| t > plain + Duration::from_millis(700);
        // a slow one gets a second try with a host name of its own: Windows remembers a name it could not find
        let t = Some(run(share(k, 0))).filter(|t| !late(*t)).unwrap_or_else(|| run(share(k, 1)));
        println!("{what}: {t:?}, on this PC {plain:?}");
        if late(t) {
            slow.push(format!("{what}: {t:?}, on this PC {plain:?}"));
        }
    }
    assert!(slow.is_empty(), "the name was looked up: {slow:?}");
    let e = op(&circuit(json!({"lib": r"\\no-such-pc\share\my.lib"}))).unwrap_err();
    assert_eq!(e[0].message, r"X1: model file \\no-such-pc\share\my.lib is not on this computer. It is not read.");
    // the check without a run names it too
    let c = bs_engine::parse(&circuit(json!({"lib": r"\\no-such-pc\share\my.lib"}))).unwrap();
    assert_eq!(missing_model_files(&c, &dir).iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), [e[0].message.as_str()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn model_files_on_this_pc_are_read_as_before() {
    bs_ngspice::require_ngspice!();
    let dir = folder("here");
    std::fs::write(dir.join("my.lib"), MODEL).unwrap();
    std::fs::write(dir.join("sub").join("top.lib"), ".include ..\\my.lib\n.subckt TOP 1 2\nX1 1 2 MY\n.ends\n").unwrap();
    let abs = dir.join("my.lib").display().to_string();
    for (lib, model) in [("my.lib", "MY"), ("sub/../my.lib", "MY"), (abs.as_str(), "MY"), ("sub/top.lib", "TOP")] {
        let r = simulate_accurate(&circuit(json!({"lib": lib, "model": model})), "op", &json!({"probes": ["I(V1)"]}), &dir);
        assert!(r.is_ok(), "{lib}: {:?}", r.err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_include_that_is_not_read_is_named() {
    let dir = folder("named");
    let f = dir.join("a.lib");
    std::fs::write(&f, format!(".include \\\\no-such-pc\\share\\x.lib\n.include missing.lib\n{MODEL}")).unwrap();
    let mut lib = Library::default();
    lib.load_file(&f);
    let m: Vec<&str> = lib.diags.iter().map(|d| d.message.as_str()).collect();
    assert!(m.contains(&r"Included file `\\no-such-pc\share\x.lib` is not on this computer. It is not read."), "{m:?}");
    assert!(m.iter().any(|x| x.starts_with("Included file `missing.lib` was not found next to")), "{m:?}");
    // a file of that name beside the model is taken, as for a path that is not there
    std::fs::write(dir.join("x.lib"), ".model DX D(IS=1n)\n").unwrap();
    let mut lib = Library::default();
    lib.load_file(&f);
    assert!(lib.find_model("DX", None).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
