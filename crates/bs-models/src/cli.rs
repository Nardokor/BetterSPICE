//! `bspice models ...` (wired in crates/bs-cli/src/models_cmd.rs).

use crate::catalog::{default_search_dirs, Catalog, Entry};
use crate::pool::{self, PoolOpts};
use crate::validate::Job;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const USAGE: &str = "bspice models: vendor SPICE model pipeline (docs/MODELS.md)

  bspice models validate [--kind diode,npn|all] [--limit N] [--jobs 4] [--force] [--retry-broken]
                         [--mpn NAME] [--catalog ui/public/catalog] [--timeout 60]
                         [--models-only] [--progress FILE] [--ids FILE] [--changed] [--stamp-fp]
        run the device-class benches in ngspice (parallel, resumable), write
        ui/public/catalog/model-status/<kind>[-n].json and model-params/<kind>[-n].json;
        --models-only skips subcircuits; --progress FILE lists finished ids so an
        interrupted --force run resumes where it stopped. Every stored result carries `fp` (a fingerprint of the
        model's file text and of the files it includes) and `bv` (the bench code version, BENCH_VERSION in
        crates/bs-models/src/cli.rs: bump it when a bench or the converter changes a verdict); --changed runs only
        the entries with no result, a different fp, or an older bv; --stamp-fp writes fp / bv on the stored results
        that have none, without running anything (use it once, on a catalog whose results are known to be current)
  bspice models check [--kind K|all] [--jobs N] [--out report.json] [--show 5]
        every catalog entry resolves: file, definition at its line, type, include closure,
        pins, encrypted flag. Counts per class, source folder and vendor/dialect bucket
  bspice models smoke [--kind K|all] [--n 20] [--jobs 8] [--mpn X|--only X] [--out smoke.json] [--timeout 60]
        place sampled validated models like the library does and run each in a small working circuit
        through the accurate path (vendor model in ngspice, .op), checking the operating point
  bspice models reshard                   file model-status / model-params records under the catalog's
                                          current kinds, drop records of ids no longer in the catalog
  bspice models info <id|part number> [--kind K] [--lines]
        the key figures of a model (op-amp: gain-bandwidth, slew rate... and MOSFET: Rds(on)...) from the stored bench
        results, the fit and the datasheet table, each marked bench / fit / card / datasheet (docs/MODELS.md)
  bspice models measure <catalog id> [--timeout 60] [--cache DIR]
        run the bench on one model now (a worker process, as validate) and print the results. Kept in --cache
  bspice models stats [--kind K]          counts per kind and status from the shards
  bspice models live-cover [--json FILE] [--kind K|all] [--catalog DIR]
        the live-view class of every catalog model (exact, approx, equivalent, functional, placeholder, none,
        encrypted, accurate-only, non-part), counts per class and kind, the stored error against the vendor model
        and how many are over their limit, what the engine's auto_equiv maps from the pins and part number, the
        encrypted models that run live on a built stand-in (the encrypted live column; encrypted means
        encrypted without a stand-in), and the non-placeable entries listed in <catalog>/non-parts.json (class
        non-part, never live). --json FILE writes the report (compact JSON, one record per catalog model). A
        placeholder (N-port loading model) is never counted as live.
  bspice models generic [--all] [--out DIR] [--jobs N] [--resume] [--kind K|all] [--limit N] [--ids FILE]
                        [--mpn NAME] [--catalog DIR] [--timeout SECS] [--job-timeout SECS] [--min-free-gb N]
                        [--progress FILE] [--force]
        one automatic live-view run: every model through the device-class params benches, the two-terminal
        equivalents and the multi-pin families in order. Per model: measure the vendor model, fit, measure the
        error, try the next template when the fit is over its limit, keep the best and flag it (`over_limit`); a
        crash, hang or job no worker took is retried with longer limits and the repair rules. One line per model is
        streamed to stdout and appended to <out>/records.jsonl; --resume continues after a kill and reruns only new
        or changed ids (content hash per record); new jobs are not started while the machine has under 6 GB free
        RAM (--min-free-gb). --all selects every catalog entry, else only entries with no live record yet. Writes
        <out>/records.json and _stats.json (default <catalog>/model-generic)
  bspice models caps --ids FILE --out DIR [--catalog DIR] [--jobs 2] [--resume] [--job-timeout 120]
  bspice models caps --merge DIR --catalog COPY | --undo --catalog COPY
        capacitances of the MOSFETs with a fitted model-params record: measures Ciss, Coss, Crss, the gate resistance
        and the gate charge of the vendor model, fits the live part, measures it on the same benches. One line per
        part in <out>/records.jsonl. --merge adds the results to the model-params of COPY, --undo takes them out.
  bspice models equiv [--kind K|all] [--family two|multi] [--ids FILE] [--mpn NAME] [--limit N] [--jobs 8] [--force]
                      [--timeout 120] [--catalog DIR] [--out DIR] [--merge DIR]
        live-view equivalents of the two-terminal vendor subcircuits: measure each in ngspice (AC impedance sweep,
        DC I-V sweep) and fit one engine part (cap with ESR / ESL, ind with DCR / Cp / Rp, res, diode). Writes
        <out>/<kind>[-n].json (default <catalog>/model-equiv), _rejected.json and _stats.json. Resumable.
        --family multi: the multi-pin parts (a network of diodes / R / C / L is translated element for element).
        --merge DIR: put the results of a run in DIR (a staging --out) into <out>, replacing the same ids; runs nothing.
        --family multi: the subcircuits of 3 or more pins instead: power MOSFETs (an engine nmos / pmos fitted to
        Id(Vgs), Id(Vds), Ciss / Crss / Coss and the body diode), 1- and 2-input logic gates (engine not / and / or /
        nand / nor / xor, truth table checked), and a generic loading model for the rest (supply current, inputs)
  bspice models parse <file>              models, subcircuits and diags of a library file (JSON)
  bspice models import <file|folder|zip>... [--model NAME] [--name MPN] [--out FILE|DIR]
                       [--place CIRCUIT.bsc] [--at X,Y] [--id REF] [--save] [--replace] [--quiet]
        a maker's model file (and its .asy symbol) as one ready .bspart: sort the pile, classify
        the model, read the card values after parameter substitution, convert the symbol, print
        the part as JSON. Writes only where --out / --save / --place say (docs/MODELS.md)
  bspice models convert <file> <name>     ngspice-native deck of one model + rules + diags
  bspice models ngrun <deck.cir> [ltpsa]  run a deck (title line first) in ngspice, native mode unless
                                          `ltpsa`. Prints the vectors or ngspice's error (bisecting crashes)
  bspice models show <mpn|id> [--kind K]  status and live-view params of a catalog model
  bspice models worker                    (internal) validation worker on stdin/stdout";

fn opt<'a>(opts: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    opts.iter().rev().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.as_str())
}

fn flag(opts: &[(String, String)], flags: &[String], name: &str) -> bool {
    flags.iter().any(|f| f == name) || opts.iter().any(|(k, v)| k == name && (v == "1" || v == "true" || v.is_empty()))
}

