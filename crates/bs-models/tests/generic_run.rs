//! Proof of the automatic live-view run (`bspice models generic`):
//!
//! 1. a planted catalog of 50 mixed models (36 discrete `.model` cards, 4 logic gates, 1 wide gate, 4 two-terminal
//!    passives, 2 networks, and three planted faults: a counter model whose 0.1 ps clock edges over 22 us keep
//!    ngspice in tiny steps until its bench timeout (deterministic under load), a model whose parallel voltage
//!    sources never converge, and a model whose raw text stops ngspice fatally and comes up on the converted text)
//!    runs unattended to the end; every model has a class and an error or a reason; the hang and the crash are
//!    retried and end in a live class, the non-converging model ends with its reason;
//! 2. killing the driver half way and resuming gives the same records;
//! 3. a job no worker takes is retried, left as `no_verdict` and run again by `--resume`;
//! 4. the memory gate starts no job under its floor.
//!
//! The driver runs in this process; its workers are this test binary started with a hidden test entry
//! (`generic_worker_entry`) as `bspice models generic-worker`. The kill test starts the same binary with
//! `generic_driver_entry` as the driver and kills that process.

use bs_models::generic::{self, GenericJob, GenericOut, GenericWorker, RunCfg};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
#[ignore = "worker process of the generic run test"]
fn generic_worker_entry() {
    std::process::exit(bs_models::generic::worker_main());
}

#[test]
#[ignore = "driver process of the kill-and-resume test"]
fn generic_driver_entry() {
    let cat = std::env::var("GENERIC_TEST_CATALOG").expect("GENERIC_TEST_CATALOG");
    let out = std::env::var("GENERIC_TEST_OUT").expect("GENERIC_TEST_OUT");
    let jobs: usize = std::env::var("GENERIC_TEST_JOBS").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
    let timeout: u64 = std::env::var("GENERIC_TEST_TIMEOUT").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
    let exe = std::env::current_exe().unwrap();
    let args = vec!["--ignored".to_string(), "--exact".to_string(), "generic_worker_entry".to_string(), "--nocapture".to_string()];
    let mut cfg = RunCfg { catalog: cat.into(), out: out.into(), jobs, all: true, timeout, job_timeout: 20, min_free_ram: 0, worker: Some((exe, args)), ..Default::default() };
    std::process::exit(generic::run(&mut cfg, false));
}

/// A worker that dies on the first job it ever takes (the marker file `GENERIC_TEST_CRASH_ONCE` is not there yet) and
/// works after that: a crash that has nothing to do with the model.
#[test]
#[ignore = "worker process of the crash-and-retry test"]
fn generic_crash_once_worker_entry() {
    let marker = PathBuf::from(std::env::var("GENERIC_TEST_CRASH_ONCE").expect("GENERIC_TEST_CRASH_ONCE"));
    if !marker.exists() {
        let mut job = String::new();
        std::io::stdin().read_line(&mut job).unwrap();
        std::fs::write(&marker, job).unwrap();
        println!("\n@@>");
        std::process::exit(3);
    }
    std::process::exit(bs_models::generic::worker_main());
}

fn worker_command() -> (PathBuf, Vec<String>) {
    (std::env::current_exe().unwrap(), vec!["--ignored".into(), "--exact".into(), "generic_worker_entry".into(), "--nocapture".into()])
}

fn cfg_for(catalog: &Path, out: &Path, jobs: usize, timeout: u64) -> RunCfg {
    RunCfg {
        catalog: catalog.to_path_buf(),
        out: out.to_path_buf(),
        jobs,
        all: true,
        resume: false,
        timeout,
        job_timeout: 20,
        min_free_ram: 0,
        worker: Some(worker_command()),
        ..Default::default()
    }
}

