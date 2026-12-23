//! Accurate-only transistor `.model` cards measured and fitted by the `accurate` family of `equiv_multi`, one result
//! line per model (CSV).
//!
//! Usage: `accurate_fit --catalog <catalog dir> (--id <catalog id> | --mpn <name> --kind <kind> | --ids <file>)`
//! `[--mode auto|raw|native] [--timeout N] [--out <csv>] [--records <dir>]`.
//! The ids file is the tab-separated list of the accurate-only entries (kind, mpn, id, ...). It runs the same vendor
//! deck loading and family call as the automatic run's accurate stage (`PinRig`, `try_model_families`; raw text first,
//! then the converted deck). `--records <dir>` writes each fitted model's `model-params` record as `<id>.json`.
//! A run that kills ngspice exits 3 right after writing its line, so the driver can start a fresh process with
//! `--mode native` for that model.

use bs_models::catalog::{default_search_dirs, Catalog};
use bs_models::convert::convert;
use bs_models::deck::closure_full;
use bs_models::equiv::{EquivJob, EquivOut};
use bs_models::equiv_multi::{try_model_families, PinRig};
use bs_models::ng::Mode;
use bs_models::parse::{DefRef, Library};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn load(job: &EquivJob) -> Result<(bs_models::deck::Deck, bs_models::convert::Converted, String, Vec<Mode>), String> {
    let mut lib = Library::with_search(default_search_dirs());
    lib.load_file(&job.path);
    let fid = lib.file_index(&job.path).ok_or_else(|| "cannot read the model file".to_string())?;
    if lib.files[fid].encrypted.is_some() {
        return Err("encrypted".into());
    }
    let def = lib
        .at_line(fid, job.line)
        .or_else(|| lib.find_model(&job.mpn, Some(fid)).map(DefRef::Model))
        .ok_or_else(|| format!("no model at line {}", job.line))?;
    let name = match def {
        DefRef::Model(i) => lib.models[i].name.clone(),
        DefRef::Subckt(i) => lib.subckts[i].name.clone(),
    };
    let raw = closure_full(&mut lib, def);
    if raw.encrypted.is_some() {
        return Err("encrypted".into());
    }
    if let Some((m, _, _)) = raw.missing.first() {
        return Err(format!("`{m}` is used but defined nowhere"));
    }
    let dialect = lib.files[fid].features.dialect().to_string();
    let conv = convert(&lib, &raw, &dialect);
    let mut modes: Vec<Mode> = Vec::new();
    if conv.required().is_none() {
        modes.push(Mode::Ltpsa);
    }
    if conv.unsupported().is_none() {
        modes.push(Mode::Native);
    }
    Ok((raw, conv, name, modes))
}

/// One model's run: the result fields and the fitted record (for `--records`).
struct Run {
    status: String,
    family: String,
    err: f64,
    limit: f64,
    over: bool,
    how: String,
    ms: u64,
    fatal: bool,
    record: Option<serde_json::Value>,
}

impl Run {
    fn missing(how: String, ms: u64, fatal: bool) -> Run {
        Run { status: "missing".into(), family: String::new(), err: 0.0, limit: 0.0, over: false, how, ms, fatal, record: None }
    }
    fn from_out(o: &EquivOut, status: &str, ms: u64) -> Run {
        Run {
            status: status.into(),
            family: o.family.clone(),
            err: o.err,
            limit: o.limit,
            over: o.over_limit,
            how: o.how.clone(),
            ms,
            fatal: false,
            record: o.params.clone(),
        }
    }
}

