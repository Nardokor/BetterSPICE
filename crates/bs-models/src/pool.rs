//! Process pool for the validation harness: ngspice is one global simulator per process, so each
//! worker is a child process (`bspice models worker`) that reads jobs as JSON lines on stdin and
//! answers `@@<outcome json>` on stdout. Hung or crashed workers are killed / restarted; the job is
//! recorded as broken with the reason. Results are sharded to `model-status/<kind>.json` and
//! `model-params/<kind>.json`, resumable.

use crate::validate::{Job, Outcome, Worker};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Recover a poisoned lock instead of panicking: every guarded queue/map is changed by one whole
/// push/insert/remove, so a panic elsewhere leaves it structurally valid.
pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Entry point of a worker process: jobs on stdin, outcomes on stdout.
pub fn worker_main(search: Vec<PathBuf>) -> i32 {
    let mut w = Worker::new(search);
    w.crumbs = true;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let o = match serde_json::from_str::<Job>(&line) {
            Ok(job) => w.validate(&job),
            Err(e) => Outcome { status: "broken".into(), reason: format!("Bad job line: {e}."), ..Default::default() },
        };
        let _ = writeln!(out, "@@{}", serde_json::to_string(&o).unwrap_or_default());
        let _ = out.flush();
        if w.dead {
            return 3;
        }
    }
    0
}

pub struct PoolOpts {
    pub workers: usize,
    /// Per-job answer timeout (the worker's own ngspice timeout is shorter).
    pub job_timeout: Duration,
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Restart a worker after this many jobs (bounds ngspice memory growth).
    pub recycle: usize,
}

struct Child2 {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Option<String>>,
    done: usize,
}

/// Wait for a worker to exit, at most `limit`; after that leave it. A worker killed while ngspice spins in a stuck
/// thread can stay in the process list for hours with its CPU time still rising (Windows, 31 Oct: an op-amp model's
/// worker at 64 min CPU), and an unbounded `wait()` on it blocked the whole validation run. It holds no lock and no
/// file the run needs, so the run carries on without it.
/// A worker that is still there after `limit` (its stdin closed at a recycle or at the end of the queue, ngspice still
/// spinning) is terminated, on Windows also with `taskkill /F /T`: three left-behind "other" workers held 10 GB on 1 Nov
/// and the next allocation of the run failed ("memory allocation of 67125248 bytes failed"); taskkill freed them.
fn reap(child: &mut Child, limit: Duration) {
    let wait = |child: &mut Child, limit: Duration| -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < limit {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => return true,
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        false
    };
    if wait(child, limit) {
        return;
    }
    let _ = child.kill();
    if wait(child, Duration::from_secs(2)) {
        return;
    }
    if cfg!(windows) {
        let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &child.id().to_string()]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        if wait(child, Duration::from_secs(2)) {
            return;
        }
    }
    eprintln!("models validate: worker {} did not exit after it was stopped and was left behind", child.id());
}

/// [`reap`]'s limit after a kill or a closed stdin.
const REAP_LIMIT: Duration = Duration::from_secs(10);