/// Entry point. `pos` excludes "models"; returns the process exit code.
pub fn run(pos: &[String], opts: &[(String, String)], flags: &[String]) -> i32 {
    let Some(cmd) = pos.first() else {
        println!("{USAGE}");
        return 2;
    };
    // `bspice models validate --help` used to start a real validation of the catalog in place
    if flags.iter().any(|f| f == "help" || f == "h") {
        println!("{USAGE}");
        return 0;
    }
    match cmd.as_str() {
        "worker" => pool::worker_main(default_search_dirs()),
        "validate" => validate(opts, flags),
        "stats" => stats(opts),
        "live-cover" => crate::live_cover::cmd(opts, flags),
        "check" => check_cmd(opts),
        "generic" => crate::generic::cmd(opts, flags),
        "generic-worker" => crate::generic::worker_main(),
        "equiv" => crate::equiv::cmd(opts, flags),
        "equiv-worker" => crate::equiv::worker_cmd(),
        "caps" => crate::equiv_multi::caps::cmd(opts, flags),
        "caps-worker" => crate::equiv_multi::caps::worker_main(),
        "reshard" => reshard(opts),
        "smoke" => smoke_cmd(opts),
        "smoke-one" => match pos.get(1) {
            Some(f) => crate::smoke::smoke_one(Path::new(f)),
            None => 2,
        },
        "parse" => parse_cmd(pos),
        "ngrun" => ngrun_cmd(pos),
        "convstat" => convstat_cmd(opts),
        "convert" => convert_cmd(pos),
        "show" => show(pos, opts),
        "info" => info_cmd(pos, opts, flags),
        "measure" => measure_cmd(pos, opts),
        "help" | "--help" => {
            println!("{USAGE}");
            0
        }
        other => {
            eprintln!("bspice models: unknown subcommand `{other}`.\n{USAGE}");
            2
        }
    }
}

fn catalog(opts: &[(String, String)]) -> Result<Catalog, String> {
    let dir = match opt(opts, &["catalog"]) {
        Some(d) => PathBuf::from(d),
        None => Catalog::find_default().ok_or("No ui/public/catalog/categories.json above the working directory. Pass --catalog <dir>.")?,
    };
    Catalog::open(&dir)
}

fn kinds(cat: &Catalog, opts: &[(String, String)]) -> Vec<String> {
    match opt(opts, &["kind", "k"]) {
        None | Some("all") => {
            // discretes first, then ICs, then the rest
            let order = ["diode", "zener", "schottky", "led", "npn", "pnp", "jfet", "nmos", "pmos", "opamp", "comparator", "reference", "regulator", "timer", "logic", "other"];
            let mut v: Vec<String> = order.iter().filter(|k| cat.files.contains_key(**k)).map(|s| s.to_string()).collect();
            for k in cat.kinds() {
                if !v.contains(&k) {
                    v.push(k);
                }
            }
            v
        }
        Some(k) => k.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
    }
}

fn job_of(cat: &Catalog, e: &Entry) -> Option<Job> {
    Some(Job { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), ty: e.ty.clone(), path: cat.path_of(e)?, line: e.line, pins: e.pins.clone(), raw_failed: None, relax: 0, skip: vec![] })
}

