//! Mutation fuzz over the shipped examples: odd input must give Diags, never a panic.
use bs_engine::analysis;
use bs_engine::*;
use serde_json::{json, Value};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() as usize) % n
        }
    }
}

/// FNV-1a 64 of a file's path below examples/ ('/' separators): each example's mutations come from its own name, so
/// examples added or removed elsewhere do not change which mutations another one gets (the seed was its index in the
/// sorted list, and every new example shifted the rest).
fn name_seed(root: &std::path::Path, f: &std::path::Path) -> u64 {
    let rel = f.strip_prefix(root).unwrap_or(f).to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    let mut h: u64 = 0xcbf29ce484222325;
    for b in rel.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if !p.ends_with("_src") {
                    collect(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "bsc") {
                out.push(p);
            }
        }
    }
}

fn mutate(v: &mut Value, r: &mut Rng) -> String {
    let weird = [json!(null), json!("abc"), json!(-1), json!(0), json!(1e308), json!([]), json!({}), json!(1e-300), json!(true), json!("1k")];
    let parts_len = v["parts"].as_array().map(|a| a.len()).unwrap_or(0);
    match r.below(8) {
        0 if parts_len > 0 => {
            let k = r.below(parts_len);
            v["parts"].as_array_mut().unwrap().remove(k);
            format!("remove part {k}")
        }
        1 | 2 | 3 if parts_len > 0 => {
            let k = r.below(parts_len);
            let keys: Vec<String> = v["parts"][k]["p"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
            if keys.is_empty() {
                return "noop".into();
            }
            let key = keys[r.below(keys.len())].clone();
            let w = weird[r.below(weird.len())].clone();
            let id = v["parts"][k]["id"].clone();
            v["parts"][k]["p"][&key] = w.clone();
            format!("part {id} p.{key} = {w}")
        }
        4 if parts_len > 0 => {
            let k = r.below(parts_len);
            let pins = v["parts"][k]["pins"].as_array_mut().unwrap();
            if !pins.is_empty() {
                match r.below(3) {
                    0 => {
                        pins.pop();
                    }
                    1 => {
                        let first = pins[0].clone();
                        pins.push(first);
                    }
                    _ => pins.clear(),
                }
            }
            format!("mangle pins of part {k}")
        }
        5 if parts_len > 1 => {
            let k = r.below(parts_len);
            let j = r.below(parts_len);
            let ty = v["parts"][j]["type"].clone();
            v["parts"][k]["type"] = ty.clone();
            format!("part {k} type -> {ty}")
        }
        6 => {
            if let Some(w) = v["wires"].as_array_mut() {
                if !w.is_empty() {
                    let k = r.below(w.len());
                    w.remove(k);
                }
            }
            "remove wire".into()
        }
        _ if parts_len > 0 => {
            let k = r.below(parts_len);
            let id = v["parts"][k]["id"].clone();
            if let Some(o) = v["parts"][k].as_object_mut() {
                o.remove("variant");
                o.insert("variant".into(), json!(["", "zzz", "power", "4pin", "shunt"][r.below(5)]));
            }
            format!("variant of {id}")
        }
        _ => "noop".into(),
    }
}

#[test]
fn mutated_examples_never_panic() {
    let mut files = Vec::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    collect(&root, &mut files);
    files.sort();
    let per_file: usize = std::env::var("FUZZ_N").ok().and_then(|s| s.parse().ok()).unwrap_or(2);
    let mut bad = Vec::new();
    let mut runs = 0;
    // watchdog: an analysis (op, tran or live) of a case that does not finish in 30 s is a hang
    let progress = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let last = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    // it ends with this test: left running, it saw no progress and ended the whole test program 30 to 60 s later
    let (_running, over) = std::sync::mpsc::channel::<()>();
    {
        let (p, l) = (progress.clone(), last.clone());
        std::thread::spawn(move || {
            let mut seen = usize::MAX;
            while over.recv_timeout(std::time::Duration::from_secs(30)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                let now = p.load(std::sync::atomic::Ordering::SeqCst);
                if now == seen {
                    eprintln!("HANG in {}", l.lock().unwrap());
                    std::process::exit(3);
                }
                seen = now;
            }
        });
    }
    for f in files.iter() {
        if let Ok(only) = std::env::var("FUZZ_ONLY") {
            if !f.to_string_lossy().contains(&only) {
                continue;
            }
        }
        let txt = std::fs::read_to_string(f).unwrap();
        let Ok(base) = serde_json::from_str::<Value>(&txt) else { continue };
        // run each example over at most its own time scale: a nanosecond transmission-line example simulated for
        // 20 us is 4000 GHz cycles (minutes in debug), which the watchdog would report as a hang
        let stop = base.pointer("/sim/simulate/stop").and_then(|v| v.as_f64()).filter(|s| *s > 0.0).unwrap_or(2e-5).min(2e-5);
        for m in 0..per_file {
            let mut r = Rng(0x9E3779B97F4A7C15 ^ name_seed(&root, f).rotate_left(20) ^ m as u64);
            let mut v = base.clone();
            let mut what = Vec::new();
            for _ in 0..1 + r.below(2) {
                what.push(mutate(&mut v, &mut r));
            }
            let json = v.to_string();
            progress.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *last.lock().unwrap() = format!("{} :: {} ::: {}", f.file_name().unwrap().to_string_lossy(), what.join("; "), &json[..json.len().min(0)]);
            if std::env::var("FUZZ_DUMP").is_ok() {
                std::fs::write(std::env::temp_dir().join("fuzz_last.json"), &json).unwrap();
            }
            if std::env::var("FUZZ_TRACE").is_ok() {
                eprintln!("RUN {} :: {}", f.file_name().unwrap().to_string_lossy(), what.join("; "));
            }
            // Ok(None): fine; Ok(Some(what)): a result that claims success holds NaN / inf (silent failure)
            let stage = |p: &std::sync::atomic::AtomicUsize| {
                p.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            };
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Option<&'static str> {
                let fin = |v: &[f64]| v.iter().all(|x| x.is_finite());
                let Ok(c) = load(&json) else { return None };
                if let Ok(op) = analysis::op(&c) {
                    if !fin(&op.node_v) || !op.pin_i.iter().all(|p| fin(p)) {
                        return Some("op");
                    }
                }
                stage(&progress);
                if let Ok(w) = analysis::tran(&c, stop, (stop / 20.0).min(1e-6)) {
                    if !w.series.iter().all(|s| fin(&s.values)) {
                        return Some("tran");
                    }
                }
                stage(&progress);
                if let Ok(mut l) = Live::new(&c) {
                    let r = l.advance(stop, 1e3);
                    if !r.stopped && !fin(&l.frame().node_v) {
                        return Some("live");
                    }
                    let _ = l.edit(&c);
                }
                None
            }));
            runs += 1;
            match res {
                Err(_) => bad.push(format!("{} :: {}", f.file_name().unwrap().to_string_lossy(), what.join("; "))),
                Ok(Some(a)) => bad.push(format!("{} :: {} :: {a} result holds NaN / inf without an error", f.file_name().unwrap().to_string_lossy(), what.join("; "))),
                Ok(None) => {}
            }
        }
    }
    println!("fuzz runs {runs}");
    assert!(bad.is_empty(), "panics:\n{}", bad.join("\n"));
}