fn spawn(o: &PoolOpts) -> std::io::Result<Child2> {
    let mut cmd = Command::new(&o.program);
    cmd.args(&o.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    // workers run below normal priority so a long validation does not starve the desktop
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        cmd.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = BufReader::new(stdout);
        for l in r.lines() {
            match l {
                Ok(l) => {
                    if let Some(j) = l.strip_prefix("@@") {
                        if tx.send(Some(j.to_string())).is_err() {
                            return;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(None);
    });
    Ok(Child2 { child, stdin, rx, done: 0 })
}

/// Windows status of a process that died while it was being set up, before its first instruction of ours: STATUS_DLL_INIT_FAILED
/// (0xC0000142), STATUS_NO_MEMORY (0xC0000017), STATUS_COMMITMENT_LIMIT (0xC000012D). On a loaded machine a worker dies this way some
/// 50 ms after the spawn, and each such worker used to take one job along as "ngspice crashed on this model": on 4 Nov a moment of
/// about 1.5 s marked 29 op-amps broken, whichever came next in the queue. Only with no breadcrumb from the worker, see the caller.
pub(crate) fn start_failure(code: Option<i32>) -> bool {
    matches!(code.map(|c| c as u32), Some(0xC000_0142 | 0xC000_0017 | 0xC000_012D))
}

/// Workers in a row that may fail to start before a job gets "no verdict"; with [`start_retry`]'s waits that is about a minute.
const START_RETRIES: u32 = 12;

/// After a worker that could not start: true (having waited a little, the machine needs the time) when the job should go back in the queue.
fn start_retry(fails: &mut u32) -> bool {
    if *fails >= START_RETRIES {
        *fails = 0;
        return false;
    }
    *fails += 1;
    let step = if cfg!(test) { Duration::from_millis(5) } else { Duration::from_secs(1) };
    std::thread::sleep(step * (*fails).min(10));
    true
}

/// True when `o` must not replace the verdict stored for its model (`stored`): no run happened (`Outcome::no_verdict`),
/// or ngspice met a Cadence-encrypted model that PSpice judged before (its phase decides). A run that did not happen used
/// to overwrite the stored verdict with "broken" (340745739 is the same fault for PSpice).
pub fn keeps_stored(stored: Option<&Value>, o: &Outcome) -> bool {
    stored.is_some_and(|v| o.no_verdict || (o.status == "encrypted" && v.get("sim").and_then(|x| x.as_str()) == Some("pspice")))
}

/// Run all jobs; `on_result` is called on the calling thread for every outcome.
pub fn run(jobs: Vec<Job>, o: PoolOpts, mut on_result: impl FnMut(Outcome, usize, usize)) {
    let total = jobs.len();
    // chunks of consecutive jobs on the same file (the worker caches the parsed library)
    let mut chunks: VecDeque<Vec<Job>> = VecDeque::new();
    for j in jobs {
        match chunks.back_mut() {
            Some(c) if c[0].path == j.path && c.len() < 8 => c.push(j),
            _ => chunks.push_back(vec![j]),
        }
    }
    let queue = Arc::new(Mutex::new(chunks));
    // the converted-deck outcome of a job whose raw text gets one more run ([`raw_again_rerun`])
    let fallback: Arc<Mutex<std::collections::HashMap<String, Outcome>>> = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let (tx, rx): (Sender<Outcome>, Receiver<Outcome>) = channel();
    let o = Arc::new(o);
    let mut handles = vec![];
    for _ in 0..o.workers.max(1) {
        let q = queue.clone();
        let fb = fallback.clone();
        let tx = tx.clone();
        let o = o.clone();
        handles.push(std::thread::spawn(move || {
            let mut cur: Option<Child2> = None;
            // workers in a row that died before they could take a job (see `start_failure`)
            let mut start_fails = 0u32;
            loop {
                let Some(chunk) = lock(&q).pop_front() else { break };
                for job in chunk {
                    if cur.as_ref().map(|c| c.done >= o.recycle).unwrap_or(false) {
                        if let Some(mut c) = cur.take() {
                            drop(c.stdin);
                            reap(&mut c.child, REAP_LIMIT);
                        }
                    }
                    if cur.is_none() {
                        match spawn(&o) {
                            Ok(c) => cur = Some(c),
                            Err(e) => {
                                if start_retry(&mut start_fails) {
                                    lock(&q).push_front(vec![job]);
                                    continue;
                                }
                                let _ = tx.send(Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "broken".into(), reason: format!("No verdict: cannot start worker {}: {e}.", o.program.display()), no_verdict: true, ..Default::default() });
                                continue;
                            }
                        }
                    }
                    let c = cur.as_mut().unwrap();
                    let line = serde_json::to_string(&job).unwrap_or_default();
                    if writeln!(c.stdin, "{line}").and_then(|_| c.stdin.flush()).is_err() {
                        let _ = c.child.kill();
                        cur = None;
                        if start_retry(&mut start_fails) {
                            lock(&q).push_front(vec![job]);
                            continue;
                        }
                        let _ = tx.send(Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "broken".into(), reason: "No verdict: the worker process exited before taking the job (ngspice crash on the previous model).".into(), no_verdict: true, ..Default::default() });
                        continue;
                    }
                    let t0 = Instant::now();
                    // `@@>bench<TAB>mode` breadcrumbs: the last one says which run a crash or hang happened in
                    let mut crumb = String::new();
                    let answer = loop {
                        let left = o.job_timeout.saturating_sub(t0.elapsed());
                        match c.rx.recv_timeout(left) {
                            Ok(Some(j)) if j.starts_with('>') => crumb = j[1..].to_string(),
                            other => break other,
                        }
                    };
                    let (cb, cm) = crumb.split_once('\t').map(|(b, m)| (b.to_string(), m.to_string())).unwrap_or_default();
                    let during = if cb.is_empty() { String::new() } else { format!(" during the {cb} bench ({})", if cm == "Native" { "converted deck" } else { "raw vendor text" }) };
                    match answer {
                        Ok(Some(j)) => {
                            start_fails = 0;
                            let mut out: Outcome = serde_json::from_str(&j).unwrap_or_else(|e| Outcome { status: "broken".into(), reason: format!("Unreadable worker answer: {e}."), ..Default::default() });
                            if out.id.is_empty() {
                                out.id = job.id.clone();
                                out.mpn = job.mpn.clone();
                            }
                            c.done += 1;
                            let dead = out.dead;
                            if out.retry && job.raw_failed.is_none() {
                                // rerun with only the converted deck in a fresh worker
                                let mut j2 = job.clone();
                                j2.raw_failed = Some((out.reason.clone(), out.at.clone(), out.construct.clone()));
                                lock(&q).push_front(vec![j2]);
                            } else if let Some(j2) = hang_rerun(&job, &out) {
                                // a pin-role probe hung ngspice: the rest of the search in a fresh worker, without that probe
                                lock(&q).push_front(vec![j2]);
                            } else if let Some(j2) = relax_rerun(&job, &out) {
                                // ngspice hung: once more in a fresh worker with relaxed options and coarser sweeps
                                lock(&q).push_front(vec![j2]);
                            } else if let Some(j2) = raw_again_rerun(&job, &out) {
                                // the raw text hung in the swing sweep and the converted deck gave no verdict: the raw text with a sweep
                                // inside the rails, in a fresh worker
                                lock(&fb).insert(job.id.clone(), out);
                                lock(&q).push_front(vec![j2]);
                            } else {
                                let _ = tx.send(settle(&fb, &job, out));
                            }
                            if dead {
                                reap(&mut c.child, REAP_LIMIT);
                                cur = None;
                                continue;
                            }
                            // worker announced it is dead (exit after the answer)
                            if let Ok(Some(st)) = c.child.try_wait() {
                                let _ = st;
                                cur = None;
                            }
                        }
                        Ok(None) => {
                            reap(&mut c.child, REAP_LIMIT);
                            let code = c.child.try_wait().ok().flatten().and_then(|s| s.code());
                            cur = None;
                            // the process never got as far as this model: the job goes back, nothing is said about the model
                            if cb.is_empty() && start_failure(code) {
                                if start_retry(&mut start_fails) {
                                    lock(&q).push_front(vec![job]);
                                    continue;
                                }
                                let reason = format!("No verdict: the worker process could not start ({:#010X}), {START_RETRIES} times in a row. The machine was out of a resource, this says nothing about the model.", code.unwrap_or(0) as u32);
                                let _ = tx.send(Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "broken".into(), reason, ms: t0.elapsed().as_millis() as u64, no_verdict: true, ..Default::default() });
                                continue;
                            }
                            let reason = format!("ngspice crashed the worker process on this model{during} (exit code {}).", code.map(|c| c.to_string()).unwrap_or_else(|| "none".into()));
                            // a crash on the raw text: run the converted deck alone in a fresh worker (as after
                            // ngspice's "cannot recover"); the conversion often avoids the crashing construct
                            if cm != "Native" && !cb.is_empty() && job.raw_failed.is_none() {
                                let mut j2 = job.clone();
                                j2.raw_failed = Some((reason, String::new(), String::new()));
                                lock(&q).push_front(vec![j2]);
                                continue;
                            }
                            let _ = tx.send(settle(
                                &fb,
                                &job,
                                Outcome {
                                    id: job.id.clone(),
                                    mpn: job.mpn.clone(),
                                    status: "broken".into(),
                                    reason,
                                    ms: t0.elapsed().as_millis() as u64,
                                    ..Default::default()
                                },
                            ));
                        }
                        Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                            let _ = c.child.kill();
                            reap(&mut c.child, REAP_LIMIT);
                            cur = None;
                            let reason = format!("No answer within {:.0} s (ngspice hung on this model{during}). The worker was killed.", o.job_timeout.as_secs_f64());
                            // hung on the raw text: the converted deck alone gets its own try (as after a crash)
                            if cm != "Native" && !cb.is_empty() && job.raw_failed.is_none() {
                                let mut j2 = job.clone();
                                j2.raw_failed = Some((reason, String::new(), String::new()));
                                lock(&q).push_front(vec![j2]);
                                continue;
                            }
                            // then (hung on the converted deck, or no breadcrumb): once more in a fresh worker at the
                            // coarse relax level, keeping `raw_failed`. A job gets at most one raw-skip rerun and one
                            // relax rerun, so the two never loop.
                            if job.relax == 0 {
                                let mut j2 = job.clone();
                                j2.relax = 3;
                                lock(&q).push_front(vec![j2]);
                                continue;
                            }
                            let _ = tx.send(settle(
                                &fb,
                                &job,
                                Outcome {
                                    id: job.id.clone(),
                                    mpn: job.mpn.clone(),
                                    status: "broken".into(),
                                    reason,
                                    ms: t0.elapsed().as_millis() as u64,
                                    ..Default::default()
                                },
                            ));
                        }
                    }
                }
            }
            if let Some(mut c) = cur.take() {
                drop(c.stdin);
                reap(&mut c.child, REAP_LIMIT);
            }
        }));
    }
    drop(tx);
    let mut n = 0;
    for out in rx {
        n += 1;
        on_result(out, n, total);
    }
    for h in handles {
        let _ = h.join();
    }
}