fn validate(opts: &[(String, String)], flags: &[String]) -> i32 {
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models validate: {e}");
            return 1;
        }
    };
    let status_dir = cat.dir.join("model-status");
    let params_dir = cat.dir.join("model-params");
    let (limit, workers, timeout) = match (num_opt(opts, &["limit", "n"], usize::MAX), num_opt(opts, &["jobs", "j"], 4usize), num_opt(opts, &["timeout"], 150u64)) {
        (Ok(a), Ok(b), Ok(c)) => (a, b, c),
        (a, b, c) => {
            eprintln!("bspice models validate: {}", [a.err(), b.err(), c.err()].into_iter().flatten().collect::<Vec<_>>().join("; "));
            return 2;
        }
    };
    let force = flag(opts, flags, "force");
    let retry = flag(opts, flags, "retry-broken");
    let mpn = opt(opts, &["mpn"]).map(|s| s.to_ascii_lowercase());
    // --ids FILE: rerun exactly these catalog ids (one per line), e.g. the entries a resolver fix made complete
    let only_ids: Option<std::collections::HashSet<String>> = opt(opts, &["ids"]).map(|f| std::fs::read_to_string(f).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect());
    let models_only = flag(opts, flags, "models-only");
    let changed = flag(opts, flags, "changed");
    let stamp_fp = flag(opts, flags, "stamp-fp");
    // Cadence-encrypted entries run through PSpice (crate::pspice_validate) when it is installed; --retry-encrypted
    // also reruns stored `encrypted` results that did not go through PSpice yet, --pspice-jobs N (default 2) PSpice
    // processes, --pspice-only skips the ngspice pool (only stored-encrypted entries are run)
    let retry_enc = flag(opts, flags, "retry-encrypted");
    let pspice_only = flag(opts, flags, "pspice-only");
    // PSpice runs one simulation per Windows session (a second pspice.exe hands its file over and exits): 1 process
    let pspice_jobs: usize = opt(opts, &["pspice-jobs"]).and_then(|s| s.parse().ok()).unwrap_or(1);
    let pspice_chunk: usize = opt(opts, &["pspice-chunk"]).and_then(|s| s.parse().ok()).unwrap_or(40);
    // --pspice-quick: operating point only (runs or not), no class benches / fits: a fast first pass
    let pspice_quick = flag(opts, flags, "pspice-quick");
    // --pspice-upgrade: rerun entries a quick pass left at "operating point" with the full class benches (fits)
    let pspice_upgrade = flag(opts, flags, "pspice-upgrade");
    let progress = opt(opts, &["progress"]).map(std::path::PathBuf::from);
    let done: std::collections::HashSet<String> = progress.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| t.lines().map(|l| l.trim().to_string()).collect()).unwrap_or_default();
    let mut progress_out = progress.as_ref().and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("bspice models validate: cannot find the bspice executable: {e}");
            return 1;
        }
    };
    let mut grand: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for kind in kinds(&cat, opts) {
        let entries = match cat.entries(&kind) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("bspice models validate: {e}");
                return 1;
            }
        };
        // existing results are always kept; --force reruns the selected models
        // a shard that cannot be read stops the run: the write at its end removes the old shards, so its records would be lost
        let (mut status, mut params) = match pool::try_load_shards(&status_dir, &kind).and_then(|s| Ok((s, pool::try_load_shards(&params_dir, &kind)?))) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("bspice models validate: {e}.");
                return 1;
            }
        };
        let mut fps: BTreeMap<String, String> = BTreeMap::new();
        {
            let mut cache = FpCache::default();
            for e in &entries {
                if let Some(p) = cat.path_of(e) {
                    fps.insert(e.id.clone(), cache.fingerprint(&p, e.line, &e.ty));
                }
            }
        }
        if stamp_fp {
            let mut n = 0usize;
            for (id, v) in status.iter_mut() {
                if let (Some(fp), Some(m)) = (fps.get(id), v.as_object_mut()) {
                    if !m.contains_key("fp") {
                        m.insert("fp".into(), json!(fp));
                        m.insert("bv".into(), json!(BENCH_VERSION));
                        n += 1;
                    }
                }
            }
            eprintln!("models validate {kind}: stamped fp / bv on {n} stored results");
            if let Err(e) = write_all(&status_dir, &params_dir, &kind, &status, &params) {
                eprintln!("bspice models validate: cannot write shards for {kind}: {e}");
                return 1;
            }
            continue;
        }
        let mut jobs: Vec<Job> = entries
            .iter()
            .filter(|e| mpn.as_ref().map(|m| e.mpn.to_ascii_lowercase() == *m || e.id == *m).unwrap_or(true))
            .filter(|e| only_ids.as_ref().map(|s| s.contains(&e.id)).unwrap_or(true))
            .filter(|e| match status.get(&e.id) {
                _ if force || only_ids.is_some() => true,
                None => !pspice_only,
                Some(v) if changed && is_stale(v, fps.get(&e.id)) => !pspice_only,
                Some(v) => {
                    let s = v.get("s").and_then(|s| s.as_str());
                    // a PSpice failure is Cadence-encrypted: ngspice fixes cannot change it, only --retry-encrypted reruns it
                    let in_pspice = v.get("sim").and_then(|x| x.as_str()) == Some("pspice");
                    (retry && s == Some("broken") && !pspice_only && !in_pspice) || (retry_enc && ((s == Some("encrypted") && v.get("sim").is_none()) || (s == Some("broken") && v.get("sim").and_then(|x| x.as_str()) == Some("pspice"))))
                        || (pspice_upgrade && v.get("sim").and_then(|x| x.as_str()) == Some("pspice") && v.get("reason").and_then(|r| r.as_str()).is_some_and(|r| r.contains("(operating point, every pin")))
                }
            })
            .filter(|e| !done.contains(&e.id))
            .filter_map(|e| job_of(&cat, e))
            .filter(|j| !models_only || j.ty.starts_with("model"))
            .collect();
        jobs.sort_by(|a, b| (a.path.as_os_str(), a.line).cmp(&(b.path.as_os_str(), b.line)));
        if jobs.len() > limit {
            // spread the sample over the whole catalog (not just the first files)
            let step = jobs.len() as f64 / limit as f64;
            jobs = (0..limit).map(|i| jobs[(i as f64 * step) as usize].clone()).collect();
        }
        // stored-encrypted entries go to PSpice directly; the pool's encrypted outcomes join them after the pool
        let mut enc_jobs: Vec<Job> = vec![];
        if retry_enc || pspice_only || pspice_upgrade {
            let (a, b): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(|j| status.get(&j.id).is_some_and(|v| v.get("s").and_then(|s| s.as_str()) == Some("encrypted") || v.get("sim").and_then(|s| s.as_str()) == Some("pspice")));
            enc_jobs = a;
            jobs = b;
        }
        let n = jobs.len();
        eprintln!("models validate {kind}: {n} to run ({} already stored), {workers} workers; {} encrypted for PSpice", status.len(), enc_jobs.len());
        if n == 0 && enc_jobs.is_empty() {
            let c = counts(&status);
            grand.insert(kind.clone(), c);
            continue;
        }
        let t0 = Instant::now();
        let mut last_write = Instant::now();
        let po = PoolOpts { workers, job_timeout: Duration::from_secs(timeout), program: exe.clone(), args: vec!["models".into(), "worker".into()], recycle: 400 };
        let kind2 = kind.clone();
        let mut pending: Vec<String> = vec![];
        let by_id: std::collections::HashMap<String, Job> = jobs.iter().map(|j| (j.id.clone(), j.clone())).collect();
        let mut pool_enc: Vec<Job> = vec![];
        if n > 0 {
        pool::run(jobs, po, |o, i, total| {
            if o.status == "encrypted" {
                if let Some(j) = by_id.get(&o.id) {
                    pool_enc.push(j.clone());
                }
            }
            // the PSpice phase decides an encrypted model PSpice judged before, and a job no worker ran says nothing
            // about the model: either way the verdict stored before stays
            if pool::keeps_stored(status.get(&o.id), &o) {
                return;
            }
            match pool::params_record(&o) {
                Some(p) => {
                    params.insert(o.id.clone(), p);
                }
                None => {
                    params.remove(&o.id);
                }
            }
            status.insert(o.id.clone(), stamped(pool::status_record(&o), &fps, &o.id));
            pending.push(o.id.clone());
            if i % 200 == 0 || i == total {
                let el = t0.elapsed().as_secs_f64();
                eprintln!("  {kind2}: {i}/{total} ({:.1}/s, eta {:.0} s)", i as f64 / el, (total - i) as f64 / (i as f64 / el).max(1e-9));
            }
            if last_write.elapsed() > Duration::from_secs(60) {
                if write_all(&status_dir, &params_dir, &kind2, &status, &params).is_ok() {
                    flush_progress(&mut progress_out, &mut pending);
                }
                last_write = Instant::now();
            }
        });
        }
        enc_jobs.extend(pool_enc);
        if !enc_jobs.is_empty() {
            let total = enc_jobs.len();
            eprintln!("models validate {kind}: {total} Cadence-encrypted entries through PSpice ({pspice_jobs} processes)");
            let mut i = 0usize;
            let tp = Instant::now();
            let mut last_write = Instant::now();
            crate::pspice_validate::validate_jobs(enc_jobs, pspice_jobs, pspice_chunk, pspice_quick, |o| {
                i += 1;
                // PSpice did not run (busy, missing, hung on a prompt): keep a verdict PSpice gave before instead of
                // replacing it with "not run" (a hung PSpice turned 337 stored regulator verdicts into not-run)
                let ran_before = status.get(&o.id).is_some_and(|v| v.get("sim").and_then(|x| x.as_str()) == Some("pspice"));
                if o.status == "encrypted" && ran_before {
                    return;
                }
                match pool::params_record(&o) {
                    Some(p) => {
                        params.insert(o.id.clone(), p);
                    }
                    None => {
                        params.remove(&o.id);
                    }
                }
                status.insert(o.id.clone(), stamped(pool::status_record(&o), &fps, &o.id));
                pending.push(o.id.clone());
                if i % 50 == 0 || i == total {
                    let el = tp.elapsed().as_secs_f64();
                    eprintln!("  {kind}/pspice: {i}/{total} ({:.2}/s, eta {:.0} s)", i as f64 / el, (total - i) as f64 / (i as f64 / el).max(1e-9));
                }
                if last_write.elapsed() > Duration::from_secs(120) {
                    if write_all(&status_dir, &params_dir, &kind, &status, &params).is_ok() {
                        flush_progress(&mut progress_out, &mut pending);
                    }
                    last_write = Instant::now();
                }
            });
        }
        if let Err(e) = write_all(&status_dir, &params_dir, &kind, &status, &params) {
            eprintln!("bspice models validate: cannot write shards for {kind}: {e}");
            return 1;
        }
        flush_progress(&mut progress_out, &mut pending);
        let c = counts(&status);
        eprintln!("models validate {kind}: done in {:.0} s: {}", t0.elapsed().as_secs_f64(), fmt_counts(&c));
        grand.insert(kind, c);
    }
    let _ = write_index(&status_dir);
    println!("{}", serde_json::to_string_pretty(&grand).unwrap_or_default());
    0
}

/// Version of the bench code as far as verdicts go. Bump it whenever a bench, the converter or the resolver changes
/// what a stored result would say: `validate --changed` then reruns everything stored under an older version.
pub const BENCH_VERSION: u32 = 1;

/// Fingerprints of model text: FNV-1a 64 over the model's file and, one level down, the files its `.include` /
/// `.lib` cards name, plus the entry's line and type (the same file can hold many models; an edit to the file
/// re-benches all of them, which is the safe side).
#[derive(Default)]
struct FpCache {
    files: std::collections::HashMap<PathBuf, u64>,
}