fn run_one(job: &EquivJob, timeout: u64, how_mode: &str) -> Run {
    let t0 = Instant::now();
    let ms = |t0: &Instant| t0.elapsed().as_millis() as u64;
    let (raw, conv, name, mut modes) = match load(job) {
        Ok(x) => x,
        Err(m) => return Run::missing(format!("load: {m}"), ms(&t0), false),
    };
    if how_mode == "raw" {
        modes.retain(|m| *m == Mode::Ltpsa);
    } else if how_mode == "native" {
        modes = vec![Mode::Native];
    }
    let mut why: Option<String> = None;
    let mut over: Vec<EquivOut> = Vec::new();
    for mode in modes {
        let (d, model) = match mode {
            Mode::Ltpsa => (&raw, name.clone()),
            Mode::Native => (&conv.deck, conv.native_name(&name).to_string()),
        };
        let mut rig = PinRig { deck: d, mode, model, nodes: vec![], timeout: Duration::from_secs(timeout.max(1)), dead: false, params: vec![], gentle: false };
        match try_model_families(job, &mut rig, &[]) {
            Ok(t) => {
                if let Some(o) = t.chosen {
                    return Run::from_out(&o, "fit", ms(&t0));
                }
                over.extend(t.over);
                if let Some(w) = t.why {
                    why = Some(w);
                }
            }
            Err(f) => {
                why = Some(format!("bench: {}", f.message.chars().take(300).collect::<String>()));
                if rig.dead || f.fatal {
                    // a later deck killed ngspice: keep an over-limit candidate an earlier deck produced
                    if over.is_empty() {
                        return Run::missing(why.unwrap_or_default(), ms(&t0), true);
                    }
                    break;
                }
            }
        }
    }
    if let Some(o) = over.into_iter().min_by(|a, b| (a.err / a.limit.max(1e-12)).partial_cmp(&(b.err / b.limit.max(1e-12))).unwrap_or(std::cmp::Ordering::Equal)) {
        return Run::from_out(&o, "over-limit", ms(&t0));
    }
    Run::missing(why.unwrap_or_else(|| "no family fitted it".into()), ms(&t0), false)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let catalog = arg(&args, "--catalog").unwrap_or_else(|| "ui/public/catalog".into());
    let out = arg(&args, "--out");
    let records = arg(&args, "--records");
    let kind_filter: Vec<String> = arg(&args, "--kinds").map(|s| s.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_else(|| vec!["nmos".into(), "pmos".into(), "npn".into(), "pnp".into()]);
    let timeout: u64 = arg(&args, "--timeout").and_then(|s| s.parse().ok()).unwrap_or(30);
    let how_mode = arg(&args, "--mode").unwrap_or_else(|| "auto".into());
    let cat = match Catalog::open(std::path::Path::new(&catalog)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("catalog: {e}");
            std::process::exit(2);
        }
    };
    let mut by_id: HashMap<String, (bs_models::catalog::Entry, PathBuf)> = HashMap::new();
    for kind in &kind_filter {
        match cat.entries(kind) {
            Ok(v) => {
                for e in v {
                    if let Some(p) = cat.path_of(&e) {
                        by_id.insert(e.id.clone(), (e, p));
                    }
                }
            }
            Err(e) => eprintln!("kind {kind}: {e}"),
        }
    }
    // the models to run: --id, --mpn/--kind, --ids file, or every entry of the kinds
    let mut todo: Vec<(bs_models::catalog::Entry, PathBuf)> = Vec::new();
    if let Some(id) = arg(&args, "--id") {
        match by_id.get(&id) {
            Some(x) => todo.push(x.clone()),
            None => {
                eprintln!("id not in the catalog: {id}");
                std::process::exit(2);
            }
        }
    } else if let Some(mpn) = arg(&args, "--mpn") {
        let kind = arg(&args, "--kind").unwrap_or_else(|| "nmos".into());
        match cat.entries(&kind) {
            Ok(v) => {
                for e in v {
                    if e.mpn.eq_ignore_ascii_case(&mpn) {
                        if let Some(p) = cat.path_of(&e) {
                            todo.push((e, p));
                        }
                    }
                }
            }
            Err(e) => eprintln!("kind {kind}: {e}"),
        }
    } else if let Some(ids) = arg(&args, "--ids") {
        for line in std::fs::read_to_string(&ids).unwrap_or_default().lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let id = line.split('\t').nth(2).unwrap_or("").trim().to_string();
            if let Some(x) = by_id.get(&id) {
                todo.push(x.clone());
            } else {
                eprintln!("not in the catalog ({kind_filter:?}): {line}");
            }
        }
    } else {
        for (e, p) in by_id.values() {
            todo.push((e.clone(), p.clone()));
        }
        todo.sort_by(|a, b| a.0.kind.cmp(&b.0.kind).then_with(|| a.0.id.cmp(&b.0.id)));
    }
    if let Some(dir) = records.as_ref() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut f: Option<std::fs::File> = out.as_ref().and_then(|p| std::fs::File::create(p).ok());
    let mut emit = |s: &str| {
        println!("{s}");
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    };
    emit("id\tmpn\tkind\tstatus\tfamily\terr\tlimit\tover_limit\tms\thow");
    let mut n_fit = 0;
    let mut n_over = 0;
    let mut n_miss = 0;
    let mut by_kind: HashMap<String, (usize, usize, usize)> = HashMap::new();
    for (e, path) in &todo {
        let job = EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path: path.clone(), line: e.line, native_only: false, mode: "accurate".into() };
        let r = run_one(&job, timeout, &how_mode);
        if let (Some(dir), Some(rec)) = (records.as_ref(), r.record.as_ref()) {
            let _ = std::fs::write(std::path::Path::new(dir).join(format!("{}.json", e.id)), serde_json::to_string_pretty(rec).unwrap_or_default());
        }
        let q = r.how.replace('"', "'").replace('\n', " ");
        emit(&format!("{}\t{}\t{}\t{}\t{}\t{:.4}\t{:.4}\t{}\t{}\t\"{}\"", e.id, e.mpn, e.kind, r.status, r.family, r.err, r.limit, r.over, r.ms, q));
        if r.fatal {
            std::process::exit(3);
        }
        match r.status.as_str() {
            "fit" => n_fit += 1,
            "over-limit" => n_over += 1,
            _ => n_miss += 1,
        }
        let k = by_kind.entry(e.kind.clone()).or_default();
        match r.status.as_str() {
            "fit" => k.0 += 1,
            "over-limit" => k.1 += 1,
            _ => k.2 += 1,
        }
    }
    emit(&format!("# total {}: fit {} over-limit {} missing {}", todo.len(), n_fit, n_over, n_miss));
    let mut ks: Vec<&String> = by_kind.keys().collect();
    ks.sort();
    for k in ks {
        let (a, b, c) = by_kind[k];
        emit(&format!("# {k}: fit {a} over-limit {b} missing {c}"));
    }
}