/// A fresh temp folder for one test: tests run in parallel in one process, so the name carries a sequence number as
/// well as the pid and the clock (two tests starting in the same clock tick must not share a folder; a `Planted`
/// dropped by one test removes its own folder only).
fn fresh_dir(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("bs-generic-{tag}-{}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_records(out: &Path) -> BTreeMap<String, GenericOut> {
    let t = std::fs::read_to_string(out.join("records.json")).expect("records.json");
    let v: Value = serde_json::from_str(&t).unwrap();
    let mut m = BTreeMap::new();
    for (id, r) in v["records"].as_object().expect("records") {
        m.insert(id.clone(), serde_json::from_value::<GenericOut>(r.clone()).unwrap());
    }
    m
}

/// The record without its wall-clock and processor time, for comparing two runs.
fn semantic(o: &GenericOut) -> Value {
    let mut v = serde_json::to_value(o).unwrap();
    if let Some(m) = v.as_object_mut() {
        m.remove("ms");
        m.remove("cpu_s");
    }
    v
}

fn lines(path: &Path) -> usize {
    std::fs::read_to_string(path).map(|t| t.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0)
}

// ------------------------------------------------------------------------------------ the planted catalog

struct Planted {
    dir: PathBuf,
    catalog: PathBuf,
}

impl Drop for Planted {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// One model definition: its kind, name, catalog type, pins, and the lines it occupies in its file.
struct Def {
    kind: String,
    mpn: String,
    ty: String,
    pins: Vec<String>,
    file: String,
    line: usize,
}

fn write_planted(dir: &Path) -> Vec<Def> {
    let models = dir.join("models");
    std::fs::create_dir_all(&models).unwrap();
    let mut defs: Vec<Def> = vec![];

    // 36 discrete `.model` cards: 11 diodes, 5 zeners, 4 Schottky, 5 NPN, 4 PNP, 3 NMOS, 2 PMOS, 2 JFET.
    // The per-model parameters vary so that every card is a different fit.
    let mut discrete = String::from("* planted discrete device cards\n");
    for k in 0..11 {
        discrete.push_str(&format!(".MODEL D{:02} D(IS={:.2}e-9 N={:.2} RS={:.1} BV=100 IBV=5u)\n", k + 1, 1.0 + k as f64 * 0.3, 1.6 + 0.05 * k as f64, 0.3 + 0.1 * k as f64));
    }
    for k in 0..5 {
        discrete.push_str(&format!(".MODEL Z{:02} D(IS=1e-12 N=1.5 RS={:.1} BV={:.1} IBV=20m)\n", k + 1, 2.0 + k as f64, 5.1 + k as f64 * 1.5));
    }
    for k in 0..4 {
        discrete.push_str(&format!(".MODEL S{:02} D(IS={:.2}e-8 N=1.05 RS={:.2} BV=30 IBV=1m)\n", k + 1, 1.0 + k as f64 * 0.5, 0.02 + 0.01 * k as f64));
    }
    for k in 0..5 {
        discrete.push_str(&format!(".MODEL Q{:02} NPN(IS=1e-14 BF={} VAF=100 IKF=0.3 ISE=1e-13 NE=1.5 RB=10 RC=1 RE=0.5 CJE=2p CJC=1p TF=0.3n)\n", k + 1, 120 + k * 40));
    }
    for k in 0..4 {
        discrete.push_str(&format!(".MODEL Q{:02} PNP(IS=1e-14 BF={} VAF=80 RB=20 RC=2 RE=1 CJE=3p CJC=2p TF=0.5n)\n", k + 11, 100 + k * 30));
    }
    for k in 0..3 {
        discrete.push_str(&format!(".MODEL M{:02} NMOS(LEVEL=1 VTO={:.1} KP={:.1}m LAMBDA=0.01 RD=0.1 RS=0.05)\n", k + 1, 2.0 + k as f64 * 0.5, 15.0 + k as f64 * 10.0));
    }
    for k in 0..2 {
        discrete.push_str(&format!(".MODEL M{:02} PMOS(LEVEL=1 VTO={:.1} KP={:.1}m LAMBDA=0.02 RD=0.1 RS=0.05)\n", k + 11, -2.0 - k as f64 * 0.5, 8.0 + k as f64 * 4.0));
    }
    for k in 0..2 {
        discrete.push_str(&format!(".MODEL J{:02} NJF(VTO={:.1} BETA={:.2}m LAMBDA=0.01)\n", k + 1, -2.0 - k as f64, 0.8 + k as f64 * 0.4));
    }
    std::fs::write(models.join("discrete.lib"), &discrete).unwrap();
    // the kind from the card's model type and name: D diode, Z zener, S Schottky, Q NPN/PNP, M NMOS/PMOS, J JFET
    for (line_no, l) in discrete.lines().enumerate() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix(".MODEL ").or_else(|| t.strip_prefix(".model ")) {
            let name = rest.split_whitespace().next().unwrap().to_string();
            let mtype = rest.split_whitespace().nth(1).unwrap_or("").split('(').next().unwrap_or("").to_ascii_uppercase();
            let kind = match name.chars().next().unwrap() {
                'D' => "diode",
                'Z' => "zener",
                'S' => "schottky",
                'Q' if name.starts_with("Q0") => "npn",
                'Q' => "pnp",
                'M' if mtype == "PMOS" => "pmos",
                'M' => "nmos",
                'J' => "jfet",
                _ => "other",
            };
            defs.push(Def { kind: kind.to_string(), mpn: name, ty: format!("model:{mtype}"), pins: vec![], file: "discrete.lib".into(), line: line_no + 1 });
        }
    }

    // 5 logic gates (4 two-input functions and one 4-input AND) and the counter model that hangs its bench.
    let logic = "* planted logic models\n\
.SUBCKT SN74HC00 Y A B VCC GND\n\
BY Y GND V = {V(VCC,GND)} * ((V(A,GND) > V(VCC,GND)/2 && V(B,GND) > V(VCC,GND)/2) ? 0 : 1)\n\
.ENDS\n\
.SUBCKT SN74HC08 Y A B VCC GND\n\
BY Y GND V = {V(VCC,GND)} * ((V(A,GND) > V(VCC,GND)/2 && V(B,GND) > V(VCC,GND)/2) ? 1 : 0)\n\
.ENDS\n\
.SUBCKT SN74HC32 Y A B VCC GND\n\
BY Y GND V = {V(VCC,GND)} * ((V(A,GND) > V(VCC,GND)/2 || V(B,GND) > V(VCC,GND)/2) ? 1 : 0)\n\
.ENDS\n\
.SUBCKT SN74HC86 Y A B VCC GND\n\
BY Y GND V = {((V(A,GND) > V(VCC,GND)/2) != (V(B,GND) > V(VCC,GND)/2)) ? V(VCC,GND) : 0}\n\
.ENDS\n\
.SUBCKT AND4X IN1 IN2 IN3 IN4 OUT\n\
BO OUT 0 V = ((V(IN1) > 2.5) && (V(IN2) > 2.5) && (V(IN3) > 2.5) && (V(IN4) > 2.5)) ? 5 : 0\n\
.ENDS\n\
.SUBCKT HANGX CLK QA QB QC QD\n\
R1 x 0 1k\n\
V1 x 0 PULSE(0 5 0 0.1p 0.1p 0.05n 0.1n)\n\
.ENDS\n";
    std::fs::write(models.join("logic.lib"), logic).unwrap();
    let mut line_no = 1usize;
    for l in logic.lines() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix(".SUBCKT ").or_else(|| t.strip_prefix(".subckt ")) {
            let name = rest.split_whitespace().next().unwrap().to_string();
            let pins: Vec<String> = rest.split_whitespace().skip(1).map(|s| s.to_string()).collect();
            defs.push(Def { kind: "logic".into(), mpn: name, ty: "subckt".into(), pins, file: "logic.lib".into(), line: line_no });
        }
        line_no += 1;
    }

    // 4 two-terminal passives: two capacitors with ESR (series RC), one resistor, one inductor.
    let passives = "* planted two-terminal passives\n\
.SUBCKT CAPX1 A B\n\
C1 A n1 100n\n\
R1 n1 B 30m\n\
.ENDS\n\
.SUBCKT CAPX2 A B\n\
C1 A n1 10n\n\
R1 n1 B 0.5\n\
.ENDS\n\
.SUBCKT RESX1 A B\n\
R1 A B 220\n\
.ENDS\n\
.SUBCKT INDX1 A B\n\
L1 A B 10u\n\
R1 A B 0.2\n\
.ENDS\n";
    std::fs::write(models.join("passives.lib"), passives).unwrap();
    let mut line_no = 1usize;
    for l in passives.lines() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix(".SUBCKT ") {
            let name = rest.split_whitespace().next().unwrap().to_string();
            let pins: Vec<String> = rest.split_whitespace().skip(1).map(|s| s.to_string()).collect();
            defs.push(Def { kind: "other".into(), mpn: name, ty: "subckt".into(), pins, file: "passives.lib".into(), line: line_no });
        }
        line_no += 1;
    }

    // 2 networks of engine primitives: a dual diode (common cathode) and a series diode pair (the network family is
    // opened to other kinds over time; today it needs a diode in the model).
    let networks = "* planted networks of primitives\n\
.SUBCKT DUALX A1 A2 K\n\
D1 A1 K DA\n\
D2 A2 K DB\n\
.MODEL DA D(IS=1e-12 N=1.8 RS=0.2)\n\
.MODEL DB D(IS=1e-12 N=1.8 RS=0.2)\n\
.ENDS\n\
.SUBCKT PAIRX A B C\n\
D1 A B DA\n\
D2 B C DB\n\
.MODEL DA D(IS=1e-12 N=1.8 RS=0.2)\n\
.MODEL DB D(IS=1e-12 N=1.8 RS=0.2)\n\
.ENDS\n";
    std::fs::write(models.join("networks.lib"), networks).unwrap();
    let mut line_no = 1usize;
    for l in networks.lines() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix(".SUBCKT ") {
            let name = rest.split_whitespace().next().unwrap().to_string();
            let pins: Vec<String> = rest.split_whitespace().skip(1).map(|s| s.to_string()).collect();
            defs.push(Def { kind: "other".into(), mpn: name, ty: "subckt".into(), pins, file: "networks.lib".into(), line: line_no });
        }
        line_no += 1;
    }

    // 2 planted faults: parallel voltage sources never converge; the raw text with `{pi*1000}` stops ngspice
    // fatally and comes up on the converted text (which replaces `pi` by its value) as a resistor-diode network.
    let specials = "* planted bad models\n\
.SUBCKT NCONV A B C\n\
V1 A C 5\n\
V2 A C 0\n\
.ENDS\n\
.SUBCKT CRASHX A B C\n\
R1 A C {pi*1000}\n\
D1 A C DX\n\
.MODEL DX D(IS=1e-12 N=1.8 RS=0.2)\n\
.ENDS\n";
    std::fs::write(models.join("specials.lib"), specials).unwrap();
    let mut line_no = 1usize;
    for l in specials.lines() {
        let t = l.trim_start();
        if let Some(rest) = t.strip_prefix(".SUBCKT ") {
            let name = rest.split_whitespace().next().unwrap().to_string();
            let pins: Vec<String> = rest.split_whitespace().skip(1).map(|s| s.to_string()).collect();
            defs.push(Def { kind: "other".into(), mpn: name, ty: "subckt".into(), pins, file: "specials.lib".into(), line: line_no });
        }
        line_no += 1;
    }

    // the catalog: one shard per kind, absolute source root into the planted models folder
    let src_root = models.to_string_lossy().replace('\\', "/");
    let mut by_kind: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (i, d) in defs.iter().enumerate() {
        let id = format!("planted-{i:03}");
        by_kind.entry(d.kind.as_str()).or_default().push(json!({
            "id": id,
            "mpn": d.mpn.clone(),
            "kind": d.kind.clone(),
            "manufacturer": Value::Null,
            "dialect": "spice",
            "encrypted": false,
            "pins": d.pins.clone(),
            "file": d.file.clone(),
            "line": d.line,
            "description": "",
            "source": "planted",
            "type": d.ty.clone(),
        }));
    }
    let cat = dir.join("catalog");
    std::fs::create_dir_all(&cat).unwrap();
    let mut files = serde_json::Map::new();
    for (kind, entries) in &by_kind {
        let name = format!("models-{kind}.json");
        std::fs::write(cat.join(&name), serde_json::to_string(entries).unwrap()).unwrap();
        files.insert(kind.to_string(), json!([name]));
    }
    let categories = json!({ "sources": { "planted": { "root": src_root } }, "files": files });
    std::fs::write(cat.join("categories.json"), serde_json::to_string(&categories).unwrap()).unwrap();
    defs
}

fn planted() -> Planted {
    let dir = fresh_dir("planted");
    let defs = write_planted(&dir);
    assert_eq!(defs.len(), 50, "the planted catalog has 50 models");
    let catalog = dir.join("catalog");
    Planted { dir, catalog }
}

// ------------------------------------------------------------------------------------ the tests

