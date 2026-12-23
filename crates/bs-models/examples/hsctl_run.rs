//! Power-path controller harness: runs the `hsctl` family on catalog regulator entries and writes one JSON line per
//! part (`{"id","mpn","applies","record","live","why"}` or `{"id","mpn","applies":false}`).
//!
//! ```text
//! hsctl_run --catalog <dir> --ids <id,id,...> --out <file.jsonl> --timeout 120 --live
//! hsctl_run --catalog <dir> --mpns LM5060_TRANS,LM25061-1_TRANS --out <file.jsonl>
//! ```
//!
//! With `--live` the LIVE START CHECK runs on every fitted record: the block starts in the live engine with the
//! fitted values (`Live::new_with`, rescue off), enable / OFF off and on, light load (470 Ohm) and full load.

use bs_models::catalog::{Catalog, Entry};
use bs_models::equiv::EquivJob;
use bs_models::equiv_multi::hsctl;
use serde_json::{json, Value};
use std::io::Write;

fn arg(a: &[String], key: &str) -> Option<String> {
    a.iter().position(|x| x == key).and_then(|i| a.get(i + 1)).cloned()
}
fn flag(a: &[String], key: &str) -> bool {
    a.iter().any(|x| x == key)
}
fn list(s: &str) -> Vec<String> {
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let catalog = arg(&a, "--catalog").unwrap_or_else(|| "ui/public/catalog".into());
    let timeout: u64 = arg(&a, "--timeout").and_then(|s| s.parse().ok()).unwrap_or(120);
    let live = flag(&a, "--live");
    let out = arg(&a, "--out");
    let ids = arg(&a, "--ids").map(|s| list(&s)).unwrap_or_default();
    let mpns = arg(&a, "--mpns").map(|s| list(&s)).unwrap_or_default();
    let cat = match Catalog::open(std::path::Path::new(&catalog)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hsctl_run: {e}");
            std::process::exit(1);
        }
    };
    let mut entries: Vec<Entry> = cat.entries("regulator").unwrap_or_default();
    if !ids.is_empty() {
        entries.retain(|e| ids.iter().any(|i| i == &e.id));
    }
    if !mpns.is_empty() {
        entries.retain(|e| mpns.iter().any(|m| m.eq_ignore_ascii_case(&e.mpn)));
    }
    if !ids.is_empty() {
        entries.sort_by_key(|e| ids.iter().position(|i| i == &e.id).unwrap_or(usize::MAX));
    }
    if entries.is_empty() {
        eprintln!("hsctl_run: no catalog entries matched");
        std::process::exit(1);
    }
    let mut file = out.as_ref().map(|p| std::fs::File::create(p).unwrap_or_else(|e| panic!("cannot write {p}: {e}")));
    for e in entries {
        let applies = hsctl::applies_rules(&e.mpn, &e.kind, &e.pins);
        let mut line = json!({"id": e.id, "mpn": e.mpn, "kind": e.kind, "pins": e.pins, "applies": applies});
        if applies {
            let Some(path) = cat.path_of(&e) else {
                line["why"] = json!("model file not found");
                line["fitted"] = json!(false);
                emit(&mut file, &line);
                continue;
            };
            let job = EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path, line: e.line, native_only: false, mode: "multi".into() };
            let mut why = String::new();
            match hsctl::fit_entry(&job, &e.pins, timeout, &mut why) {
                Ok(Some(o)) => {
                    let rec = o.record();
                    line["fitted"] = json!(true);
                    line["over_limit"] = json!(o.over_limit);
                    line["err"] = json!(o.err);
                    line["limit"] = json!(o.limit);
                    line["record"] = rec.clone();
                    if live {
                        match hsctl::live_start(rec.get("equiv").unwrap_or(&Value::Null), &e.pins) {
                            Ok(v) => line["live"] = v,
                            Err(m) => line["live"] = json!({"starts": false, "error": m}),
                        }
                    }
                }
                Ok(None) => {
                    line["fitted"] = json!(false);
                    line["why"] = json!(why);
                }
                Err(m) => {
                    line["fitted"] = json!(false);
                    line["why"] = json!(format!("load failed: {m}"));
                }
            }
        }
        emit(&mut file, &line);
    }
}

fn emit(file: &mut Option<std::fs::File>, line: &Value) {
    let s = serde_json::to_string(line).unwrap_or_default();
    println!("{s}");
    if let Some(f) = file.as_mut() {
        let _ = writeln!(f, "{s}");
        let _ = f.flush();
    }
}