fn fnv(mut h: u64, b: &[u8]) -> u64 {
    for x in b {
        h = (h ^ *x as u64).wrapping_mul(0x100000001b3);
    }
    h
}

impl FpCache {
    fn file_hash(&mut self, p: &Path) -> u64 {
        if let Some(h) = self.files.get(p) {
            return *h;
        }
        let bytes = std::fs::read(p).unwrap_or_default();
        let mut h = fnv(0xcbf29ce484222325, &bytes);
        let dir = p.parent().unwrap_or(Path::new("."));
        for l in String::from_utf8_lossy(&bytes).lines() {
            let t = l.trim_start().to_ascii_lowercase();
            if t.starts_with(".inc") || t.starts_with(".lib") {
                let arg = l.trim_start().split_whitespace().nth(1).unwrap_or("").trim_matches(|c| c == '"' || c == '\'');
                let ip = dir.join(arg);
                if !arg.is_empty() && ip.is_file() && ip != p {
                    h = fnv(h, &std::fs::read(&ip).unwrap_or_default());
                }
            }
        }
        self.files.insert(p.to_path_buf(), h);
        h
    }

    fn fingerprint(&mut self, p: &Path, line: usize, ty: &str) -> String {
        let h = self.file_hash(p);
        format!("{:016x}", fnv(fnv(h, &line.to_le_bytes()), ty.as_bytes()))
    }
}

/// A stored result is stale when it has no fingerprint, a different one, or an older bench version.
fn is_stale(rec: &Value, fp: Option<&String>) -> bool {
    let bv = rec.get("bv").and_then(|v| v.as_u64()).unwrap_or(0);
    bv < BENCH_VERSION as u64 || fp.is_some_and(|f| rec.get("fp").and_then(|v| v.as_str()) != Some(f.as_str()))
}

fn stamped(mut rec: Value, fps: &BTreeMap<String, String>, id: &str) -> Value {
    if let (Some(fp), Some(m)) = (fps.get(id), rec.as_object_mut()) {
        m.insert("fp".into(), json!(fp));
        m.insert("bv".into(), json!(BENCH_VERSION));
    }
    rec
}

/// Record ids whose results are on disk (written shards) in the --progress file.
fn flush_progress(f: &mut Option<std::fs::File>, pending: &mut Vec<String>) {
    if let Some(f) = f.as_mut() {
        use std::io::Write;
        let _ = f.write_all(pending.iter().map(|i| format!("{i}
")).collect::<String>().as_bytes());
        let _ = f.flush();
    }
    pending.clear();
}

fn load_params(dir: &Path, kind: &str) -> BTreeMap<String, Value> {
    // sharded like model-status once a kind passes the shard size
    pool::load_shards(dir, kind)
}

pub fn counts(status: &BTreeMap<String, Value>) -> BTreeMap<String, usize> {
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    for v in status.values() {
        let s = v.get("s").and_then(|s| s.as_str()).unwrap_or("?").to_string();
        *c.entry(s).or_insert(0) += 1;
        if let Some(cl) = v.get("class").and_then(|s| s.as_str()) {
            *c.entry(format!("class:{cl}")).or_insert(0) += 1;
        }
        if v.get("sim").and_then(|s| s.as_str()) == Some("pspice") {
            *c.entry("sim:pspice".into()).or_insert(0) += 1;
        }
        if let Some(e) = v.get("engine").filter(|e| e.is_object()) {
            let k = if e.get("pass").and_then(|p| p.as_bool()).unwrap_or(false) { "engine:pass" } else { "engine:fail" };
            *c.entry(k.into()).or_insert(0) += 1;
            if v.get("class").and_then(|s| s.as_str()) == Some("exact") {
                let k = if e.get("pass").and_then(|p| p.as_bool()).unwrap_or(false) { "exact:pass" } else { "exact:fail" };
                *c.entry(k.into()).or_insert(0) += 1;
            }
        }
        if v.get("fit_err").is_some() {
            *c.entry("fit".into()).or_insert(0) += 1;
        }
    }
    c.insert("total".into(), status.len());
    c
}

fn fmt_counts(c: &BTreeMap<String, usize>) -> String {
    c.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
}

fn write_all(sd: &Path, pd: &Path, kind: &str, status: &BTreeMap<String, Value>, params: &BTreeMap<String, Value>) -> std::io::Result<()> {
    let now = now_utc();
    let mut h = Map::new();
    h.insert("kind".into(), json!(kind));
    h.insert("generated".into(), json!(now));
    h.insert("counts".into(), json!(counts(status)));
    h.insert("about".into(), json!("Validation status per catalog model id (bspice models validate). s: works | converted | encrypted | broken. See docs/MODELS.md."));
    pool::write_shards(sd, kind, status, h)?;
    std::fs::create_dir_all(pd)?;
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    for v in params.values() {
        *classes.entry(v.get("class").and_then(|c| c.as_str()).unwrap_or("?").to_string()).or_insert(0) += 1;
    }
    let mut h = Map::new();
    h.insert("kind".into(), json!(kind));
    h.insert("generated".into(), json!(now));
    h.insert("classes".into(), json!(classes));
    h.insert("about".into(), json!("Live-view parameters per catalog model id: engine type/variant/params (numeric only), class exact | approx | accurate-only. See docs/MODELS.md."));
    pool::write_shards(pd, kind, params, h)?;
    Ok(())
}

fn write_index(sd: &Path) -> std::io::Result<()> {
    let mut kinds = Map::new();
    if let Ok(rd) = std::fs::read_dir(sd) {
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".json") && n != "index.json").collect();
        names.sort();
        for n in names {
            let Ok(t) = std::fs::read_to_string(sd.join(&n)) else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            let k = v.get("kind").and_then(|k| k.as_str()).unwrap_or("").to_string();
            let e = kinds.entry(k).or_insert_with(|| json!({ "files": [], "counts": v.get("counts").cloned().unwrap_or(Value::Null) }));
            e["files"].as_array_mut().unwrap().push(json!(n));
        }
    }
    std::fs::write(sd.join("index.json"), serde_json::to_string_pretty(&json!({ "generated": now_utc(), "kinds": kinds })).unwrap_or_default())
}

/// Every record of every shard in `dir` (model-status or model-params), whatever kind it was filed under.
/// Err names a shard that cannot be read: rewriting without it would drop that whole kind.
fn load_all_records(dir: &Path) -> Result<(BTreeMap<String, (String, Value)>, u64), String> {
    let mut out = BTreeMap::new();
    let mut bytes = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !n.ends_with(".json") || n == "index.json" {
                continue;
            }
            bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            let v = std::fs::read_to_string(e.path()).map_err(|x| x.to_string()).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|x| x.to_string()));
            let v = v.map_err(|x| format!("{} is unreadable ({x}). Restore it before resharding", e.path().display()))?;
            let kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("").to_string();
            if let Some(m) = v.get("models").and_then(|m| m.as_object()) {
                for (k, x) in m {
                    out.insert(k.clone(), (kind.clone(), x.clone()));
                }
            }
        }
    }
    Ok((out, bytes))
}

fn dir_json_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".json")).map(|e| e.metadata().map(|m| m.len()).unwrap_or(0)).sum()).unwrap_or(0)
}