/// A broken outcome caused by an ngspice timeout gets one more run in a fresh worker at the coarse relax
/// level (`Job::relax`); the outcome of that run is final.
/// Marker in `Job::skip` (no probe is called so): the job runs the raw vendor text again although `raw_failed` is set, with the
/// reduced bench the op-amp code picks from `raw_failed` (a swing sweep inside the rails, fewer points).
pub const RAW_AGAIN: &str = "~raw-again";

/// The converted deck alone did not give an op-amp that hung ngspice in the swing sweep on the raw text a verdict (NCS2008, MCP6471,
/// MCP6H01: the raw text follows at mid-supply and only the sweep past the rails stalls, the converted deck does not converge at all):
/// one more run of the raw text, whose swing sweep stays inside the rails. Its outcome is final.
pub fn raw_again_rerun(job: &Job, out: &Outcome) -> Option<Job> {
    if job.kind != "opamp" || out.status != "broken" || job.skip.iter().any(|s| s == RAW_AGAIN) {
        return None;
    }
    let (reason, _, _) = job.raw_failed.as_ref()?;
    if !reason.contains("swing bench") || !(reason.contains("did not finish") || reason.contains("No answer within") || reason.contains("crashed the worker")) {
        return None;
    }
    let mut j2 = job.clone();
    j2.skip.push(RAW_AGAIN.into());
    Some(j2)
}

/// The outcome to report for a job: after a [`raw_again_rerun`] that did not succeed, the earlier converted-deck outcome with the
/// failure of the raw text added; a success of the raw run replaces it.
fn settle(fallback: &Mutex<std::collections::HashMap<String, Outcome>>, job: &Job, out: Outcome) -> Outcome {
    if !job.skip.iter().any(|s| s == RAW_AGAIN) {
        return out;
    }
    let earlier = lock(fallback).remove(&job.id);
    match earlier {
        Some(mut e) if out.status == "broken" => {
            e.reason = format!("{} Raw text again with the swing sweep inside the rails: {}", e.reason, crate::parse::shorten(&out.reason, 300));
            e
        }
        _ => out,
    }
}

/// Most pin-role probes a job may lose to a hang before it is judged on what it found.
const MAX_HANG_RERUNS: usize = 12;