#[test]
fn planted_catalog_of_fifty_runs_unattended_and_resumes() {
    bs_ngspice::require_ngspice!();
    let p = planted();
    let out_full = p.dir.join("out-full");
    let mut cfg = cfg_for(&p.catalog, &out_full, 2, 2);
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0, "the run finished");
    let full = read_records(&out_full);
    assert_eq!(full.len(), 50, "every model has a record: {}", full.len());
    let jsonl = lines(&out_full.join("records.jsonl"));
    assert_eq!(jsonl, 50, "one streamed record per model in records.jsonl: {jsonl}");

    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    for (id, o) in &full {
        assert!(!o.class.is_empty(), "{id} has no class");
        assert!(
            matches!(o.class.as_str(), "exact" | "approx" | "equivalent" | "functional" | "placeholder" | "none" | "encrypted" | "accurate-only" | "non-part"),
            "{id}: class {}",
            o.class
        );
        assert!(!o.attempts.is_empty(), "{id} has no attempt");
        assert!(!o.no_verdict, "{id} has no verdict");
        // an error against a limit, or a reason
        let has_error = o.err.is_some() && (o.limit.is_some() || o.over_limit || o.class == "functional" || o.class == "equivalent");
        let has_reason = !o.reason.is_empty();
        assert!(has_error || has_reason, "{id} ({}): neither an error nor a reason: err {:?} limit {:?} reason {:?}", o.class, o.err, o.limit, o.reason);
        assert!(!o.hash.is_empty(), "{id} has no content hash");
        *classes.entry(o.class.clone()).or_default() += 1;
    }
    let count = |c: &str| *classes.get(c).unwrap_or(&0);
    // the logic gates: a truth-table block (`functional`, family gate / logic) or, when the vendor network
    // template translates the B-source model first, the vendor's own network (`equivalent`, family network)
    let gate_mpns = ["SN74HC00", "SN74HC08", "SN74HC32", "SN74HC86", "AND4X"];
    for mpn in gate_mpns {
        let g = full.values().find(|o| o.mpn == mpn).unwrap_or_else(|| panic!("{mpn} missing"));
        assert!(matches!(g.class.as_str(), "functional" | "equivalent"), "{mpn} is live as a truth-table block or the vendor's own network: {} {} ({})", g.class, g.family, g.reason);
        assert!(matches!(g.family.as_str(), "gate" | "logic" | "network"), "{mpn}: family {}", g.family);
        assert!(g.equiv.is_some() && g.err.is_some() && !g.no_verdict, "{mpn}: a live record with an error");
    }
    assert!(count("equivalent") >= 6, "the passives, the networks and the recovered crash model are equivalents: {classes:?}");
    assert!(count("functional") + count("equivalent") >= 11, "the logic models, passives, networks and the recovered crash model are live: {classes:?}");
    assert!(count("exact") + count("approx") >= 25, "the discrete cards are params fits: {classes:?}");
    assert!(count("placeholder") >= 1, "the hanging model falls back to the N-port: {classes:?}");
    assert!(count("none") >= 1, "the non-converging model has no live record: {classes:?}");

    // the three planted faults
    let hang = full.values().find(|o| o.mpn == "HANGX").expect("HANGX");
    assert_eq!(hang.class, "placeholder", "the hanging model ends on the N-port: {:?} {:?}", hang.class, hang.reason);
    assert_eq!(hang.retries, 6, "the hang was retried as it was, on the converted text, as the network alone, twice on the gentle benches, then as the N-port: attempts {:?}", hang.attempts.iter().map(|a| (&a.stage, &a.why)).collect::<Vec<_>>());
    assert!(hang.attempts.len() >= 3, "every try is recorded (one note per try at least): {:?}", hang.attempts.iter().map(|a| a.why.clone()).collect::<Vec<_>>());
    assert!(
        hang.attempts.iter().any(|a| a.why.contains("did not finish") || a.why.contains("timeout") || a.why.contains("hang")),
        "the attempts name the hang: {:?}",
        hang.attempts.iter().map(|a| a.why.clone()).collect::<Vec<_>>()
    );
    assert!(!hang.reason.is_empty(), "the N-port placeholder says why it is one");

    let crash = full.values().find(|o| o.mpn == "CRASHX").expect("CRASHX");
    assert_eq!(crash.retries, 1, "the model whose raw text kills ngspice is retried once on the converted text");
    assert_eq!(crash.class, "equivalent", "the converted text runs as the vendor's resistor-diode network: {:?} / {}", crash.class, crash.reason);
    assert_eq!(crash.family, "network", "CRASHX is a translated network: {}", crash.family);
    assert!(
        crash.attempts.iter().any(|a| a.stage == "family" && (a.why.contains("(Ltpsa)") || a.why.contains("Undefined parameter [pi]") || a.why.contains("insertnumber"))),
        "the first attempt ran the raw text and it stopped ngspice: {:?}",
        crash.attempts.iter().map(|a| (&a.stage, &a.why)).collect::<Vec<_>>()
    );
    assert!(
        crash.attempts.iter().any(|a| a.family == "network" && !a.over_limit),
        "the converted text was measured and fitted as the network on the retry: {:?}",
        crash.attempts.iter().map(|a| &a.family).collect::<Vec<_>>()
    );

    let nconv = full.values().find(|o| o.mpn == "NCONV").expect("NCONV");
    assert_eq!(nconv.class, "none", "the non-converging model has no live record: {:?}", nconv.class);
    assert_eq!(nconv.retries, 0, "a model that does not converge is a verdict, not a crash: it is not retried");
    let low = nconv.reason.to_ascii_lowercase();
    assert!(low.contains("converge") || low.contains("singular") || low.contains("failed"), "the reason names the failure: {}", nconv.reason);

    let stats: Value = serde_json::from_str(&std::fs::read_to_string(out_full.join("_stats.json")).unwrap()).unwrap();
    assert_eq!(stats["count"], 50);
    assert_eq!(stats["over_limit"], 0, "no planted model is over its limit: {}", stats["over_limit"]);
    assert!(stats["retried_records"].as_u64().unwrap() >= 2, "the hang and the crash were retried: {}", stats["retried_records"]);

    // kill the driver half way, then resume: the same records
    let out_kill = p.dir.join("out-kill");
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(&exe)
        .args(["--ignored", "--exact", "generic_driver_entry", "--nocapture"])
        .env("GENERIC_TEST_CATALOG", &p.catalog)
        .env("GENERIC_TEST_OUT", &out_kill)
        .env("GENERIC_TEST_JOBS", "2")
        .env("GENERIC_TEST_TIMEOUT", "2")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the driver");
    let t0 = Instant::now();
    let killed_at = loop {
        let n = lines(&out_kill.join("records.jsonl"));
        if n >= 12 {
            let _ = child.kill();
            let _ = child.wait();
            break n;
        }
        if let Ok(Some(st)) = child.try_wait() {
            panic!("the driver finished (exit {:?}) before it could be killed ({n} records); the planted run is too fast for this test", st.code());
        }
        if t0.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("no records appeared in 180 s ({n})");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(killed_at >= 12 && killed_at < 50, "killed with {killed_at} of 50 records");
    // the workers of the killed driver exit when their stdin closes; give the last one its current bench
    std::thread::sleep(Duration::from_millis(500));

    let mut cfg = cfg_for(&p.catalog, &out_kill, 2, 2);
    cfg.resume = true;
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0, "the resumed run finished");
    let resumed = read_records(&out_kill);
    assert_eq!(resumed.len(), 50, "the resumed run has all 50 records: {}", resumed.len());
    let mut differences = vec![];
    for (id, a) in &full {
        let b = resumed.get(id).unwrap_or_else(|| panic!("{id} missing after resume"));
        if semantic(a) != semantic(b) {
            differences.push(format!("{id}: {:?} != {:?}", semantic(a), semantic(b)));
        }
    }
    assert!(differences.is_empty(), "resume gives the same records (ignoring ms and cpu_s):\n{}", differences.join("\n"));
}