/// `bspice models reshard`: file every model-status / model-params record under the kind its catalog entry has now
/// (a catalog rebuild can move an entry, e.g. a 4-pin "op-amp" building block to `other`) and drop records of ids that
/// are no longer in the catalog (deduplicated or removed definitions), so nothing is lost or downloaded for nothing.
/// An entry whose kind changed loses its records: it was benched as the old kind (an op-amp benched as a regulator
/// has no op-amp fit), so `bspice models validate` runs it again as the new kind.
fn reshard(opts: &[(String, String)]) -> i32 {
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models reshard: {e}");
            return 1;
        }
    };
    let sd = cat.dir.join("model-status");
    let pd = cat.dir.join("model-params");
    let ((status, sb), (params, pb)) = match load_all_records(&sd).and_then(|s| Ok((s, load_all_records(&pd)?))) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("bspice models reshard: {e}");
            return 1;
        }
    };
    let mut kept = (0usize, 0usize);
    let mut rebench = 0usize;
    let mut sanitized = 0usize;
    let mut kinds_now = std::collections::BTreeSet::new();
    let mut ids_seen = std::collections::HashSet::new();
    let mut by_kind: BTreeMap<String, (BTreeMap<String, Value>, BTreeMap<String, Value>)> = BTreeMap::new();
    for k in cat.kinds() {
        let es = match cat.entries(&k) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("bspice models reshard: {e}");
                return 1;
            }
        };
        kinds_now.insert(k.clone());
        let slot = by_kind.entry(k.clone()).or_default();
        for e in es {
            ids_seen.insert(e.id.clone());
            if let Some((old, s)) = status.get(&e.id) {
                if *old != k {
                    rebench += 1;
                    continue;
                }
                slot.0.insert(e.id.clone(), s.clone());
                kept.0 += 1;
            }
            if let Some((_, p)) = params.get(&e.id) {
                let mut p = p.clone();
                if pool::sanitize_fit(&mut p) {
                    sanitized += 1;
                }
                slot.1.insert(e.id.clone(), p);
                kept.1 += 1;
            }
        }
    }
    // remove shards of kinds the catalog no longer has, then write every kind
    for dir in [&sd, &pd] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                let stem = n.trim_end_matches(".json");
                let base = stem.rsplit_once('-').filter(|(_, d)| d.chars().all(|c| c.is_ascii_digit())).map(|(b, _)| b).unwrap_or(stem);
                if n.ends_with(".json") && n != "index.json" && !kinds_now.contains(base) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    for (k, (s, p)) in &by_kind {
        if let Err(e) = write_all(&sd, &pd, k, s, p) {
            eprintln!("bspice models reshard: cannot write {k}: {e}");
            return 1;
        }
    }
    let _ = write_index(&sd);
    let missing = ids_seen.iter().filter(|i| !status.contains_key(*i)).count() + rebench;
    println!(
        "models reshard: status {} -> {} records ({} dropped, {:.1} -> {:.1} MB), params {} -> {} ({:.1} -> {:.1} MB); {missing} catalog entries ({rebench} that changed kind) have no status yet (run `bspice models validate`); {sanitized} fits sanitised",
        status.len(), kept.0, status.len() - kept.0, sb as f64 / 1e6, dir_json_bytes(&sd) as f64 / 1e6, params.len(), kept.1, pb as f64 / 1e6, dir_json_bytes(&pd) as f64 / 1e6
    );
    0
}

fn smoke_cmd(opts: &[(String, String)]) -> i32 {
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models smoke: {e}");
            return 1;
        }
    };
    let (per, jobs, timeout) = match (num_opt(opts, &["limit", "n"], 20usize), num_opt(opts, &["jobs", "j"], 8usize), num_opt(opts, &["timeout"], 60u64)) {
        (Ok(a), Ok(b), Ok(c)) => (a, b, Duration::from_secs(c)),
        (a, b, c) => {
            eprintln!("bspice models smoke: {}", [a.err(), b.err(), c.err()].into_iter().flatten().collect::<Vec<_>>().join("; "));
            return 2;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("bspice models smoke: cannot find the bspice executable: {e}");
            return 1;
        }
    };
    let ks = kinds(&cat, opts);
    let t0 = Instant::now();
    let rs = crate::smoke::smoke(&cat, &ks, per, jobs, timeout, &exe, opt(opts, &["mpn", "only"]));
    if rs.is_empty() {
        // D21: nothing sampled is not a pass. The installed Model library's catalog has no model-status (the bench
        // results that say which models validated), so there is nothing to pick from it
        let st = cat.dir.join("model-status");
        eprintln!(
            "bspice models smoke: no model to run in {}: {}",
            cat.dir.display(),
            if st.is_dir() { "no validated (works / converted) model of the kinds asked for".to_string() } else { format!("{} is missing, so no model is known to have validated. Pass --catalog <repo>/ui/public/catalog (it has the bench results) and keep BSPICE_MODELS for the model files", st.display()) }
        );
        return 1;
    }
    let sum = crate::smoke::summary(&rs);
    // the report first: printing into a closed pipe (`| head`) ends the process
    if let Some(out) = opt(opts, &["out", "o"]) {
        if let Err(e) = std::fs::write(out, serde_json::to_string_pretty(&json!({ "generated": now_utc(), "summary": sum, "results": rs })).unwrap_or_default()) {
            eprintln!("bspice models smoke: cannot write {out}: {e}");
        }
    }
    println!("models smoke: {} models in {:.0} s", rs.len(), t0.elapsed().as_secs_f64());
    println!("| kind | run | pass | check | run error | timeout | crash | skipped |
|---|---|---|---|---|---|---|---|");
    let mut tot: BTreeMap<String, usize> = BTreeMap::new();
    for (k, c) in &sum {
        let g = |n: &str| c.get(n).copied().unwrap_or(0);
        for (kk, v) in c {
            *tot.entry(kk.clone()).or_insert(0) += v;
        }
        println!("| {k} | {} | {} | {} | {} | {} | {} | {} |", c.values().sum::<usize>(), g("pass"), g("check"), g("run"), g("timeout"), g("crash"), g("skip"));
    }
    let g = |n: &str| tot.get(n).copied().unwrap_or(0);
    println!("| **all** | {} | {} | {} | {} | {} | {} | {} |", tot.values().sum::<usize>(), g("pass"), g("check"), g("run"), g("timeout"), g("crash"), g("skip"));
    for r in rs.iter().filter(|r| r.verdict != "pass") {
        println!("  {} {} [{} as {}] {} ({}): {}", r.verdict, r.mpn, r.kind, r.placed, r.id, r.source, crate::parse::shorten(&r.error, 220));
    }
    if rs.iter().all(|r| r.verdict == "pass" || r.verdict == "skip") {
        0
    } else {
        1
    }
}