/// A pin-role probe hung ngspice and the search had not found the pins: rerun in a fresh worker that skips that probe.
pub fn hang_rerun(job: &Job, out: &Outcome) -> Option<Job> {
    if out.hang.is_empty() || out.status != "broken" || job.skip.len() >= MAX_HANG_RERUNS || job.skip.contains(&out.hang) {
        return None;
    }
    let mut j2 = job.clone();
    j2.skip.push(out.hang.clone());
    Some(j2)
}

pub fn relax_rerun(job: &Job, out: &Outcome) -> Option<Job> {
    if job.relax != 0 || out.status != "broken" || !out.reason.contains("did not finish within") {
        return None;
    }
    let mut j2 = job.clone();
    j2.relax = 3;
    // `raw_failed` stays as it was: a converted-only rerun must not turn the raw text back on
    Some(j2)
}

// ---------------------------------------------------------------- shards

/// Max bytes per shard file (catalog convention).
const MAX_SHARD: usize = 7_500_000;

/// Read every outcome already stored for `kind` (resume).
pub fn load_status(dir: &Path, kind: &str) -> BTreeMap<String, Value> {
    load_shards(dir, kind)
}

/// Read every record of `kind` from `{kind}.json` and its shards `{kind}-1..n.json` (model-status or
/// model-params). Reading only `{kind}.json` once the kind had grown into shards dropped every stored
/// record on the next write, which removes the old shards.
///
/// A shard that cannot be read or parsed is skipped here: for readers only. A run that writes the kind back uses
/// [`try_load_shards`], since the write removes the old shards and the skipped records with them.
pub fn load_shards(dir: &Path, kind: &str) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for f in shard_files(dir, kind) {
        if let Ok(t) = std::fs::read_to_string(&f) {
            if let Ok(v) = serde_json::from_str::<Value>(&t) {
                if let Some(m) = v.get("models").and_then(|m| m.as_object()) {
                    for (k, x) in m {
                        out.insert(k.clone(), x.clone());
                    }
                }
            }
        }
    }
    out
}

/// [`load_shards`] for a run that writes `kind` back: a shard that cannot be read, is not JSON or has no `models`
/// object is an error naming it, as `models reshard` refuses such a store. Skipped, its records were dropped by the
/// next write (which removes the old shards).
pub fn try_load_shards(dir: &Path, kind: &str) -> Result<BTreeMap<String, Value>, String> {
    let mut out = BTreeMap::new();
    for f in shard_files(dir, kind) {
        let v = std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()));
        let m = v.and_then(|v| v.get("models").and_then(|m| m.as_object()).cloned().ok_or_else(|| "it has no `models` object".to_string()));
        let m = m.map_err(|e| format!("{} is unreadable ({e}). Restore it (git checkout, a backup) before this run writes {kind} again", f.display()))?;
        out.extend(m);
    }
    Ok(out)
}

fn shard_files(dir: &Path, kind: &str) -> Vec<PathBuf> {
    let mut v = vec![];
    let single = dir.join(format!("{kind}.json"));
    if single.is_file() {
        v.push(single);
    }
    for i in 1..100 {
        let p = dir.join(format!("{kind}-{i}.json"));
        if p.is_file() {
            v.push(p);
        } else {
            break;
        }
    }
    v
}

/// Write `models` (id -> record) as one or more shard files `{kind}[-n].json` with a header
/// (`kind`, `generated`, `counts`, `models`). Returns the file names written.
pub fn write_shards(dir: &Path, kind: &str, models: &BTreeMap<String, Value>, header: Map<String, Value>) -> std::io::Result<Vec<String>> {
    write_shards_max(dir, kind, models, header, MAX_SHARD)
}

fn write_shards_max(dir: &Path, kind: &str, models: &BTreeMap<String, Value>, header: Map<String, Value>, max: usize) -> std::io::Result<Vec<String>> {
    std::fs::create_dir_all(dir)?;
    // the old shards go only after every new one is written: removing them first lost a whole kind when a run was
    // killed in between (a timed-out forced validate left no regulator.json; the next reshard wrote it empty)
    let old = shard_files(dir, kind);
    let mut parts: Vec<Vec<(&String, &Value)>> = vec![vec![]];
    let mut size = 0usize;
    for (k, v) in models {
        let s = k.len() + v.to_string().len() + 8;
        if size + s > max && !parts.last().unwrap().is_empty() {
            parts.push(vec![]);
            size = 0;
        }
        size += s;
        parts.last_mut().unwrap().push((k, v));
    }
    let mut names = vec![];
    let n = parts.len();
    for (i, p) in parts.into_iter().enumerate() {
        let name = if n == 1 { format!("{kind}.json") } else { format!("{kind}-{}.json", i + 1) };
        let mut h = header.clone();
        let m: Map<String, Value> = p.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        h.insert("part".into(), json!(i + 1));
        h.insert("parts".into(), json!(n));
        h.insert("models".into(), Value::Object(m));
        std::fs::write(dir.join(format!("{name}.tmp")), serde_json::to_string(&Value::Object(h)).unwrap_or_default())?;
        names.push(name);
    }
    for name in &names {
        std::fs::rename(dir.join(format!("{name}.tmp")), dir.join(name))?;
    }
    for f in old {
        if !names.iter().any(|n| f.file_name().is_some_and(|x| x == n.as_str())) {
            let _ = std::fs::remove_file(f);
        }
    }
    Ok(names)
}