/// An op-amp whose product (2 MHz) is twice its crossing (a second pole at 600 kHz, 31 deg of phase margin), one
/// whose product and crossing agree with 45 deg of lag between them (a delay), and a comparator with TTL levels: the
/// product, the crossing, the delay and the two levels are all met.
#[test]
fn a_low_second_pole_and_a_ttl_output_are_fitted() {
    bs_ngspice::require_ngspice!();
    let dir = fresh_dir("two-poles");
    let catalog = mini_catalog(
        &dir,
        vec![
            cat_entry("two-1", "TWOPOLE", "opamp", &["INP", "INN", "VP", "VN", "OUT"], false, "two.lib", 2),
            cat_entry("lag-1", "LAGAMP", "opamp", &["INP", "INN", "VP", "VN", "OUT"], false, "lag.lib", 2),
            cat_entry("ttl-1", "TTLCMP", "comparator", &["INP", "INN", "VP", "VN", "OUT"], false, "ttl.lib", 2),
        ],
        &[
            (
                "two.lib",
                "* connections: non-inverting input, inverting input, positive supply, negative supply, output\n\
.SUBCKT TWOPOLE INP INN VP VN OUT\n\
G1 0 1 VALUE={LIMIT(V(INP,INN),-0.0796,0.0796)}\n\
R1 1 0 1e5\n\
C1 1 0 7.9577e-8\n\
D1 1 VP DX\n\
D2 VN 1 DX\n\
G2 0 2 1 0 1\n\
R2 2 0 1\n\
C2 2 0 2.6526e-7\n\
E1 3 0 VALUE={LIMIT(V(2),V(VN)+1,V(VP)-1)}\n\
R3 3 OUT 50\n\
RIN INP INN 1e9\n\
IQ VP VN 1m\n\
.MODEL DX D(IS=1e-14)\n\
.ENDS TWOPOLE\n",
            ),
            (
                "lag.lib",
                "* connections: non-inverting input, inverting input, positive supply, negative supply, output\n\
.SUBCKT LAGAMP INP INN VP VN OUT\n\
G1 0 1 VALUE={LIMIT(V(INP,INN),-0.0796,0.0796)}\n\
R1 1 0 1e5\n\
C1 1 0 7.9577e-8\n\
D1 1 VP DX\n\
D2 VN 1 DX\n\
G2 0 2 1 0 1\n\
R2 2 0 1\n\
C2 2 0 3.2964e-8\n\
E1 3 0 VALUE={LIMIT(2*V(2)-V(1),V(VN)+1,V(VP)-1)}\n\
R3 3 OUT 50\n\
RIN INP INN 1e9\n\
IQ VP VN 1m\n\
.MODEL DX D(IS=1e-14)\n\
.ENDS LAGAMP\n",
            ),
            (
                "ttl.lib",
                "* connections: non-inverting input, inverting input, positive supply, negative supply, output\n\
.SUBCKT TTLCMP INP INN VP VN OUT\n\
E1 1 0 VALUE={IF(V(INP,INN)>0,1,0)}\n\
R1 1 2 1k\n\
C1 2 0 144p\n\
E2 3 0 VALUE={V(VN)+0.35+(V(VP,VN)-1.95)*LIMIT((V(2)-0.45)*10,0,1)}\n\
R3 3 OUT 20\n\
RIN INP INN 1e9\n\
IQ VP VN 1m\n\
.ENDS TTLCMP\n",
            ),
        ],
    );
    let out = dir.join("out");
    let mut cfg = cfg_for(&catalog, &out, 1, 8);
    cfg.job_timeout = 120;
    assert_eq!(generic::run(&mut cfg, false), 0, "the run finished");
    let recs = read_records(&out);
    for (id, keys) in [("two-1", &["gbw", "gbw_lf", "a0_db"][..]), ("lag-1", &["gbw", "gbw_lf", "a0_db"][..]), ("ttl-1", &["tpd", "voh", "vol"][..])] {
        let r = recs.get(id).expect("a record");
        assert_eq!((r.class.as_str(), r.family.as_str(), r.over_limit), ("approx", "params", false), "{id}: {} {:?}", r.reason, r.attempts);
        let e = &r.params.as_ref().expect("a fit")["fit_err"];
        for k in keys {
            assert!(e[*k].as_f64().is_some_and(|x| x < 0.05), "{id} {k}: {e}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A gap that fires has two states at one current: ngspice finds no operating point under the current drive of the clamp
/// bench. That bench only looks for a varistor, so the part still gets its voltage sweep and its own network.
#[test]
fn a_part_the_clamp_bench_stops_on_still_gets_its_network() {
    bs_ngspice::require_ngspice!();
    let dir = fresh_dir("clamp-stops");
    let catalog = mini_catalog(
        &dir,
        vec![cat_entry("gap-1", "GAP1", "diode", &["1", "2"], false, "gap.lib", 2)],
        &[(
            "gap.lib",
            "* planted: a gap that glows after its breakdown and holds while the current flows\n\
.SUBCKT GAP1 1 2\n\
ECTRL 6 0 VALUE {IF(ABS(V(1,2))>9000|ABS(I(VS))>1mA,10,0)}\n\
DT 6 7 DT\n\
CT 7 0 0.2uF\n\
RT 7 0 100\n\
SGAP 1 3 7 0 SGAP\n\
.MODEL SGAP VSWITCH Roff=40MEG Ron=4 Voff=0 Von=9\n\
D1 3 4 DZ\n\
D2 5 4 DZ\n\
VS 5 2 DC 0\n\
.MODEL DZ D(BV=1200 IS=1u RS=4 IBV=10u)\n\
.MODEL DT D(IS=2n N=1.8 RS=0.5)\n\
.ENDS GAP1\n",
        )],
    );
    let out = dir.join("out");
    let mut cfg = cfg_for(&catalog, &out, 1, 4);
    cfg.job_timeout = 180;
    assert_eq!(generic::run(&mut cfg, false), 0, "the run finished");
    let recs = read_records(&out);
    let r = recs.get("gap-1").expect("the planted part has a record");
    let trail = r.attempts.iter().map(|a| (a.stage.clone(), a.family.clone(), a.why.clone())).collect::<Vec<_>>();
    assert!(trail.iter().any(|(_, _, w)| w.contains("equiv clamp")), "the clamp bench stopped, else this test proves nothing: {trail:?}");
    assert_eq!((r.class.as_str(), r.family.as_str()), ("equivalent", "network"), "{} attempts: {trail:?}", r.reason);
    assert!(!r.over_limit);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dead params worker must not take the family stage with it. The planted worker
/// (`generic_dead_params_worker_entry`) is a deterministic stand-in for the load fault the new-base params benches
/// hit: every params attempt dies on a bench timeout (no fit, worker dead, a retry requested) and the retry ladder is
/// used up after three attempts. A real bench timeout is a fatal state of the worker process's ngspice, so the old
/// code ended `retry attempts exhausted after 3: ...` and never tried the multi-pin families: a part
/// with a live network was lost. It now starts a family-only attempt on a fresh worker after the ladder is used up; the
/// stand-in runs the real family stage for that attempt on a planted 3-pin diode network, which the vendor network
/// fits.
#[test]
fn a_dead_params_worker_still_gives_the_family_stage_its_turn() {
    bs_ngspice::require_ngspice!();
    let dir = fresh_dir("family-after-dead-params");
    let catalog = mini_catalog(
        &dir,
        vec![cat_entry("lostnet-1", "LOSTNET", "opamp", &["A", "B", "C"], false, "lostnet.lib", 2)],
        &[(
            "lostnet.lib",
            "* planted fault: the params benches die; the vendor network fits the part\n\
.SUBCKT LOSTNET A B C\n\
D1 A B DA\n\
D2 B C DB\n\
.MODEL DA D(IS=1e-12 N=1.8 RS=0.2)\n\
.MODEL DB D(IS=1e-12 N=1.8 RS=0.2)\n\
.ENDS LOSTNET\n",
        )],
    );
    let out = dir.join("out");
    let mut cfg = cfg_for(&catalog, &out, 1, 4);
    // the family stage has the amplifier families before the network: on a busy machine more than the 20 s of the other tests
    cfg.job_timeout = 120;
    let exe = std::env::current_exe().unwrap();
    cfg.worker = Some((exe, vec!["--ignored".into(), "--exact".into(), "generic_dead_params_worker_entry".into(), "--nocapture".into()]));
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0, "the run finished");
    let recs = read_records(&out);
    let r = recs.get("lostnet-1").expect("the planted part has a record");
    let trail = r.attempts.iter().map(|a| (a.stage.clone(), a.family.clone(), a.err, a.why.clone())).collect::<Vec<_>>();
    assert_eq!(
        (r.class.as_str(), r.family.as_str()),
        ("equivalent", "network"),
        "the family stage runs and wins although the params worker died: {} / {} ({}) attempts: {trail:?}",
        r.class,
        r.family,
        r.reason
    );
    assert!(!r.over_limit && r.err.is_some() && r.limit == Some(1.0), "the network fit is within its limit: err {:?} limit {:?}", r.err, r.limit);
    assert!(!r.no_verdict);
    assert!(r.equiv.is_some(), "the network record is the live block: {:?}", r.equiv);
    // the three params attempts died: one params note each, no fit, and the retry ladder was used up before the family
    let params: Vec<&bs_models::generic::Attempt> = r.attempts.iter().filter(|a| a.stage == "params").collect();
    assert_eq!(params.len(), 3, "one dead params attempt per ladder step: {trail:?}");
    assert!(params.iter().all(|a| a.err.is_none() && a.why.contains("Runs and buffers")), "no params fit came from the dead worker: {trail:?}");
    let net = r.attempts.iter().position(|a| a.stage == "family" && a.family == "network").expect("the vendor network fit is in the record");
    assert!(net >= 3, "the family stage ran only after the params ladder was used up: {trail:?}");
    assert!(r.attempts[..net].iter().all(|a| a.stage == "params"), "every note before the family fit is a dead params attempt: {trail:?}");
    assert!(r.retries >= 3, "the family-only attempt came after the three attempts: retries {}", r.retries);
    assert!(r.reason.is_empty() || !r.reason.contains("exhausted"), "the record is not a retry-exhausted failure: {}", r.reason);
    let stats: Value = serde_json::from_str(&std::fs::read_to_string(out.join("_stats.json")).unwrap()).unwrap();
    assert_eq!(stats["live"], 1, "the planted part counts as live: {}", stats["live"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The worker of the planted test (`a_dead_params_worker_still_gives_the_family_stage_its_turn`): a deterministic
/// stand-in for a worker whose params benches died under load. Every params attempt answers a dead worker with no fit
/// and the retry rule; a family-only attempt (`repair` `family` / `family-converted`) runs the real family stage
/// on the part in this process.
#[test]
#[ignore = "worker process of the planted test"]
fn generic_dead_params_worker_entry() {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let job: GenericJob = serde_json::from_str(&line).expect("a GenericJob line");
        let o = if job.repair == "family" || job.repair == "family-converted" {
            // the family stage really runs: a fresh worker with the params stage skipped
            let mut w = GenericWorker::new(vec![]);
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.run(&job))) {
                Ok(o) => o,
                Err(_) => {
                    let mut o = GenericOut::base(&job);
                    o.class = "none".into();
                    o.reason = "panic: the family stage panicked on this model".into();
                    o
                }
            }
        } else {
            // the planted fault: a params bench timed out (ngspice dead for the worker), no fit; the retry ladder
            // alternates the coarse convergence options and the converted text, exactly as generic.rs asks for
            let why = "params: Runs and buffers, but the open-loop measurements were incomplete. No behavioural fit.";
            let mut o = GenericOut::base(&job);
            o.class = "none".into();
            o.reason = why.into();
            o.retry = Some(if job.repair == "relax" { "converted".into() } else { "relax".into() });
            o.dead = true;
            o.attempts.push(bs_models::generic::Attempt { stage: "params".into(), family: "params".into(), why: why.into(), ..Default::default() });
            o
        };
        let _ = writeln!(out, "@@>job {}", job.id);
        let _ = out.flush();
        let _ = writeln!(out, "@@{}", serde_json::to_string(&o).unwrap_or_default());
        let _ = out.flush();
    }
}

#[test]
fn a_job_no_worker_takes_is_retried_and_left_as_no_verdict_until_resume() {
    bs_ngspice::require_ngspice!();
    let p = planted();
    let cat = p.catalog.clone();
    let out = p.dir.join("out-norun");
    // a worker command that exits before taking any job: the test binary with a test name that does not exist
    let exe = std::env::current_exe().unwrap();
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    cfg.limit = Some(1);
    cfg.worker = Some((exe, vec!["--ignored".into(), "--exact".into(), "no_such_worker_entry".into(), "--nocapture".into()]));
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0);
    let recs = read_records(&out);
    assert_eq!(recs.len(), 1);
    let r = recs.values().next().unwrap();
    assert!(r.no_verdict, "a job no worker took has no verdict: {}", r.reason);
    assert_eq!(r.class, "none");
    assert_eq!(r.retries, 2, "it was retried twice: {:?}", r.attempts.iter().map(|a| &a.why).collect::<Vec<_>>());
    assert!(r.reason.contains("no-run"), "the reason says no worker took it: {}", r.reason);
    // with a working worker, --resume runs the model again and replaces the no-verdict record
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    cfg.limit = Some(1);
    cfg.resume = true;
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0);
    let recs = read_records(&out);
    let r = recs.values().next().unwrap();
    assert!(!r.no_verdict, "the resumed run has a verdict: {}", r.reason);
    assert_ne!(r.class, "none", "and a live class: {:?}", r.class);
}

#[test]
fn a_crash_is_retried_with_the_same_check_and_more_time() {
    bs_ngspice::require_ngspice!();
    let dir = fresh_dir("crash-once");
    // a four-pin network whose vendor text and converted text both run: the retry must measure the vendor text
    let net = "* planted\n.SUBCKT NETX A B C D\nR1 A n1 1k\nR2 n1 B 2k\nR3 n1 C 3k\nR4 C D 4k\n.ENDS\n";
    let cat = mini_catalog(&dir, vec![cat_entry("c-1", "NETX", "other", &["A", "B", "C", "D"], false, "net.lib", 2)], &[("net.lib", net)]);
    let run = |out: &str, crash: bool| {
        let out = dir.join(out);
        let mut cfg = cfg_for(&cat, &out, 1, 5);
        cfg.job_timeout = 60;
        if crash {
            cfg.worker = Some((std::env::current_exe().unwrap(), vec!["--ignored".into(), "--exact".into(), "generic_crash_once_worker_entry".into(), "--nocapture".into()]));
        }
        assert_eq!(generic::run(&mut cfg, false), 0);
        read_records(&out).remove("c-1").expect("c-1")
    };
    std::env::set_var("GENERIC_TEST_CRASH_ONCE", dir.join("crashed"));
    let (plain, again) = (run("out-plain", false), run("out-crash", true));
    assert_eq!((plain.retries, again.retries), (0, 1), "{:?}", again.attempts);
    assert!(again.attempts[0].why.starts_with("crash"), "{:?}", again.attempts);
    // the job of the crashed attempt and the retry differ in the attempt and the time only: the record is the plain one
    assert_eq!((&plain.class, &plain.family, plain.err, &plain.equiv, &plain.how), (&again.class, &again.family, again.err, &again.equiv, &again.how));
    let first: GenericJob = serde_json::from_str(&std::fs::read_to_string(dir.join("crashed")).unwrap()).unwrap();
    assert_eq!((first.attempt, first.repair.as_str(), first.timeout), (0, "", 5));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_memory_gate_starts_no_job_under_its_floor() {
    bs_ngspice::require_ngspice!();
    let p = planted();
    let out = p.dir.join("out-mem");
    let mut cfg = cfg_for(&p.catalog, &out, 1, 2);
    cfg.limit = Some(1);
    cfg.min_free_ram = u64::MAX;
    cfg.max_wait_secs = 1;
    let t0 = Instant::now();
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0);
    assert!(t0.elapsed() < Duration::from_secs(30), "the wait limit stopped the run");
    let recs = read_records(&out);
    assert_eq!(recs.len(), 1);
    let r = recs.values().next().unwrap();
    assert!(r.no_verdict, "no job was started: {}", r.reason);
    assert!(r.reason.contains("memory under the floor"), "the reason names the memory gate: {}", r.reason);
    assert_eq!(r.attempts.len(), 1, "no bench ran: {:?}", r.attempts);
}

fn mini_catalog(dir: &Path, entries: Vec<Value>, files: &[(&str, &str)]) -> PathBuf {
    let models = dir.join("models");
    std::fs::create_dir_all(&models).unwrap();
    for (name, text) in files {
        std::fs::write(models.join(name), text).unwrap();
    }
    let cat = dir.join("catalog");
    std::fs::create_dir_all(&cat).unwrap();
    let mut by_kind: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for e in &entries {
        by_kind.entry(e["kind"].as_str().unwrap_or("other").to_string()).or_default().push(e.clone());
    }
    let mut files_map = serde_json::Map::new();
    for (kind, list) in &by_kind {
        let shard = format!("models-{kind}.json");
        std::fs::write(cat.join(&shard), serde_json::to_string(list).unwrap()).unwrap();
        files_map.insert(kind.clone(), json!([shard]));
    }
    let categories = json!({ "sources": { "planted": { "root": models.to_string_lossy().replace('\\', "/") } }, "files": files_map });
    std::fs::write(cat.join("categories.json"), serde_json::to_string(&categories).unwrap()).unwrap();
    cat
}

fn cat_entry(id: &str, mpn: &str, kind: &str, pins: &[&str], encrypted: bool, file: &str, line: usize) -> Value {
    json!({
        "id": id, "mpn": mpn, "kind": kind, "manufacturer": Value::Null, "dialect": "spice", "encrypted": encrypted,
        "pins": pins, "file": file, "line": line, "description": "", "source": "planted", "type": "subckt"
    })
}

/// An encrypted vendor file is never opened or run: an encrypted entry without a datasheet stand-in stays
/// `encrypted` (even when the file is missing or would fit if it ran), and no bench runs.
#[test]
fn encrypted_entries_without_a_stand_in_stay_encrypted_and_their_files_are_never_read() {
    let dir = fresh_dir("enc");
    let entry = |id: &str, mpn: &str, file: &str| {
        json!({
            "id": id, "mpn": mpn, "kind": "other", "manufacturer": Value::Null, "dialect": "spice", "encrypted": true,
            "pins": ["A", "B"], "file": file, "line": 2, "description": "", "source": "planted", "type": "subckt"
        })
    };
    let cat = mini_catalog(
        &dir,
        vec![
            entry("enc-missing", "ENC1", "missing.lib"),
            entry("enc-valid", "ENC2", "valid.lib"),
            entry("enc-garbage", "ENC3", "garbage.lib"),
        ],
        &[
            ("valid.lib", "* would be a resistor equivalent if it ran\n.SUBCKT ENC2 A B\nR1 A B 1k\n.ENDS\n"),
            ("garbage.lib", "this is not a spice library\n"),
        ],
    );
    let out = dir.join("out");
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0);
    let recs = read_records(&out);
    assert_eq!(recs.len(), 3);
    for (id, r) in &recs {
        assert_eq!(r.class, "encrypted", "{id}: {} ({})", r.class, r.reason);
        assert_eq!(r.family, "none", "{id}: an encrypted file is never run");
        assert!(r.attempts.is_empty(), "{id}: no bench ran: {:?}", r.attempts);
        assert!(!r.built_from_datasheet, "{id}: no stand-in family is registered in this build");
        assert!(r.reason.contains("no datasheet stand-in"), "{id}: {}", r.reason);
        assert!(r.err.is_none() && r.limit.is_none() && !r.over_limit, "{id}: no live error");
        assert!(!r.no_verdict);
    }
    assert_eq!(lines(&out.join("records.jsonl")), 3);
    let stats: Value = serde_json::from_str(&std::fs::read_to_string(out.join("_stats.json")).unwrap()).unwrap();
    assert_eq!(stats["classes"]["encrypted"], 3);
    assert_eq!(stats["built_from_datasheet"], 0);
    // the run never needed the missing file: nothing in the record says the file was read
    assert!(recs["enc-missing"].reason.contains("encrypted"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model listed in the catalog's `non-parts.json` (a helper block, a thermal network) is never measured and
/// never live: its record is `non-part` with the listed reason; the other models of the same catalog run normally.
#[test]
fn a_listed_non_part_is_recorded_as_non_part_and_never_measured() {
    let dir = fresh_dir("nonpart");
    let cat = mini_catalog(
        &dir,
        vec![
            cat_entry("np-1", "HELPER_X", "other", &["A", "B", "C"], false, "helper.lib", 1),
            cat_entry("np-2", "THERM_X", "other", &["50", "40", "100"], false, "therm.lib", 1),
            cat_entry("ok-1", "RES_OK", "other", &["A", "B"], false, "res.lib", 1),
        ],
        &[
            ("helper.lib", ".SUBCKT HELPER_X A B C\nR1 A B 1k\n.ENDS\n"),
            ("therm.lib", ".SUBCKT THERM_X 50 40 100\nR1 50 40 1k\n.ENDS\n"),
            ("res.lib", ".SUBCKT RES_OK A B\nR1 A B 220\n.ENDS\n"),
        ],
    );
    std::fs::write(
        cat.join("non-parts.json"),
        json!({ "generated": "test", "total": 2, "about": "planted non-parts", "non_parts": { "np-1": "helper subcircuit, not a placeable part", "np-2": "not a placeable part: thermal network (power-MOSFET thermal RC, pins 50 40 100)" } }).to_string(),
    )
    .unwrap();
    let out = dir.join("out");
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0);
    let recs = read_records(&out);
    assert_eq!(recs.len(), 3);
    for (id, what) in [("np-1", "helper subcircuit"), ("np-2", "thermal network")] {
        let r = &recs[id];
        assert_eq!((r.class.as_str(), r.family.as_str()), ("non-part", "non-part"), "{id}: {} / {}", r.class, r.family);
        assert!(r.reason.contains(what), "{id}: {}", r.reason);
        assert!(r.attempts.is_empty(), "{id}: nothing was measured: {:?}", r.attempts);
        assert!(r.err.is_none() && r.limit.is_none() && !r.over_limit && !r.no_verdict);
        assert!(!r.built_from_datasheet);
    }
    let ok = &recs["ok-1"];
    assert_eq!((ok.class.as_str(), ok.family.as_str()), ("equivalent", "res"), "{} / {}", ok.class, ok.reason);
    assert!(!ok.attempts.is_empty());
    let stats: Value = serde_json::from_str(&std::fs::read_to_string(out.join("_stats.json")).unwrap()).unwrap();
    assert_eq!(stats["non_part"], 2);
    assert_eq!(stats["classes"]["non-part"], 2);
    assert_eq!(stats["live"], 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--resume` runs only new or changed ids: an unchanged model is not measured again (no new line in records.jsonl,
/// same record), a model whose vendor file changed is rerun and its record replaced.
#[test]
fn resume_reruns_only_a_changed_model() {
    let dir = fresh_dir("rerun");
    let cat = mini_catalog(
        &dir,
        vec![
            cat_entry("r-1", "RESX", "other", &["A", "B"], false, "r1.lib", 1),
            cat_entry("r-2", "RESY", "other", &["A", "B"], false, "r2.lib", 1),
            cat_entry("d-1", "DIODEX", "diode", &["A", "K"], false, "d1.lib", 1),
        ],
        &[
            ("r1.lib", ".SUBCKT RESX A B\nR1 A B 100\n.ENDS\n"),
            ("r2.lib", ".SUBCKT RESY A B\nR1 A B 220\n.ENDS\n"),
            ("d1.lib", ".model DIODEX D(IS=2e-12 N=1 RS=0.2)\n"),
        ],
    );
    let out = dir.join("out");
    let lines = |out: &Path| -> usize { std::fs::read_to_string(out.join("records.jsonl")).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).count() };
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    assert_eq!(generic::run(&mut cfg, false), 0);
    assert_eq!(lines(&out), 3);
    let first = read_records(&out);
    assert_eq!(first.len(), 3);
    assert_eq!(first["r-2"].class, "equivalent");
    // nothing changed: resume measures nothing and appends nothing
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    cfg.resume = true;
    assert_eq!(generic::run(&mut cfg, false), 0);
    assert_eq!(lines(&out), 3, "unchanged models are not rerun");
    // one vendor file changed: resume reruns exactly that model and replaces its record
    std::fs::write(dir.join("models").join("r2.lib"), ".SUBCKT RESY A B\nR2 A B 470\n.ENDS\n").unwrap();
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    cfg.resume = true;
    assert_eq!(generic::run(&mut cfg, false), 0);
    assert_eq!(lines(&out), 4, "only the changed model is rerun");
    let second = read_records(&out);
    assert_eq!(second.len(), 3);
    assert_ne!(second["r-2"].hash, first["r-2"].hash, "the changed file gives a new content hash");
    assert_eq!(second["r-1"].hash, first["r-1"].hash, "the unchanged models keep their hash");
    let rv = second["r-2"].equiv.as_ref().unwrap()["p"]["r"].as_f64().unwrap();
    assert!((rv - 470.0).abs() < 5.0, "the new file's resistance is fitted: {rv}");
    // --force reruns even the unchanged ids
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    cfg.resume = true;
    assert_eq!(generic::run(&mut cfg, true), 0);
    assert_eq!(lines(&out), 7, "force reruns all three");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The large planted catalog is written to a temp folder once per test; keep the helper used (a compile check that
/// the builder's file-block helper is not dead).
#[test]
fn the_planted_catalog_has_the_planned_mix() {
    let p = planted();
    let cat = bs_models::catalog::Catalog::open(&p.catalog).unwrap();
    let mut kinds = BTreeMap::new();
    let mut n = 0;
    for k in cat.kinds() {
        let e = cat.entries(&k).unwrap();
        n += e.len();
        kinds.insert(k, e.len());
    }
    assert_eq!(n, 50);
    assert_eq!(kinds["diode"], 11);
    assert_eq!(kinds["zener"], 5);
    assert_eq!(kinds["schottky"], 4);
    assert_eq!(kinds["npn"], 5);
    assert_eq!(kinds["pnp"], 4);
    assert_eq!(kinds["nmos"], 3);
    assert_eq!(kinds["pmos"], 2);
    assert_eq!(kinds["jfet"], 2);
    assert_eq!(kinds["logic"], 6);
    assert_eq!(kinds["other"], 8);
    // every entry resolves to its file
    for k in cat.kinds() {
        for e in cat.entries(&k).unwrap() {
            let path = cat.path_of(&e).unwrap();
            assert!(path.is_file(), "{} -> {}", e.mpn, path.display());
        }
    }
}

/// A datasheet-built stand-in counts as live (its own class, flagged `built_from_datasheet`); a nominal inductor
/// built from the maker's part-number code is `functional` and not flagged as a datasheet record; an encrypted
/// entry without a stand-in stays `encrypted`. The vendor files do not exist: they are never read.
#[test]
fn encrypted_stand_ins_count_as_live_and_part_number_inductors_are_functional() {
    let dir = fresh_dir("encfit");
    let cat = mini_catalog(
        &dir,
        vec![
            cat_entry("f42c97e6dcc71543", "UCC27712_TRANS", "other", &["HI", "LI", "VDD", "COM", "HB", "HO", "HS", "LO"], true, "missing-gatedrv.lib", 1),
            cat_entry("308090b2af53d8f5", "SN74LVC125A_BUF", "logic", &["A", "OE", "Y", "VCC", "GND"], true, "missing-gate.lib", 1),
            cat_entry("1a68199744496c83", "1217ASH100M", "other", &["port1", "port2"], true, "missing-inductor.lib", 1),
            cat_entry("deadbeef00000001", "UNKNOWN_ENC", "other", &["A", "B"], true, "missing-unknown.lib", 1),
        ],
        &[],
    );
    let out = dir.join("out");
    let mut cfg = cfg_for(&cat, &out, 1, 2);
    let code = generic::run(&mut cfg, false);
    assert_eq!(code, 0);
    let recs = read_records(&out);
    assert_eq!(recs.len(), 4);

    // (a) datasheet-built gate driver: live class equivalent, flagged, its record kept
    let gd = &recs["f42c97e6dcc71543"];
    assert_eq!(gd.class, "equivalent", "{} / {}", gd.class, gd.reason);
    assert_eq!(gd.family, "datasheet-gatedrv");
    assert!(gd.built_from_datasheet, "a datasheet stand-in is flagged");
    // measured on the finished part, so never exactly the datasheet value
    assert!(gd.err.is_some_and(|e| e > 0.0 && e < 0.06) && gd.limit == Some(1.0) && !gd.over_limit, "{:?} {}", gd.err, gd.reason);
    assert_eq!(gd.attempts[0].stage, "datasheet");
    assert!(gd.reason.contains("datasheet-built") && gd.reason.contains("encrypted"), "{}", gd.reason);
    let e = gd.equiv.as_ref().expect("equiv record");
    assert_eq!((e["type"].as_str(), e["variant"].as_str()), (Some("gatedrv"), Some("half_bridge")));
    assert_eq!(e["pins"], json!([0, 1, 2, 3, 5, 6, 7, 4]));
    assert_eq!(e["p"]["vdd_uvlo"], 8.9);

    // (a2) datasheet-built truth-table block: functional
    let g = &recs["308090b2af53d8f5"];
    assert_eq!((g.class.as_str(), g.family.as_str()), ("functional", "datasheet-gate"), "{} / {}", g.class, g.reason);
    assert!(g.built_from_datasheet);
    let e = g.equiv.as_ref().expect("equiv record");
    assert_eq!((e["type"].as_str(), e["variant"].as_str()), (Some("gate"), Some("tri_buf_p")));
    assert_eq!(e["pins"], json!([0, 1, 2, 3, 4]));

    // (b) nominal inductor from the Murata part-number code: functional, not a datasheet record
    let m = &recs["1a68199744496c83"];
    assert_eq!((m.class.as_str(), m.family.as_str()), ("functional", "partnum-inductor"), "{} / {}", m.class, m.reason);
    assert!(!m.built_from_datasheet, "built from the part number, not from a datasheet");
    assert_eq!((m.err, m.limit, m.over_limit), (Some(0.0), None, false));
    assert_eq!(m.attempts[0].stage, "datasheet");
    assert!(m.reason.contains("part-number-built"), "{}", m.reason);
    let e = m.equiv.as_ref().expect("equiv record");
    assert_eq!(e["type"], "ind");
    assert_eq!(e["p"]["l"], 1e-5);
    assert_eq!(e["pins"], json!([0, 1]));

    // (c) encrypted without a stand-in: encrypted, nothing ran, the vendor file was never read
    let u = &recs["deadbeef00000001"];
    assert_eq!((u.class.as_str(), u.family.as_str()), ("encrypted", "none"));
    assert!(!u.built_from_datasheet);
    assert!(u.attempts.is_empty(), "{:?}", u.attempts);
    assert!(u.reason.contains("no datasheet stand-in"), "{}", u.reason);
    assert!(u.err.is_none() && u.limit.is_none() && !u.over_limit);

    let stats: Value = serde_json::from_str(&std::fs::read_to_string(out.join("_stats.json")).unwrap()).unwrap();
    assert_eq!(stats["built_from_datasheet"], 2);
    assert_eq!(stats["live"], 3);
    assert_eq!(stats["classes"]["encrypted"], 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A timeout makes the driver retry a model with `repair = "relax"`: the worker starts at relax level 3, a
/// 4x coarser DC sweep at reltol 3e-3. That coarse run used to be compared with the level-0 bench by index:
/// the plain diodes D02 and D10 were recorded `over_limit`, err 1e6 ("rev: I(VBS) at VBS=-33.75 (ours
/// 1.33e-9, ngspice 0.340)": our 50th point against ngspice's -135 V breakdown), and the BJT dropped from
/// exact to an approx fit. Forcing the relaxed start (the retry's own repair rule; no waiting for a busy
/// PC) must give the same verdict as a plain start: the part keeps its clean level-0 verdict. The relaxed
/// try stays in `attempts`.
#[test]
fn a_forced_relaxed_start_gives_the_same_verdict_as_a_plain_start() {
    bs_ngspice::require_ngspice!();
    let dir = fresh_dir("relaxed-start");
    let f = dir.join("d.lib");
    std::fs::write(
        &f,
        "* d
.MODEL D02 D(IS=1.30e-9 N=1.65 RS=0.4 BV=100 IBV=5u)
.MODEL D10 D(IS=3.70e-9 N=2.05 RS=1.2 BV=100 IBV=5u)
.MODEL Q01 NPN(IS=1e-14 BF=120 VAF=100 IKF=0.3 ISE=1e-13 NE=1.5 RB=10 RC=1 RE=0.5 CJE=2p CJC=1p TF=0.3n)
.MODEL M01 NMOS(LEVEL=1 VTO=2.0 KP=15m LAMBDA=0.01 RD=0.1 RS=0.05)
",
    )
    .unwrap();
    let job = |mpn: &str, kind: &str, ty: &str, line: usize, repair: &str| GenericJob {
        id: mpn.to_ascii_lowercase(),
        mpn: mpn.into(),
        kind: kind.into(),
        ty: ty.into(),
        path: f.clone(),
        line,
        pins: vec![],
        hash: String::new(),
        encrypted: false,
        attempt: if repair.is_empty() { 0 } else { 1 },
        repair: repair.into(),
        timeout: 20,
        limit: 0,
        skip_families: vec![],
        figures: None,
    };
    for (mpn, kind, ty, line) in [("D02", "diode", "model:D", 2), ("D10", "diode", "model:D", 3), ("Q01", "npn", "model:NPN", 4), ("M01", "nmos", "model:NMOS", 5)] {
        let mut w = GenericWorker::new(vec![]);
        let plain = w.run(&job(mpn, kind, ty, line, ""));
        let mut w = GenericWorker::new(vec![]);
        let forced = w.run(&job(mpn, kind, ty, line, "relax"));
        assert_eq!(plain.class, "exact", "{mpn} plain: {} ({}): {}", plain.class, plain.reason, plain.attempts.iter().map(|a| a.why.clone()).collect::<Vec<_>>().join(" | "));
        assert!(!plain.over_limit, "{mpn} plain: over its limit: err {:?}", plain.err);
        assert_eq!(
            (forced.class.as_str(), forced.family.as_str(), forced.over_limit),
            (plain.class.as_str(), plain.family.as_str(), plain.over_limit),
            "{mpn}: the forced relaxed start changed the verdict: {} err {:?} over {} ({}); plain {} err {:?}",
            forced.class,
            forced.err,
            forced.over_limit,
            forced.reason,
            plain.class,
            plain.err
        );
        assert_eq!(forced.err, plain.err, "{mpn}: the forced relaxed start changed the error");
        let params: Vec<&bs_models::generic::Attempt> = forced.attempts.iter().filter(|a| a.stage == "params").collect();
        assert!(params.first().is_some_and(|a| a.over_limit), "{mpn}: the relaxed try is not in attempts: {:?}", forced.attempts.iter().map(|a| (&a.stage, a.over_limit, &a.why)).collect::<Vec<_>>());
        assert!(params.last().is_some_and(|a| !a.over_limit), "{mpn}: the clean level-0 verdict is not last: {:?}", forced.attempts.iter().map(|a| (&a.stage, a.over_limit, &a.why)).collect::<Vec<_>>());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part whose own family fitted keeps that record when the comparison of its network would outlast the job. TLC555X, a timer
/// within 0.03 %, ended as "the worker did not answer": 28 pin pairs of its network took longer than the driver waits.
#[test]
fn a_fitted_part_is_not_lost_to_a_slow_network() {
    bs_ngspice::require_ngspice!();
    let dir = fresh_dir("slow-network");
    let f = dir.join("m.lib");
    std::fs::write(
        &f,
        "* m
.SUBCKT 74HC04Q A Y VCC GND
MP1 n1 A VCC VCC PX W=40u L=1u
MN1 n1 A GND GND NX W=20u L=1u
MP2 n2 n1 VCC VCC PX W=120u L=1u
MN2 n2 n1 GND GND NX W=60u L=1u
MP3 Y n2 VCC VCC PX W=800u L=1u
MN3 Y n2 GND GND NX W=400u L=1u
C1 n1 GND 0.5p
C2 n2 GND 1p
.MODEL NX NMOS(LEVEL=1 VTO=0.8 KP=60u LAMBDA=0.02)
.MODEL PX PMOS(LEVEL=1 VTO=-0.8 KP=30u LAMBDA=0.02)
.ENDS
",
    )
    .unwrap();
    let run = |limit: u64| {
        let pins = ["A", "Y", "VCC", "GND"].map(String::from).to_vec();
        let job = GenericJob { id: "inv".into(), mpn: "74HC04Q".into(), kind: "logic".into(), ty: "subckt".into(), path: f.clone(), line: 2, pins, timeout: 20, limit, ..Default::default() };
        GenericWorker::new(vec![]).run(&job)
    };
    let free = run(0);
    assert_eq!((free.class.as_str(), free.family.as_str()), ("equivalent", "network"), "{} {:?}", free.reason, free.attempts);
    // 21 s for the job and 20 s for a bench: the network could still run when the driver kills the worker
    let short = run(21);
    assert_eq!((short.class.as_str(), short.family.as_str(), short.over_limit), ("functional", "gate", false), "{} {:?}", short.reason, short.attempts);
    assert!(short.equiv.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A deterministic sample of live catalog entries of one kind: the model-params record says exact or approx.
fn live_sample(cat: &bs_models::catalog::Catalog, kind: &str, want: usize, seed: u64) -> Vec<bs_models::catalog::Entry> {
    let live = bs_models::pool::load_shards(&cat.dir.join("model-params"), kind);
    let mut pool: Vec<bs_models::catalog::Entry> = cat
        .entries(kind)
        .unwrap_or_else(|e| panic!("{kind}: {e}"))
        .into_iter()
        .filter(|e| !e.encrypted && matches!(live.get(&e.id).and_then(|v| v.get("class")).and_then(|c| c.as_str()), Some("exact") | Some("approx")))
        .collect();
    assert!(pool.len() >= want, "{kind}: only {} live entries, need {want}", pool.len());
    pool.sort_by(|a, b| a.id.cmp(&b.id));
    let mut s = seed;
    for i in (1..pool.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let j = (s % (i as u64 + 1)) as usize;
        pool.swap(i, j);
    }
    pool.truncate(want);
    pool
}

/// 50 random live diodes and 50 random live transistors (25 npn + 25 pnp), each measured twice by the same
/// worker: a plain start and a forced relaxed start (`repair = "relax"`, the retry after a timeout). Both
/// starts must give the same class and the same over-limit verdict. Needs the full catalog and its model
/// files; run it directly (normal priority, not a build):
///   BSPICE_CATALOG=<repo>/ui/public/catalog BSPICE_MODELS=<models>
///   target/.../generic_run-<hash>.exe live_diodes_and_transistors --ignored --exact --nocapture
/// `ENG_RETRY_IDS=id1,id2` runs those catalog entries instead of the random sample (the parts whose stored
/// record was over its limit after a relaxed run, for the before-and-after list).
#[test]
#[ignore = "needs the full catalog and its model files (BSPICE_CATALOG, BSPICE_MODELS); run with --ignored"]
fn live_diodes_and_transistors_get_the_same_verdict_from_a_forced_relaxed_start() {
    bs_ngspice::require_ngspice!();
    let dir = PathBuf::from(std::env::var("BSPICE_CATALOG").expect("BSPICE_CATALOG=<the catalog folder>"));
    let cat = bs_models::catalog::Catalog::open(&dir).expect("catalog");
    let ids_var = std::env::var("ENG_RETRY_IDS").ok();
    let groups: Vec<(String, Vec<bs_models::catalog::Entry>)> = match &ids_var {
        Some(ids) => {
            let want: Vec<String> = ids.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            let mut groups: Vec<(String, Vec<bs_models::catalog::Entry>)> = vec![];
            for kind in cat.kinds() {
                let hit: Vec<bs_models::catalog::Entry> = cat.entries(&kind).unwrap_or_default().into_iter().filter(|e| want.contains(&e.id)).collect();
                if !hit.is_empty() {
                    groups.push((kind, hit));
                }
            }
            let found: Vec<String> = groups.iter().flat_map(|(_, v)| v.iter().map(|e| e.id.clone())).collect();
            let missing: Vec<String> = want.iter().filter(|i| !found.contains(i)).cloned().collect();
            assert!(missing.is_empty(), "ids not in the catalog: {missing:?}");
            groups
        }
        None => vec![("diode".into(), live_sample(&cat, "diode", 50, 0x9e37_79b9_7f4a_7c15)), ("npn".into(), live_sample(&cat, "npn", 25, 0xbf58_476d_1ce4_e5b9)), ("pnp".into(), live_sample(&cat, "pnp", 25, 0x94d0_49bb_1331_11eb))],
    };
    let mut bad: Vec<String> = vec![];
    let mut n = 0usize;
    let mut csv = String::from("kind,id,mpn,stored,plain_class,plain_over,plain_err,forced_class,forced_over,forced_err,same\n");
    for (kind, sample) in &groups {
        let stored = bs_models::pool::load_shards(&cat.dir.join("model-params"), kind);
        for e in sample {
            let path = cat.path_of(e).unwrap_or_else(|| panic!("{}: no source root `{}`", e.mpn, e.source));
            let job = |repair: &str| GenericJob {
                id: e.id.clone(),
                mpn: e.mpn.clone(),
                kind: e.kind.clone(),
                ty: e.ty.clone(),
                path: path.clone(),
                line: e.line,
                pins: e.pins.clone(),
                hash: String::new(),
                encrypted: e.encrypted,
                attempt: if repair.is_empty() { 0 } else { 1 },
                repair: repair.into(),
                timeout: 60,
                limit: 0,
                skip_families: vec![],
                figures: None,
            };
            let mut w = GenericWorker::new(bs_models::catalog::default_search_dirs());
            let plain = w.run(&job(""));
            let mut w = GenericWorker::new(bs_models::catalog::default_search_dirs());
            let forced = w.run(&job("relax"));
            let same = plain.class == forced.class && plain.over_limit == forced.over_limit;
            let st = stored.get(&e.id).and_then(|v| v.get("class")).and_then(|c| c.as_str()).unwrap_or("");
            println!("{kind}\t{}\t{}\t{st}\tplain={} over={} err={:?}\tforced={} over={} err={:?}\t{}", e.id, e.mpn, plain.class, plain.over_limit, plain.err, forced.class, forced.over_limit, forced.err, if same { "same" } else { "DIFFERENT" });
            csv.push_str(&format!("{kind},{},{},{st},{},{},{:?},{},{},{:?},{}\n", e.id, e.mpn, plain.class, plain.over_limit, plain.err, forced.class, forced.over_limit, forced.err, same));
            if !same {
                bad.push(format!("{kind} {} ({}): plain {} over {} err {:?}; forced {} over {} err {:?}", e.mpn, e.id, plain.class, plain.over_limit, plain.err, forced.class, forced.over_limit, forced.err));
            }
            n += 1;
        }
    }
    if let Some(p) = std::env::var_os("ENG_RETRY_CSV") {
        std::fs::write(p, &csv).expect("write CSV");
    }
    println!("{n} parts: {}/{} same class and over-limit verdict", n - bad.len(), n);
    if ids_var.is_none() {
        assert!(n == 100, "the sample is 50 diodes + 50 transistors: {n}");
    }
    assert!(bad.is_empty(), "{} of {n} differ between the plain and the forced relaxed start:\n{}", bad.len(), bad.join("\n"));
}