fn check_cmd(opts: &[(String, String)]) -> i32 {
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models check: {e}");
            return 1;
        }
    };
    let jobs: usize = opt(opts, &["jobs", "j"]).and_then(|s| s.parse().ok()).unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4));
    let show: usize = opt(opts, &["show"]).and_then(|s| s.parse().ok()).unwrap_or(5);
    let ks = kinds(&cat, opts);
    let last = std::sync::Mutex::new(Instant::now());
    let prog = |d: usize, n: usize| {
        let mut l = last.lock().unwrap();
        if l.elapsed() > Duration::from_secs(5) || d == n {
            eprintln!("  models check: {d}/{n} files");
            *l = Instant::now();
        }
    };
    let rep = match crate::check::check(&cat, &ks, jobs, &prog) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("bspice models check: {e}");
            return 1;
        }
    };
    if let Some(out) = opt(opts, &["out", "o"]) {
        // written before anything is printed: printing into a closed pipe (`| head`) ends the process
        let mut v = serde_json::to_value(&rep).unwrap_or(Value::Null);
        v["generated"] = json!(now_utc());
        if let Err(e) = std::fs::write(out, serde_json::to_string(&v).unwrap_or_default()) {
            eprintln!("bspice models check: cannot write {out}: {e}");
            return 1;
        }
    }
    println!("models check: {} entries in {} files, {} ok, {:.0} s", rep.entries, rep.files, rep.ok, rep.seconds);
    for (c, about) in crate::check::CLASSES {
        let n = rep.by_class.get(*c).copied().unwrap_or(0);
        println!("  {c:<20} {n:>7}  {about}");
        for f in rep.findings.iter().filter(|f| f.class == *c).take(show) {
            println!("      {} [{}] {} | {} | {}", f.mpn, f.kind, f.id, f.detail, f.at);
        }
    }
    let table = |title: &str, m: &BTreeMap<String, BTreeMap<String, usize>>| {
        println!("
| {title} | entries | ok | {} |", crate::check::CLASSES.iter().map(|c| c.0).collect::<Vec<_>>().join(" | "));
        println!("|---|---|---|{}", "---|".repeat(crate::check::CLASSES.len()));
        for (g, c) in m {
            let tot: usize = c.values().sum();
            let cells: Vec<String> = crate::check::CLASSES.iter().map(|k| c.get(k.0).copied().unwrap_or(0).to_string()).collect();
            println!("| {g} | {tot} | {} | {} |", c.get("ok").copied().unwrap_or(0), cells.join(" | "));
        }
    };
    // buckets for findings: recompute from the entries (findings carry only the group)
    let mut by_bucket = rep.by_bucket.clone();
    let mut ids: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for f in &rep.findings {
        ids.insert(f.id.as_str(), f.class);
    }
    for k in &ks {
        for e in cat.entries(k).unwrap_or_default() {
            if let Some(c) = ids.get(e.id.as_str()) {
                for b in crate::check::buckets_of(&e) {
                    *by_bucket.entry(b.into()).or_default().entry((*c).into()).or_insert(0) += 1;
                }
            }
        }
    }
    table("bucket", &by_bucket);
    table("source folder", &rep.by_group);
    if let Some(out) = opt(opts, &["out", "o"]) {
        let mut v = serde_json::to_value(&rep).unwrap_or(Value::Null);
        v["by_bucket"] = json!(by_bucket);
        v["generated"] = json!(now_utc());
        if let Err(e) = std::fs::write(out, serde_json::to_string(&v).unwrap_or_default()) {
            eprintln!("bspice models check: cannot write {out}: {e}");
            return 1;
        }
        eprintln!("report: {out}");
    }
    if rep.ok == rep.entries {
        0
    } else {
        1
    }
}

fn stats(opts: &[(String, String)]) -> i32 {
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models stats: {e}");
            return 1;
        }
    };
    let sd = cat.dir.join("model-status");
    let mut all = BTreeMap::new();
    for k in kinds(&cat, opts) {
        let s = pool::load_status(&sd, &k);
        if !s.is_empty() {
            all.insert(k, counts(&s));
        }
    }
    // an installed copy has the catalog and the model files but not the validation results (`model-status`, kept in the
    // source repository): say what is there, as the models README promises, instead of printing `{}`
    if all.is_empty() && !opts.iter().any(|(k, _)| k == "md") && !std::env::args().any(|a| a == "--md") {
        let mut kinds_out = serde_json::Map::new();
        let (mut tot, mut present, mut files_seen) = (0usize, 0usize, std::collections::BTreeSet::new());
        for k in kinds(&cat, opts) {
            let Ok(entries) = cat.entries(&k) else { continue };
            let (mut have, mut seen) = (0usize, std::collections::BTreeSet::new());
            for e in &entries {
                if let Some(p) = cat.path_of(e) {
                    if seen.insert(p.clone()) && p.is_file() {
                        have += 1;
                    }
                    files_seen.insert(p);
                }
            }
            tot += entries.len();
            present += have;
            kinds_out.insert(k, json!({ "entries": entries.len(), "model_files": seen.len(), "model_files_present": have }));
        }
        let out = json!({
            "catalog": cat.dir.display().to_string(),
            "entries": tot,
            "model_files": files_seen.len(),
            "model_files_present": present,
            "kinds": kinds_out,
            "note": "This copy has the catalog and the model files. The validation results (works / converted / broken per model) belong to the BetterSPICE source repository and are not part of the model library."
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
        return 0;
    }
    if opts.iter().any(|(k, _)| k == "md") || std::env::args().any(|a| a == "--md") {
        println!("| kind | total | works | converted | encrypted | broken | exact (engine pass / fail) | approx (fitted) | accurate-only |");
        println!("|---|---|---|---|---|---|---|---|---|");
        let mut tot: BTreeMap<String, usize> = BTreeMap::new();
        for (k, c) in &all {
            let g = |n: &str| c.get(n).copied().unwrap_or(0);
            for (kk, v) in c {
                *tot.entry(kk.clone()).or_insert(0) += v;
            }
            println!(
                "| {k} | {} | {} | {} | {} | {} | {} ({} / {}) | {} ({}) | {} |",
                g("total"), g("works"), g("converted"), g("encrypted"), g("broken"), g("class:exact"), g("exact:pass"), g("exact:fail"), g("class:approx"), g("fit"), g("class:accurate-only")
            );
        }
        let g = |n: &str| tot.get(n).copied().unwrap_or(0);
        println!(
            "| **all** | {} | {} | {} | {} | {} | {} ({} / {}) | {} ({}) | {} |",
            g("total"), g("works"), g("converted"), g("encrypted"), g("broken"), g("class:exact"), g("exact:pass"), g("exact:fail"), g("class:approx"), g("fit"), g("class:accurate-only")
        );
        return 0;
    }
    println!("{}", serde_json::to_string_pretty(&all).unwrap_or_default());
    0
}

fn parse_cmd(pos: &[String]) -> i32 {
    let Some(f) = pos.get(1) else {
        eprintln!("bspice models parse <file>");
        return 2;
    };
    let mut lib = crate::Library::with_search(default_search_dirs());
    if lib.load_file(Path::new(f)).is_none() {
        for d in &lib.diags {
            eprintln!("{}", d.text());
        }
        return 1;
    }
    let models: Vec<Value> = lib.models.iter().map(|m| json!({ "name": m.name, "type": m.mtype, "file": lib.display(m.file), "line": m.line, "params": m.params.len(), "level": m.level(), "encrypted": m.encrypted })).collect();
    let subckts: Vec<Value> = lib.subckts.iter().map(|s| json!({ "name": s.name, "pins": s.pins, "file": lib.display(s.file), "line": s.line, "body": s.body.len(), "encrypted": s.encrypted.is_some() })).collect();
    let files: Vec<Value> = lib.files.iter().map(|f| json!({ "file": f.display, "encoding": f.encoding.name(), "dialect": f.features.dialect(), "cards": f.cards, "encrypted": f.encrypted.is_some() })).collect();
    println!("{}", serde_json::to_string_pretty(&json!({ "files": files, "models": models, "subckts": subckts, "diags": lib.diags })).unwrap_or_default());
    0
}

fn convert_cmd(pos: &[String]) -> i32 {
    let (Some(f), Some(name)) = (pos.get(1), pos.get(2)) else {
        eprintln!("bspice models convert <file> <model or subckt name>");
        return 2;
    };
    let mut lib = crate::Library::with_search(default_search_dirs());
    let Some(fid) = lib.load_file(Path::new(f)) else {
        for d in &lib.diags {
            eprintln!("{}", d.text());
        }
        return 1;
    };
    let Some(def) = lib.find_subckt(name, Some(fid)).map(crate::parse::DefRef::Subckt).or_else(|| lib.find_model(name, Some(fid)).map(crate::parse::DefRef::Model)) else {
        eprintln!("bspice models convert: no .model or .subckt named `{name}` in {f} or its includes.");
        return 1;
    };
    // the same extraction as validation and Simulate (dependency resolver included)
    let deck = crate::deck::closure_full(&mut lib, def);
    for r in &deck.resolved {
        eprintln!("resolved: {} from {} ({})", r.name, lib.display(r.file), r.how);
    }
    for (n, f, l) in &deck.missing {
        eprintln!("missing: {n} ({}:{l})", lib.display(*f));
    }
    let c = crate::convert::convert(&lib, &deck, lib.files[fid].features.dialect());
    print!("{}", c.deck.text());
    eprintln!("rules: {}", c.rules.iter().map(|(k, v)| format!("{k} x{v}")).collect::<Vec<_>>().join(", "));
    for d in &c.diags {
        eprintln!("{}", d.text());
    }
    if c.unsupported().is_some() {
        1
    } else {
        0
    }
}

/// `bspice models convstat --ids FILE [--kind K]`: convert every listed catalog entry (no ngspice) and print
/// `id <TAB> rules <TAB> first E_MODEL message <TAB> construct`, to cluster what the converter rejects.
fn convstat_cmd(opts: &[(String, String)]) -> i32 {
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models convstat: {e}");
            return 1;
        }
    };
    let only: Option<std::collections::HashSet<String>> = opt(opts, &["ids"]).map(|f| std::fs::read_to_string(f).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect());
    let mut libs: BTreeMap<PathBuf, crate::Library> = BTreeMap::new();
    for kind in kinds(&cat, opts) {
        let Ok(entries) = cat.entries(&kind) else { continue };
        for e in entries {
            if only.as_ref().map(|s| !s.contains(&e.id)).unwrap_or(false) {
                continue;
            }
            let Some(path) = cat.path_of(&e) else { continue };
            if libs.len() > 64 && !libs.contains_key(&path) {
                libs.clear();
            }
            let lib = libs.entry(path.clone()).or_insert_with(|| {
                let mut l = crate::Library::with_search(default_search_dirs());
                l.load_file(&path);
                l
            });
            let Some(fid) = lib.file_index(&path) else { continue };
            let def = lib.at_line(fid, e.line).or_else(|| if e.ty == "subckt" { lib.find_subckt(&e.mpn, Some(fid)).map(crate::parse::DefRef::Subckt) } else { lib.find_model(&e.mpn, Some(fid)).map(crate::parse::DefRef::Model) });
            let Some(def) = def else { continue };
            let deck = crate::deck::closure_full(lib, def);
            let c = crate::convert::convert(lib, &deck, lib.files[fid].features.dialect());
            let rules: Vec<&String> = c.rules.keys().collect();
            let (m, k) = c.unsupported().map(|d| (d.message.clone(), d.construct.clone())).unwrap_or_default();
            println!("{}\t{}\t{}\t{}\t{}", e.id, kind, rules.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(","), m.replace('\t', " "), crate::parse::shorten(&k, 160).replace('\t', " "));
        }
    }
    0
}