/// Paths from the repo down in a status text (`library/raw/x.lib:12`, `sources/models/...`): the shipped catalog carries
/// no folder above the repo, such as the user's home folder.
fn repo_relative(text: &str) -> String {
    const MARKS: [&str; 4] = ["/library/", "\\library\\", "/sources/", "\\sources\\"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = MARKS.iter().filter_map(|m| rest.find(m)).min() {
        let start = rest[..i].rfind(|c: char| c.is_whitespace() || "\"'`(".contains(c)).map_or(0, |k| k + 1);
        let prefix = &rest[start..i];
        out.push_str(&rest[..start]);
        if !(prefix.contains(':') || prefix.starts_with('/') || prefix.starts_with('\\')) {
            out.push_str(prefix);
            out.push_str(&rest[i..i + 1]);
        }
        rest = &rest[i + 1..];
    }
    out.push_str(rest);
    out
}

/// Compact status record (no plots, no params: those go to model-params).
pub fn status_record(o: &Outcome) -> Value {
    let mut m = Map::new();
    m.insert("s".into(), json!(o.status));
    m.insert("mpn".into(), json!(o.mpn));
    if !o.reason.is_empty() {
        m.insert("reason".into(), json!(repo_relative(&o.reason)));
    }
    if !o.at.is_empty() {
        m.insert("at".into(), json!(repo_relative(&o.at)));
    }
    if !o.construct.is_empty() {
        m.insert("construct".into(), json!(o.construct));
    }
    if !o.rules.is_empty() {
        m.insert("rules".into(), json!(o.rules));
    }
    if !o.m.is_empty() {
        let mm: Map<String, Value> = o.m.iter().map(|(k, v)| (k.clone(), json!(sig(*v)))).collect();
        m.insert("m".into(), Value::Object(mm));
    }
    if !o.relaxed.is_empty() {
        m.insert("relax".into(), json!(o.relaxed));
    }
    if let Some(x) = o.xcheck {
        m.insert("xcheck".into(), json!(sig(x)));
    }
    if let Some(e) = &o.engine {
        m.insert("engine".into(), json!({ "pass": e.pass, "worst": if e.worst.is_finite() { json!(sig(e.worst)) } else { json!("inf") }, "max_dv": sig(e.max_dv), "max_di": sig(e.max_di), "at": e.at }));
    }
    if let Some(mp) = &o.mapped {
        m.insert("class".into(), json!(mp.class));
    }
    if let Some(f) = &o.fit {
        m.insert("class".into(), json!("approx"));
        m.insert("fit_err".into(), json!(sig(f.max_err)));
    }
    if !o.sim.is_empty() {
        // Cadence-encrypted entries validated through PSpice: `engine: "pspice"` marks them as runnable (Simulate
        // runs them in PSpice); `sim` says the same for readers that expect `engine` to be the live-engine check
        m.insert("engine".into(), json!(o.sim));
        m.insert("sim".into(), json!(o.sim));
    }
    m.insert("ms".into(), json!(o.ms));
    Value::Object(m)
}

/// model-params record for the live view.
pub fn params_record(o: &Outcome) -> Option<Value> {
    if let Some(f) = &o.fit {
        let mut v = json!({ "type": f.ty, "params": f.params.iter().map(|(k, x)| (k.clone(), json!(sig(*x)))).collect::<Map<String, Value>>(), "class": "approx", "pinmap": f.pinmap, "fit_err": f.err.iter().map(|(k, x)| (k.clone(), json!(sig(*x)))).collect::<Map<String, Value>>(), "note": format!("Behavioural fit from the vendor subcircuit benches. Largest measurement error {:.1} %.", f.max_err * 100.0) });
        if let Some(var) = &f.variant {
            v["variant"] = json!(var);
        }
        // per-measure limits (op-amp / comparator): the normalized error (error / limit, 1.0 = at the limit) and
        // the verdict, so the coverage report and the generic run can judge a fitted params record
        if !f.norm.is_empty() {
            let worst = f.norm.values().cloned().fold(0.0f64, f64::max);
            v["norm"] = json!(f.norm.iter().map(|(k, x)| (k.clone(), json!(sig(*x)))).collect::<Map<String, Value>>());
            v["limit"] = json!(1.0);
            v["over_limit"] = json!(worst > 1.0);
        }
        if !f.at.is_empty() {
            v["at"] = json!(f.at);
        }
        if let Some(mp) = o.mapped.as_ref().filter(|m| !m.note.is_empty()) {
            // why the direct map of a .model card was not good enough
            v["note"] = json!(format!("{} Direct map: {}", v["note"].as_str().unwrap_or(""), mp.note));
        }
        if o.sim == "pspice" {
            v["sim"] = json!("pspice");
            v["note"] = json!(format!("Live view: fitted from PSpice (the vendor model is Cadence-encrypted, the benches ran it as a black box), largest measurement error {:.1} %. Simulate runs the vendor model in PSpice.", f.max_err * 100.0));
        }
        sanitize_fit(&mut v);
        return Some(v);
    }
    let mp = o.mapped.as_ref()?;
    let mut v = json!({ "type": mp.ty, "params": mp.params, "class": mp.class });
    if let Some(var) = &mp.variant {
        v["variant"] = json!(var);
    }
    let mut note = mp.note.clone();
    if let Some(e) = &o.engine {
        if mp.class == "exact" && !e.pass {
            note = format!("{} Measured deviation exceeds the exact-class tolerance ({:.3}x at {}).", note, e.worst, e.at).trim().to_string();
        }
        v["dev"] = json!({ "pass": e.pass, "worst": if e.worst.is_finite() { json!(sig(e.worst)) } else { json!("inf") } });
    }
    if !note.is_empty() {
        v["note"] = json!(note);
    }
    Some(v)
}

/// Keep fitted live-view parameters inside what a real part can have. The benches measure whatever the vendor
/// macromodel does, and some measurements are artefacts: an op-amp model without slew limiting measured 3e242 V/s,
/// a broken supply bench 2.5e71 A of quiescent current, an instrumentation amplifier (INA122) "fitted" as an op-amp
/// with an open-loop gain of 5. Out-of-range values are dropped (the engine default applies) or capped, a fixed-gain
/// part loses its op-amp fit (class accurate-only: the library places it with its own pins, Simulate runs the vendor
/// model), and `note` says what was changed. Returns true when the record changed.
pub fn sanitize_fit(rec: &mut Value) -> bool {
    let ty = rec.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
    // a regulator / reference fit that misses the output voltage by more than 10 % shows a wrong supply in the live
    // view (138 regulator fits did, one by 87 %): no live view, Simulate runs the vendor model
    let vout_err = ["vout", "vref"].iter().filter_map(|k| rec.get("fit_err").and_then(|e| e.get(*k)).and_then(|x| x.as_f64())).fold(0.0f64, f64::max);
    if (ty == "reg" || ty == "vref") && vout_err > 0.1 {
        let note = format!("No live view: the fitted {ty} misses the vendor model's output voltage by {:.0} %. Simulate runs the vendor model.", vout_err * 100.0);
        *rec = json!({ "type": "", "class": "accurate-only", "params": {}, "note": note });
        return true;
    }
    let Some(p) = rec.get_mut("params").and_then(|p| p.as_object_mut()) else { return false };
    let num = |p: &Map<String, Value>, k: &str| p.get(k).and_then(|v| v.as_f64());
    let mut notes: Vec<String> = vec![];
    if ty == "opamp" {
        if let Some(g) = num(p, "gain").filter(|g| *g < 100.0) {
            let note = format!("Not an op-amp in the live view: the vendor model's open-loop gain is {g:.3} (a fixed-gain or instrumentation amplifier). Simulate runs the vendor model.");
            *rec = json!({ "type": "", "class": "accurate-only", "params": {}, "note": note });
            return true;
        }
        match num(p, "slew") {
            Some(s) if !s.is_finite() || s > 1e11 => {
                p.insert("slew".into(), json!(1e11));
                notes.push(format!("slew {s:.3e} V/s capped at 1e11 (the vendor model does not limit it)"));
            }
            Some(s) if s < 100.0 => {
                p.remove("slew");
                notes.push(format!("slew {s:.3e} V/s dropped (bench artefact)"));
            }
            _ => {}
        }
        if let Some(g) = num(p, "gbw").filter(|g| *g < 10.0 || *g > 1e11) {
            p.remove("gbw");
            notes.push(format!("gbw {g:.3e} Hz dropped (bench artefact)"));
        }
        if let Some(v) = num(p, "vos").filter(|v| v.abs() > 0.05) {
            p.remove("vos");
            notes.push(format!("vos {v:.3e} V dropped (more than 50 mV: bench artefact)"));
        }
    }
    if let Some(i) = num(p, "iq").filter(|i| !i.is_finite() || *i > 1.0 || *i < 0.0) {
        p.remove("iq");
        notes.push(format!("iq {i:.3e} A dropped (bench artefact)"));
    }
    if notes.is_empty() {
        return false;
    }
    let old = rec.get("note").and_then(|n| n.as_str()).unwrap_or("").to_string();
    rec["note"] = json!(format!("{old} Sanitised: {}.", notes.join(", ")).trim().to_string());
    true
}

/// 6 significant digits (keeps the shards small).
fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return if x.is_finite() { 0.0 } else { f64::MAX };
    }
    format!("{x:.5e}").parse().unwrap_or(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_failure_is_only_the_process_setup_statuses() {
        assert!(start_failure(Some(-1073741502)));
        // a real crash (access violation, heap corruption), a panic, a clean exit: the model's business
        for c in [Some(-1073741819), Some(-1073740940), Some(101), Some(0), None] {
            assert!(!start_failure(c), "{c:?}");
        }
    }

    /// A worker that dies with STATUS_DLL_INIT_FAILED is retried, and the job's reason does not blame the model.
    /// A job no worker could run (the program does not start) says nothing about the model: its outcome is marked, and
    /// `models validate` keeps the verdict stored before. It used to come back as a plain "broken" that replaced a stored
    /// "works" (the fault 340745739 fixed for PSpice).
    #[test]
    fn a_job_no_worker_ran_keeps_the_stored_verdict() {
        let o = PoolOpts { workers: 1, job_timeout: Duration::from_secs(5), program: "bs-no-such-worker-program".into(), args: vec![], recycle: 10 };
        let job = Job { id: "a".into(), mpn: "A".into(), kind: "opamp".into(), ty: "subckt".into(), path: "a.lib".into(), line: 1, pins: vec![], raw_failed: None, relax: 0, skip: Vec::new() };
        let mut got = vec![];
        run(vec![job], o, |out, _, _| got.push(out));
        assert_eq!(got.len(), 1);
        let v = serde_json::to_value(&got[0]).unwrap();
        assert_eq!(v["no_verdict"], serde_json::json!(true), "the outcome of a job no worker ran is marked: {v}");
        let works = serde_json::json!({"status": "works"});
        assert!(keeps_stored(Some(&works), &got[0]), "the stored verdict stays");
        // a real verdict replaces it, and with nothing stored the outcome is recorded
        assert!(!keeps_stored(Some(&works), &Outcome { status: "broken".into(), ..Default::default() }));
        assert!(!keeps_stored(None, &got[0]));
        // an encrypted model ngspice cannot run keeps a PSpice verdict only
        let enc = Outcome { status: "encrypted".into(), ..Default::default() };
        assert!(keeps_stored(Some(&serde_json::json!({"status": "works", "sim": "pspice"})), &enc));
        assert!(!keeps_stored(Some(&works), &enc));
    }

    #[cfg(windows)]
    #[test]
    fn a_worker_that_cannot_start_is_retried_and_does_not_mark_the_model() {
        let dir = std::env::temp_dir().join(format!("bs-pool-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("spawns.txt");
        let _ = std::fs::remove_file(&log);
        let o = PoolOpts {
            workers: 1,
            job_timeout: Duration::from_secs(20),
            program: "cmd".into(),
            args: vec!["/c".into(), "echo".into(), format!("x>>{}&", log.display()), "exit".into(), "-1073741502".into()],
            recycle: 10,
        };
        let job = Job { id: "a".into(), mpn: "A".into(), kind: "opamp".into(), ty: "subckt".into(), path: "a.lib".into(), line: 1, pins: vec![], raw_failed: None, relax: 0, skip: Vec::new() };
        let mut got = vec![];
        run(vec![job], o, |out, _, _| got.push(out));
        let spawns = std::fs::read_to_string(&log).unwrap().lines().count() as u32;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.len(), 1);
        assert!(got[0].reason.starts_with("No verdict"), "{}", got[0].reason);
        assert!(!got[0].reason.contains("crashed"), "{}", got[0].reason);
        assert_eq!(spawns, START_RETRIES + 1);
    }

    #[test]
    fn reap_does_not_wait_forever_for_a_process_that_will_not_exit() {
        // a process still running when reap's limit is up: reap returns after about the limit, not when it ends
        let mut c = if cfg!(windows) { Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn() } else { Command::new("sleep").arg("30").spawn() }.unwrap();
        let t0 = Instant::now();
        reap(&mut c, Duration::from_millis(300));
        assert!(t0.elapsed() < Duration::from_secs(5), "reap waited {:?}", t0.elapsed());
        // and it is terminated, not left behind holding memory
        assert!(matches!(c.try_wait(), Ok(Some(_))), "still running after reap");
        // and one that has exited is reaped at once
        let mut d = if cfg!(windows) { Command::new("cmd").args(["/C", "exit 0"]).spawn() } else { Command::new("true").spawn() }.unwrap();
        reap(&mut d, Duration::from_secs(10));
        assert!(matches!(d.try_wait(), Ok(Some(_))));
    }

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bs-models-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn records(ids: std::ops::Range<usize>) -> BTreeMap<String, Value> {
        ids.map(|i| (format!("{i:016x}"), json!({ "type": "npn", "params": { "is": 1e-14, "bf": i }, "class": "exact" }))).collect()
    }

    #[test]
    fn fits_are_kept_physical() {
        // HA5004 measured 3e242 V/s, an iq of 2.5e71 A, INA122 fitted as an op-amp with gain 5
        let mut a = json!({ "type": "opamp", "class": "approx", "params": { "gain": 9133.0, "gbw": 4e8, "slew": 2.99e242, "iq": 2.46e71, "vos": -0.003 }, "note": "fit" });
        assert!(sanitize_fit(&mut a));
        assert_eq!(a["params"]["slew"], json!(1e11));
        assert!(a["params"].get("iq").is_none() && a["params"]["vos"] == json!(-0.003));
        assert!(a["note"].as_str().unwrap().contains("Sanitised"), "{a}");
        assert!(!sanitize_fit(&mut a), "idempotent");
        let mut ina = json!({ "type": "opamp", "class": "approx", "params": { "gain": 5.1, "gbw": 3e5 }, "pinmap": [0, 1, 2, 3, 4] });
        assert!(sanitize_fit(&mut ina));
        assert_eq!(ina["class"], json!("accurate-only"));
        assert!(ina.get("pinmap").is_none());
        let mut ok = json!({ "type": "opamp", "class": "approx", "params": { "gain": 2e5, "gbw": 1e7, "slew": 4.5e6, "iq": 5e-4, "vos": 3e-4 } });
        assert!(!sanitize_fit(&mut ok));
        let mut reg = json!({ "type": "reg", "class": "approx", "params": { "vset": 1.04, "vdo": 11.2 }, "fit_err": { "vout": 0.87, "rout": 0.33 }, "pinmap": [0, 1, 2] });
        assert!(sanitize_fit(&mut reg));
        assert_eq!(reg["class"], json!("accurate-only"));
        let mut reg_ok = json!({ "type": "reg", "class": "approx", "params": { "vset": 5.0 }, "fit_err": { "vout": 0.02, "vdo": 1.2 } });
        assert!(!sanitize_fit(&mut reg_ok));
    }

    #[test]
    fn sharded_records_survive_a_partial_rewrite() {
        let d = tmp_dir("shards");
        let all = records(0..50);
        let names = write_shards_max(&d, "npn", &all, Map::new(), 400).unwrap();
        assert!(names.len() > 1 && names[0] == "npn-1.json", "{names:?}");
        assert!(!d.join("npn.json").exists());
        let back = load_shards(&d, "npn");
        assert_eq!(back, all);
        // a later run reruns a few ids and merges them into what is stored (cli::validate)
        let mut merged = load_shards(&d, "npn");
        merged.extend(records(48..53));
        write_shards_max(&d, "npn", &merged, Map::new(), 400).unwrap();
        assert_eq!(load_shards(&d, "npn").len(), 53);
        // back to one file: the old shards go
        write_shards_max(&d, "npn", &records(0..3), Map::new(), MAX_SHARD).unwrap();
        assert!(d.join("npn.json").exists() && !d.join("npn-1.json").exists());
        assert_eq!(load_shards(&d, "npn").len(), 3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_hung_probe_is_skipped_on_the_rerun_once() {
        let job = Job { id: "a".into(), mpn: "A".into(), kind: "opamp".into(), ty: "subckt".into(), path: Default::default(), line: 1, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let out = Outcome { status: "broken".into(), hang: "[\"vp\"]".into(), dead: true, ..Default::default() };
        let j2 = hang_rerun(&job, &out).expect("rerun");
        assert_eq!(j2.skip, vec!["[\"vp\"]".to_string()]);
        // the same probe hanging again (or no probe named) ends the job
        assert!(hang_rerun(&j2, &out).is_none());
        assert!(hang_rerun(&job, &Outcome { status: "broken".into(), ..Default::default() }).is_none());
        // a pass is never rerun
        assert!(hang_rerun(&job, &Outcome { status: "works".into(), hang: "x".into(), ..Default::default() }).is_none());
    }

    #[test]
    fn a_swing_sweep_hang_on_the_raw_text_gets_one_more_raw_run_after_the_converted_deck() {
        let mut job = Job { id: "a".into(), mpn: "NCS2008".into(), kind: "opamp".into(), ty: "subckt".into(), path: Default::default(), line: 1, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let broken = Outcome { id: "a".into(), status: "broken".into(), reason: "No pin order makes a buffer.".into(), ..Default::default() };
        // no raw failure recorded: nothing to rerun
        assert!(raw_again_rerun(&job, &broken).is_none());
        job.raw_failed = Some(("ngspice (swing bench, raw text) failed fatally: ngspice did not finish within 20 s.".into(), String::new(), String::new()));
        let j2 = raw_again_rerun(&job, &broken).expect("rerun");
        assert!(j2.skip.iter().any(|s| s == RAW_AGAIN));
        assert!(j2.raw_failed.is_some(), "the reason stays: the op-amp code reads the narrow sweep from it");
        // once only, and not for a pass or another kind
        assert!(raw_again_rerun(&j2, &broken).is_none());
        assert!(raw_again_rerun(&job, &Outcome { status: "converted".into(), ..Default::default() }).is_none());
        let mut reg = job.clone();
        reg.kind = "regulator".into();
        assert!(raw_again_rerun(&reg, &broken).is_none());
        // a crash in another bench is not a swing-sweep hang
        let mut other = job.clone();
        other.raw_failed = Some(("ngspice (openloop bench, raw text) failed fatally: ngspice did not finish within 20 s.".into(), String::new(), String::new()));
        assert!(raw_again_rerun(&other, &broken).is_none());
        // the raw run failing too keeps the converted-deck outcome and adds why
        let fb = Mutex::new(std::collections::HashMap::new());
        fb.lock().unwrap().insert("a".to_string(), broken.clone());
        let again = Outcome { id: "a".into(), status: "broken".into(), reason: "hung again".into(), ..Default::default() };
        let s = settle(&fb, &j2, again.clone());
        assert!(s.reason.starts_with("No pin order makes a buffer.") && s.reason.contains("hung again"), "{}", s.reason);
        // a pass of the raw run replaces it
        fb.lock().unwrap().insert("a".to_string(), broken);
        assert_eq!(settle(&fb, &j2, Outcome { id: "a".into(), status: "works".into(), ..Default::default() }).status, "works");
    }

    /// A poisoned pool lock must not stop the pool: the fallback map is only changed by whole inserts/removes, so a
    /// panic elsewhere cannot leave it structurally invalid and the recovered guard still settles the job.
    #[test]
    fn a_poisoned_fallback_lock_still_settles_the_job() {
        let fb = Mutex::new(std::collections::HashMap::new());
        let broken = Outcome { id: "a".into(), status: "broken".into(), reason: "the converted deck gave no verdict".into(), ..Default::default() };
        fb.lock().unwrap().insert("a".to_string(), broken);
        // poison it the way a panic in a pool thread does: the guard drops during unwinding and the map stays valid
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = fb.lock().unwrap();
            panic!("a pool worker panicked while holding the fallback map");
        }));
        assert!(poisoned.is_err(), "the lock is poisoned");
        let mut job = Job { id: "a".into(), mpn: "A".into(), kind: "opamp".into(), ty: "subckt".into(), path: "a.lib".into(), line: 1, pins: vec![], raw_failed: None, relax: 0, skip: Vec::new() };
        job.skip.push(RAW_AGAIN.into());
        let out = settle(&fb, &job, Outcome { id: "a".into(), status: "broken".into(), reason: "hung again".into(), ..Default::default() });
        assert!(out.reason.starts_with("the converted deck gave no verdict") && out.reason.contains("hung again"), "{}", out.reason);
    }
}

#[cfg(test)]
mod repo_relative_tests {
    #[test]
    fn status_paths_start_at_the_repo() {
        let r = super::repo_relative("`XOR` is used but defined nowhere in C:/Users/someone/Documents/BetterSPICE/library/raw/a.lib or its includes.");
        assert_eq!(r, "`XOR` is used but defined nowhere in library/raw/a.lib or its includes.");
        assert_eq!(super::repo_relative("/home/u/bs/sources/models/x.lib:4"), "sources/models/x.lib:4");
        assert_eq!(super::repo_relative(r"C:\U\library\x.lib"), r"library\x.lib");
        assert_eq!(super::repo_relative("kept relative: library/raw/a.lib"), "kept relative: library/raw/a.lib");
    }
}