fn ngrun_cmd(pos: &[String]) -> i32 {
    let files: Vec<&String> = pos.iter().skip(1).filter(|a| a.as_str() != "ltpsa").collect();
    if files.is_empty() {
        eprintln!("bspice models ngrun <deck.cir> [more decks] [ltpsa]   (BSPICE_NGRUN_FULL=1 prints every point, several decks run one after another in this process and are summarised)");
        return 2;
    }
    let mode = if pos.iter().any(|m| m == "ltpsa") { crate::ng::Mode::Ltpsa } else { crate::ng::Mode::Native };
    let load = |f: &str| -> Option<Vec<String>> {
        let Ok(t) = std::fs::read_to_string(f) else {
            eprintln!("bspice models ngrun: cannot read {f}");
            return None;
        };
        // the BSPICE_MODELS_DEBUG decks end with `* ngspice: <message>`: drop it
        Some(t.lines().take_while(|l| !l.starts_with("* ngspice: ")).map(|l| l.to_string()).collect())
    };
    if files.len() > 1 {
        let mut bad = 0;
        for f in &files {
            let Some(lines) = load(f) else { return 1 };
            let t0 = Instant::now();
            // a deck named like the BSPICE_MODELS_DUMP files (`...-Native-L0.cir`, `...-Ltpsa-L0.cir`) runs in the mode its name says
            let mode = if f.contains("-Native-") { crate::ng::Mode::Native } else if f.contains("-Ltpsa-") { crate::ng::Mode::Ltpsa } else { mode };
            match crate::ng::run(&lines, mode, Duration::from_secs(60)) {
                Ok(p) => println!("{f}: ok, {} points, {:.2} s", p.x.len(), t0.elapsed().as_secs_f64()),
                Err(e) => {
                    bad += 1;
                    println!("{f}: FAIL {}: {} ({:.2} s)", e.kind, crate::parse::shorten(&e.message, 200), t0.elapsed().as_secs_f64());
                }
            }
        }
        return if bad == 0 { 0 } else { 1 };
    }
    let Some(lines) = load(files[0]) else { return 1 };
    match crate::ng::run(&lines, mode, Duration::from_secs(60)) {
        Ok(p) => {
            if std::env::var_os("BSPICE_NGRUN_FULL").is_some() {
                println!("x = {:?}", p.x);
            }
            // AC results: magnitude in dB and phase in degrees
            for (k, v) in &p.c {
                let db: Vec<f64> = v.iter().map(|c| 20.0 * c.0.hypot(c.1).max(1e-300).log10()).collect();
                let ph: Vec<f64> = v.iter().map(|c| c.1.atan2(c.0).to_degrees()).collect();
                println!("{k} dB = {db:?}
{k} deg = {ph:?}");
            }
            for (k, v) in &p.v {
                if v.len() > 8 && std::env::var_os("BSPICE_NGRUN_FULL").is_none() {
                    println!("{k} = {:?} .. {:?} ({} points)", &v[..4], &v[v.len() - 3..], v.len());
                } else {
                    println!("{k} = {v:?}");
                }
            }
            0
        }
        Err(e) => {
            println!("FAIL {}: {}", e.kind, e.message);
            1
        }
    }
}

/// A whole-number option: a typo (`--jobs abc`, `--limit -1`) used to run on the default without a word.
fn num_opt<T: std::str::FromStr>(opts: &[(String, String)], names: &[&str], default: T) -> Result<T, String> {
    match opt(opts, names) {
        None => Ok(default),
        Some(s) => s.trim().parse().map_err(|_| format!("--{} {s} is not a whole number (0 or more)", names[0])),
    }
}

/// `bspice models info <id|part number> [--kind K] [--lines]`: the key figures of a model from the stored results.
fn info_cmd(pos: &[String], opts: &[(String, String)], flags: &[String]) -> i32 {
    let Some(q) = pos.get(1) else {
        eprintln!("bspice models info <id|part number> [--kind K] [--lines]");
        return 2;
    };
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models info: {e}");
            return 1;
        }
    };
    match crate::info::model_info(&cat, q, opt(opts, &["kind", "k"])) {
        Ok(v) => {
            if flags.iter().any(|f| f == "lines") {
                if let Some(m) = v["message"].as_str() {
                    println!("{m}");
                    for c in v["candidates"].as_array().into_iter().flatten() {
                        println!("  {} ({}, {})", c["mpn"].as_str().unwrap_or(""), c["kind"].as_str().unwrap_or(""), c["id"].as_str().unwrap_or(""));
                    }
                }
                for m in v["models"].as_array().into_iter().flatten() {
                    println!("{} ({}, {})", m["mpn"].as_str().unwrap_or(""), m["kind"].as_str().unwrap_or(""), m["id"].as_str().unwrap_or(""));
                    for l in m["lines"].as_array().into_iter().flatten() {
                        println!("  {}", l.as_str().unwrap_or(""));
                    }
                }
            } else {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            }
            0
        }
        Err(e) => {
            eprintln!("bspice models info: {e}");
            1
        }
    }
}

/// `bspice models measure <id> [--timeout 60] [--cache DIR]`: run the bench on one model now.
fn measure_cmd(pos: &[String], opts: &[(String, String)]) -> i32 {
    let Some(q) = pos.get(1) else {
        eprintln!("bspice models measure <catalog id> [--timeout 60] [--cache DIR]");
        return 2;
    };
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models measure: {e}");
            return 1;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("bspice models measure: cannot find the bspice executable: {e}");
            return 1;
        }
    };
    let timeout = match num_opt(opts, &["timeout"], 60u64) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("bspice models measure: {e}");
            return 2;
        }
    };
    let cache = opt(opts, &["cache"]).map(PathBuf::from);
    match crate::info::measure(&cat, q, &exe, timeout, cache.as_deref()) {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("bspice models measure: {e}");
            1
        }
    }
}

fn show(pos: &[String], opts: &[(String, String)]) -> i32 {
    let Some(q) = pos.get(1).map(|s| s.trim().to_ascii_lowercase()) else {
        eprintln!("bspice models show <mpn|id>");
        return 2;
    };
    let cat = match catalog(opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models show: {e}");
            return 1;
        }
    };
    let mut found = vec![];
    // an id the model audit dropped as a duplicate shows its keeper (aliases.json), with `aliasOf` naming the old id
    let keeper = cat.resolve_id(&q);
    for k in kinds(&cat, opts) {
        let Ok(es) = cat.entries(&k) else { continue };
        let st = pool::load_status(&cat.dir.join("model-status"), &k);
        let pa = load_params(&cat.dir.join("model-params"), &k);
        for e in es.iter().filter(|e| e.id == q || e.named(&q) || (keeper != q && e.id == keeper)) {
            if keeper != q && e.id == keeper {
                found.push(json!({ "entry": e, "status": st.get(&e.id), "params": pa.get(&e.id), "aliasOf": q }));
                continue;
            }
            found.push(json!({ "entry": e, "status": st.get(&e.id), "params": pa.get(&e.id) }));
        }
    }
    if found.is_empty() {
        // no exact name: a plain part number finds the vendor models (partname.rs)
        let want = |k: &str| kinds(&cat, opts).iter().any(|x| x == k);
        if let Some(ph) = crate::partname::find_part(&cat, &q, &want) {
            eprintln!("bspice models show: {}", ph.note);
            if ph.choose {
                println!("{}", serde_json::to_string_pretty(&ph.json()).unwrap_or_default());
                return 1;
            }
            for e in &ph.hits {
                let st = pool::load_status(&cat.dir.join("model-status"), &e.kind);
                let pa = load_params(&cat.dir.join("model-params"), &e.kind);
                found.push(json!({ "entry": e, "status": st.get(&e.id), "params": pa.get(&e.id), "matchedBy": ph.note }));
            }
        }
    }
    if found.is_empty() {
        // retired entries are not in the shards any more: name the reason instead of printing nothing
        if let Some((r, via_alias)) = cat.retired_of(&q) {
            println!("{}", serde_json::to_string_pretty(&json!([{ "retired": r, "reason": r.reason, "message": format!("retired: {}", r.sentence()), "aliasOf": if via_alias { json!(q) } else { json!(null) } }])).unwrap_or_default());
            eprintln!("bspice models show: retired: {}", r.sentence());
            return 1;
        }
        let by_name = cat.retired_by_mpn(&q);
        if !by_name.is_empty() {
            let rows: Vec<_> = by_name.iter().map(|r| json!({ "retired": r, "reason": r.reason, "message": format!("retired: {}", r.sentence()) })).collect();
            println!("{}", serde_json::to_string_pretty(&rows).unwrap_or_default());
            eprintln!("bspice models show: retired: {}", by_name[0].sentence());
            return 1;
        }
    }
    println!("{}", serde_json::to_string_pretty(&found).unwrap_or_default());
    if found.is_empty() {
        // `[]` and exit 1 told nothing: say what was looked for
        eprintln!("bspice models show: no model `{}` in the catalog{} (match is on the id or the part number, any case).", pos[1], opt(opts, &["kind", "k"]).map(|k| format!(" for kind {k}")).unwrap_or_default());
        1
    } else {
        0
    }
}

pub fn now_utc() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_on_a_subcommand_prints_the_usage_and_runs_nothing() {
        // the catalog named does not exist: running the subcommand would fail, not return 0
        let opts = [("catalog".to_string(), "no-such-folder".to_string())];
        for cmd in ["validate", "equiv", "reshard", "check"] {
            assert_eq!(run(&[cmd.to_string()], &opts, &["help".to_string()]), 0, "{cmd}");
        }
    }
}

#[cfg(test)]
mod fp_tests {
    use super::*;

    #[test]
    fn fingerprint_follows_text_and_includes() {
        let d = std::env::temp_dir().join(format!("bs-fp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (m, inc) = (d.join("m.lib"), d.join("sub.inc"));
        std::fs::write(&inc, ".model a D\n").unwrap();
        std::fs::write(&m, ".include sub.inc\n.model b D(is=1e-14)\n").unwrap();
        let f1 = FpCache::default().fingerprint(&m, 2, "model");
        assert_eq!(f1, FpCache::default().fingerprint(&m, 2, "model"));
        assert_ne!(f1, FpCache::default().fingerprint(&m, 3, "model"));
        std::fs::write(&inc, ".model a D(is=2e-14)\n").unwrap();
        assert_ne!(f1, FpCache::default().fingerprint(&m, 2, "model"), "an included file changed");
        let rec = json!({"s": "pass", "fp": f1, "bv": BENCH_VERSION});
        assert!(!is_stale(&rec, Some(&f1)));
        assert!(is_stale(&rec, Some(&"0".to_string())));
        assert!(is_stale(&json!({"s": "pass"}), Some(&f1)), "no fingerprint yet");
        assert!(is_stale(&json!({"s": "pass", "fp": f1, "bv": 0}), Some(&f1)), "older bench version");
        let _ = std::fs::remove_dir_all(&d);
    }
}
