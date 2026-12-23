//! MCP tasks (tracker item M1): long tool calls run in the background.
//!
//! Tests first, through a real `bspice mcp` child on stdio (newline-delimited JSON-RPC 2.0). Every case below drives the
//! server the way an MCP host does: `initialize`, `tools/list`, a plain `tools/call`, a `tools/call` carrying
//! `params.task`, then `tasks/get`, `tasks/result`, `tasks/cancel`. On 619def840 the capability and the methods do not
//! exist, so every case fails; they are the red-first proof for W125-m1-build.
//!
//! # The wire contract (W125-m1-build implements exactly this)
//!
//! The spec is the MCP 2025-11-25 specification, "Tasks" (experimental).
//! Where that page leaves a choice open, the choice is written here and asserted by a test. Nothing else about the
//! server changes: a client that never sends `task` sees today's behaviour and today's results.
//!
//! ## 1. Capabilities (`initialize`)
//!
//! The result carries `capabilities.tasks`:
//!
//! ```json
//! {"capabilities": {"tasks": {"cancel": {}, "requests": {"tools": {"call": {}}}}}}
//! ```
//!
//! - `cancel` is declared (an empty object) and `requests` is exactly `{"tools": {"call": {}}}`: the spec says
//!   `requests` is exhaustive, and this server supports tasks for `tools/call` only (no sampling, no elicitation).
//! - `tasks.list` is **absent**: stdio has no auth context, so the server cannot tell requestors apart and the spec
//!   says a receiver that cannot identify requestors SHOULD NOT declare it.
//! - `server/discover` (the modern 2026-07-28 era) reports the same object through the same `server_capabilities`;
//!   these tests do not assert the modern era.
//!
//! `tools/list` marks the tools that may be task-augmented with `execution.taskSupport: "optional"`. Exactly these
//! eight: `fmea`, `get_derating`, `get_report`, `run_analysis`, `simulate`, `temp_sweep`, `tolerance`, `verify_circuit`
//! (the tools that can run long: a transient, a Monte Carlo, a multi-corner sweep, a single-fault failure analysis of up
//! to 2,000 runs, an ngspice comparison, a report or a derating that runs its own analyses). Every other tool carries no
//! `execution` object or `taskSupport: "forbidden"`; none is `"required"` (an old client that never sends `task` keeps
//! working; the spec forbids asking it for a task).
//!
//! ## 2. Creating a task (`tools/call` with `params.task`)
//!
//! Request (the normal request plus `task`; `ttl` in ms, optional):
//!
//! ```json
//! {"jsonrpc":"2.0","id":7,"method":"tools/call",
//!  "params":{"name":"tolerance","arguments":{...},"task":{"ttl":60000}}}
//! ```
//!
//! Reply, as soon as the task exists and long before the tool finishes (CreateTaskResult):
//!
//! ```json
//! {"jsonrpc":"2.0","id":7,"result":{"task":{
//!   "taskId":"786512e2-9e0d-44bd-8f29-789f320fe840",
//!   "status":"working",
//!   "statusMessage":"The tolerance run is now in progress.",
//!   "createdAt":"2026-12-08T20:40:00Z",
//!   "lastUpdatedAt":"2026-12-08T20:40:00Z",
//!   "ttl":60000,
//!   "pollInterval":100}}}
//! ```
//!
//! - The result is a CreateTaskResult (`result.task`), never the tool's own CallToolResult. The tool runs on a worker
//!   thread, not in the request: a `tolerance` that takes seconds answers in milliseconds.
//! - `taskId`: a lowercase UUID v4 string (36 characters, version nibble 4, RFC 4122 variant, at least 122 random bits
//!   from the OS). Unique per task for the life of the server.
//! - `status`: `"working"` while the work is not done. A tool that fails at once (`tolerance` with an unknown
//!   analysis) may already be `failed` when the reply is written: the reply carries the task as it is, and a case never
//!   relies on `working` here unless its workload is seconds long.
//! - `statusMessage`: one short sentence for the model (optional on `working`, required on `failed`).
//! - `createdAt`, `lastUpdatedAt`: ISO 8601 UTC, `YYYY-MM-DDTHH:MM:SSZ`. `createdAt` is when the task was accepted;
//!   `lastUpdatedAt` changes only on a status change (a `tasks/get` poll does not touch it and does not extend the ttl).
//! - `ttl`: the granted ttl in milliseconds, echoed from the request when it is within the cap. Absent from the request:
//!   the default (10 minutes). Larger than the cap (1 hour): the cap. There is no minimum clamp above the requested
//!   value (`{"ttl":200}` grants 200), so a short-lived task can really expire. `ttl` is never null here.
//! - `pollInterval`: a positive number of milliseconds (100 is a good value); the client may poll slower.
//! - `result._meta["io.modelcontextprotocol/model-immediate-response"]` is optional and not asserted.
//! - A `task` on a tool that is not `optional` is refused with JSON-RPC `-32601` and no task is created; an unknown tool
//!   stays `-32602` as today; a malformed `task` object is `-32602`. These tests assert the `-32601` case.
//!
//! ## 3. `tasks/get`
//!
//! Request `{"method":"tasks/get","params":{"taskId":"<id>"}}`; reply `{"result":{"task": Task}}`. (The page says
//! "the Task object"; this server wraps it as `task`, like CreateTaskResult, so a client reads `result.task`.)
//!
//! - The Task has the fields above; `status` moves `working -> completed | failed | cancelled`, and no further
//!   transition leaves a terminal status.
//! - Unknown, malformed or expired `taskId`: JSON-RPC error `-32602` (`Failed to retrieve task: Task not found` or
//!   `Task has expired`; the code is what matters).
//! - Polling is cheap: it does not create work, change the task, or extend its ttl.
//!
//! ## 4. `tasks/result`
//!
//! Request `{"method":"tasks/result","params":{"taskId":"<id>"}}`; reply `{"result": CallToolResult, "_meta": ...}`.
//!
//! - `result` is exactly what the same `tools/call` without `task` would have returned: the same `content` array and
//!   the same `isError`, byte for byte (the same seed gives the same numbers). No `task` wrapper.
//! - It MUST block while the task is `working`; the reply arrives when the work is done. A `failed` task (the tool
//!   returned a CallToolResult with `isError: true`) returns that stored result.
//! - The reply's `result` carries `_meta: {"io.modelcontextprotocol/related-task": {"taskId": "<id>"}}` (the only
//!   property these tests require in `_meta`; extra keys are allowed).
//! - Unknown or expired `taskId`: `-32602`. After a cancel the page is silent: this server may answer `-32602` (no
//!   result exists); nothing asserts it here.
//!
//! ## 5. `tasks/cancel`
//!
//! Request `{"method":"tasks/cancel","params":{"taskId":"<id>"}}`; reply `{"result":{"task": Task}}` with
//! `status: "cancelled"`.
//!
//! - A `working` task becomes `cancelled` before the reply, the work is asked to stop (a cooperative flag: the
//!   tolerance pool checks it between runs), and the task stays `cancelled` even if the work would have finished
//!   later. Cancelling never deletes the task: `tasks/get` keeps answering until the ttl expires.
//! - A terminal task (`completed`, `failed`, `cancelled`) is refused with `-32602`
//!   (`Cannot cancel task: already in terminal status 'completed'`) and keeps its status.
//! - Unknown or expired `taskId`: `-32602`.
//!
//! ## 6. Notifications
//!
//! On every status change the server sends
//! `{"jsonrpc":"2.0","method":"notifications/tasks/status","params": Task}`: `params` is the Task object itself
//! (same fields as `tasks/get`), and it carries no related-task `_meta` (the spec says SHOULD NOT). The status
//! notifications for a task include `working` at the start and its terminal status at the end. The page marks this
//! notification MAY; this plan sends it, and these tests require it. A notification is not a reply: it has no `id`.
//! The `progressToken` of the original request stays valid for the whole life of the task (not asserted here).
//!
//! ## 7. Everything else stays as it is
//!
//! A plain `tools/call` (no `task`) answers exactly as before, and it is answered while tasks run: the main loop keeps
//! reading stdin, task threads do their work, and stdout writes are serialised. This test asserts a plain
//! `get_circuit` and a plain `simulate` answer while a long task is `working`.
//!
//! ## Limits W125 builds (documented in docs/AGENT_API.md, not all asserted here)
//!
//! - At most 4 tasks run at once; the 5th creation is refused with a clear JSON-RPC error (not asserted here: it needs
//!   four heavy runs; W126-m1-tests may cover it).
//! - Maximum ttl 1 hour, default 10 minutes; expired tasks and their results are purged.
//! - At most a bounded number of finished tasks are kept (the oldest are dropped first; a dropped task answers -32602
//!   like an expired one), so a client creating many short tasks cannot grow the table and the retained results without
//!   limit (case 7).
//! - A task takes a snapshot of the open document when it is created and never writes the session's document or last
//!   result; `tolerance`, `simulate` and the other optional tools only read it. (Not asserted here: a doc swap during a
//!   run is a race; W126 may cover it.)
//! - Stdio has no auth context: task ids are the only handle, hence secure ids and no `tasks/list`. The limitation is
//!   written in docs/AGENT_API.md.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The tools `tools/list` must mark `execution.taskSupport: "optional"`, and no others (see the contract, section 1).
const OPTIONAL_TOOLS: [&str; 8] = ["fmea", "get_derating", "get_report", "run_analysis", "simulate", "temp_sweep", "tolerance", "verify_circuit"];
/// Largest ttl the server may grant (1 hour), from the contract.
const MAX_TTL_MS: u64 = 3_600_000;
/// A plain run of [`long_args`] must take at least this long, or the case cannot tell a background task from a blocking
/// call: it fails loudly with the measured time and the fix (raise `LONG_RUNS`).
const MIN_RUN: Duration = Duration::from_millis(600);
/// Longest wait for any answer: a hung child fails the case instead of hanging the suite (each MCP child stays under
/// 120 s).
const LIMIT: Duration = Duration::from_secs(120);
/// Monte Carlo runs in one long task. With `stop: 25m` and `maxStep: 1u` (25 000 steps a run) this is about 1.5 s of
/// work in the dev profile, where the child binary is unoptimised, and about 0.12 s in the quick profile the tiers run;
/// the plain run must stay above [`MIN_RUN`], so the dev profile runs 60 and the quick profile 480.
const LONG_RUNS: u64 = if cfg!(debug_assertions) { 60 } else { 480 };
/// The `fmea` stop of the fixture (see case 9): 250 ms in the dev profile, about a second for the whole call; 2 s in the
/// quick profile the tiers run (about 5x faster), so the plain call stays above [`MIN_RUN`] there too.
const FMEA_STOP: &str = if cfg!(debug_assertions) { "250m" } else { "2000m" };
/// One case at a time: the timing cases compare a task's answer time with the plain run time, and several children
/// computing at once on a loaded machine would make those numbers noisy.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bspice"))
}

/// A fresh folder for one case: config (user parts library), examples and the working directory all live in it. The
/// child never reaches a running app: `BSPICE_HEADLESS=1` and a port nothing listens on.
fn sandbox(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-mcp-tasks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for sub in ["config/BetterSPICE/parts", "examples", "work"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    d
}

/// A 1 kHz square, 1 V, into a 1 k / 100 nF low-pass with 5 % / 10 % parts: the transient a Monte Carlo repeats.
fn square_rc() -> Value {
    json!({"bsc": 1, "name": "square-rc", "parts": [
        {"id": "V1", "type": "vpulse", "pins": [[0, 0], [0, 10]], "p": {"v1": -1, "v2": 1, "delay": 0, "rise": 20e-9, "fall": 20e-9, "width": 0.5e-3, "period": 1e-3}},
        {"id": "R1", "type": "res", "pins": [[0, 0], [10, 0]], "p": {"r": 1000, "tol": 5}},
        {"id": "C1", "type": "cap", "pins": [[10, 0], [10, 10]], "p": {"c": 100e-9, "tol": 10}},
        {"id": "G", "type": "gnd", "pins": [[0, 10]]}],
      "wires": [[10, 10, 0, 10]], "labels": [{"name": "OUT", "at": [10, 0]}], "probes": []})
}

/// A 10 V source into two 1 k parts: a quick operating-point Monte Carlo.
fn divider() -> Value {
    json!({"bsc": 1, "name": "div", "parts": [
        {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 10]], "p": {"v": 10}},
        {"id": "R1", "type": "res", "pins": [[0, 0], [10, 0]], "p": {"r": 1000}},
        {"id": "R2", "type": "res", "pins": [[10, 0], [10, 10]], "p": {"r": 1000}},
        {"id": "G", "type": "gnd", "pins": [[0, 10]]}],
      "wires": [[10, 10, 0, 10]], "labels": [{"name": "OUT", "at": [10, 0]}], "probes": []})
}

fn vout() -> Value {
    json!([{"name": "Vout", "kind": "final", "signal": "V(OUT)"}])
}

/// A tolerance run long enough to see the task work (the two calls in a case are the same workload with the same seed).
fn long_args() -> Value {
    json!({"analysis": "tran", "mode": "mc", "runs": LONG_RUNS, "seed": 7, "stop": "25m", "maxStep": "1u", "measurements": vout()})
}

/// A tolerance run that finishes almost at once: for the "cancel a completed task" and "ttl expiry" cases.
fn short_args() -> Value {
    json!({"analysis": "op", "mode": "mc", "runs": 6, "seed": 3, "measurements": vout()})
}

/// A `bspice mcp` child on stdio, with a reader thread so every wait has a limit and status notifications are kept.
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    id: i64,
    /// The `initialize` reply, for the capability case.
    init: Value,
    /// `params` of every `notifications/tasks/status` the child sent, in the order it sent them.
    statuses: Vec<Value>,
    /// The child has been reaped (so `Drop` must not kill it again).
    reaped: bool,
}

impl Mcp {
    fn start(name: &str) -> Mcp {
        let dir = sandbox(name);
        let cfg = dir.join("config");
        let mut child = Command::new(bin())
            .arg("mcp")
            .env("BSPICE_PORT", "1")
            .env("BSPICE_HEADLESS", "1")
            .env("BSPICE_PSPICE", "off")
            .env("BSPICE_AGENT_TOKEN", dir.join("agent-token"))
            .env("BSPICE_EXAMPLES", dir.join("examples"))
            .env("APPDATA", &cfg)
            .env("XDG_CONFIG_HOME", &cfg)
            .current_dir(dir.join("work"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(l) => {
                        if tx.send(l).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        let mut m = Mcp { child, stdin: Some(stdin), lines, id: 0, init: Value::Null, statuses: vec![], reaped: false };
        let init = m.rpc("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "mcp-tasks-test", "version": "0"}}));
        assert_eq!(init["result"]["serverInfo"]["name"], "bspice", "the child must be the bspice mcp server: {init}");
        m.init = init;
        m.notify("notifications/initialized", json!({}));
        m
    }

    /// A message with no id: never answered.
    fn notify(&mut self, method: &str, params: Value) {
        let stdin = self.stdin.as_mut().expect("the child's stdin is open");
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "method": method, "params": params})).unwrap();
        stdin.flush().unwrap();
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.rpc_within(method, params, LIMIT)
    }

    fn rpc_within(&mut self, method: &str, params: Value, limit: Duration) -> Value {
        self.id += 1;
        let id = self.id;
        {
            let stdin = self.stdin.as_mut().expect("the child's stdin is open");
            writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
            stdin.flush().unwrap();
        }
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Ok(l) => l,
                Err(_) => panic!("bspice mcp did not answer `{method}` (id {id}) within {limit:?}: the request hangs"),
            };
            let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bspice mcp wrote a line that is not JSON ({e}): {line}"));
            if is_status_notification(&v) {
                self.statuses.push(v["params"].clone());
                continue;
            }
            if v.get("id").and_then(Value::as_i64) == Some(id) {
                return v;
            }
            if v.get("id").map(|x| !x.is_null()).unwrap_or(false) {
                panic!("bspice mcp answered id {} while `{method}` (id {id}) was pending: {v}", v["id"]);
            }
            // any other notification (a log message, a progress note) is not part of this contract: drop it
        }
    }

    /// The `result` of a call that must not fail.
    fn result(&mut self, method: &str, params: Value) -> Value {
        let r = self.rpc(method, params);
        assert!(r.get("error").is_none(), "`{method}` failed: {r}");
        r["result"].clone()
    }

    /// The code and message of a call that must be refused with a JSON-RPC error.
    fn error(&mut self, method: &str, params: Value) -> (i64, String) {
        let r = self.rpc(method, params);
        let code = r.pointer("/error/code").and_then(Value::as_i64).unwrap_or_else(|| panic!("`{method}` had to be refused with a JSON-RPC error, got: {r}"));
        (code, r.pointer("/error/message").and_then(Value::as_str).unwrap_or("").to_string())
    }

    /// A task-augmented `tools/call`: the reply must be a CreateTaskResult, and its Task is checked.
    fn create_task(&mut self, tool: &str, args: Value, task: Value) -> Value {
        let r = self.rpc("tools/call", json!({"name": tool, "arguments": args, "task": task}));
        assert!(r.get("error").is_none(), "the task-augmented `{tool}` call was refused: {r}");
        let result = r.get("result").unwrap_or_else(|| panic!("the task-augmented `{tool}` call has no result: {r}"));
        let t = result.get("task").cloned().unwrap_or_else(|| {
            panic!("no CreateTaskResult: `{tool}` with `task` returned something else (is the task feature missing?): {r}")
        });
        assert!(result.get("content").is_none() && result.get("isError").is_none(), "a CreateTaskResult is not the tool result: {r}");
        check_task(&t, "CreateTaskResult");
        assert!(
            matches!(t["status"].as_str(), Some("working" | "completed" | "failed" | "cancelled")),
            "the CreateTaskResult names an unknown task status: {t}"
        );
        t
    }

    /// The Task of `tasks/get`.
    fn task(&mut self, id: &str) -> Value {
        let r = self.rpc("tasks/get", json!({"taskId": id}));
        assert!(r.get("error").is_none(), "tasks/get {id} failed: {r}");
        r.pointer("/result/task").unwrap_or_else(|| panic!("tasks/get has no result.task (the contract wraps the Task as `task`): {r}")).clone()
    }

    fn status(&mut self, id: &str) -> String {
        let t = self.task(id);
        t["status"].as_str().unwrap_or_else(|| panic!("the task has no string status: {t}")).to_string()
    }

    /// Poll `tasks/get` until the status is one of `want`; returns every Task seen, in order.
    fn wait_status(&mut self, id: &str, want: &[&str], limit: Duration) -> Vec<Value> {
        let deadline = Instant::now() + limit;
        let mut seen: Vec<Value> = Vec::new();
        loop {
            let t = self.task(id);
            let st = t["status"].as_str().unwrap_or("").to_string();
            assert!(matches!(st.as_str(), "working" | "completed" | "failed" | "cancelled"), "unknown task status `{st}`: {t}");
            assert_eq!(t["taskId"], id, "tasks/get names the task asked for: {t}");
            let terminal = matches!(st.as_str(), "completed" | "failed" | "cancelled");
            seen.push(t);
            if want.contains(&st.as_str()) {
                return seen;
            }
            assert!(!terminal, "the task reached `{st}` while the case waited for {want:?}: {seen:?}");
            assert!(Instant::now() < deadline, "the task is still `{st}` after {limit:?}: {seen:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Read whatever the child wrote that no request waits for (status notifications), for up to `wait`.
    fn drain_notifications(&mut self, wait: Duration) {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Ok(l) => l,
                Err(_) => return,
            };
            let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bspice mcp wrote a line that is not JSON ({e}): {line}"));
            if is_status_notification(&v) {
                self.statuses.push(v["params"].clone());
            }
        }
    }

    fn status_notifications_for(&self, id: &str) -> Vec<Value> {
        self.statuses.iter().filter(|p| p["taskId"] == id).cloned().collect()
    }

    /// Close stdin: the server answers EOF by exiting 0. A child that outlives its stdin by 10 s is killed and the case
    /// fails (a task thread that never ends keeps the process alive).
    fn finish(mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match self.child.try_wait().unwrap() {
                Some(st) => {
                    self.reaped = true;
                    assert!(st.success(), "bspice mcp exited with {st} after its stdin closed");
                    return;
                }
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                None => panic!("bspice mcp did not exit within 10 s of its stdin closing"),
            }
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn is_status_notification(v: &Value) -> bool {
    v.get("method").and_then(Value::as_str) == Some("notifications/tasks/status")
}

/// The JSON body inside a tool result's `<untrusted-data ...>` marker.
fn data_object(result: &Value) -> Value {
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("the tool result carries no text block: {result}"));
    let body = text.strip_prefix("<untrusted-data").and_then(|r| r.split_once('\n')).map(|(_, r)| r).unwrap_or(text);
    let body = body.strip_suffix("</untrusted-data>").unwrap_or(body).trim_end_matches('\n');
    serde_json::from_str(body).unwrap_or_else(|e| panic!("the tool result is not the JSON of the data marker ({e}): {}", clip(text)))
}

fn clip(s: &str) -> String {
    let mut t: String = s.chars().take(600).collect();
    if t.len() < s.len() {
        t.push_str(" ...");
    }
    t
}

/// Drop the related-task `_meta` from a `tasks/result` reply so it can be compared with the plain result.
fn without_meta(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("_meta");
    }
    v
}

/// The Task fields every Task object must carry (contract sections 2, 3, 6).
fn check_task(t: &Value, what: &str) {
    let id = t["taskId"].as_str().unwrap_or_else(|| panic!("{what}: the Task has no string taskId: {t}"));
    check_task_id(id, what);
    assert!(t["status"].is_string(), "{what}: the Task has no string status: {t}");
    for field in ["createdAt", "lastUpdatedAt"] {
        let s = t[field].as_str().unwrap_or_else(|| panic!("{what}: the Task has no string {field}: {t}"));
        let ts = iso_epoch(s).unwrap_or_else(|| panic!("{what}: {field} is not ISO 8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`): {s:?}"));
        let now = now_epoch();
        assert!((now - ts).abs() <= 600, "{what}: {field} is {s}, not the clock of this run (now {now}): {t}");
    }
    let created = iso_epoch(t["createdAt"].as_str().unwrap()).unwrap();
    let updated = iso_epoch(t["lastUpdatedAt"].as_str().unwrap()).unwrap();
    assert!(updated >= created, "{what}: lastUpdatedAt is before createdAt: {t}");
    let ttl = t["ttl"].as_u64().unwrap_or_else(|| panic!("{what}: ttl must be a number of milliseconds (never null here): {t}"));
    assert!(ttl > 0 && ttl <= MAX_TTL_MS, "{what}: ttl {ttl} ms is outside 1..={MAX_TTL_MS}: {t}");
    let poll = t["pollInterval"].as_u64().unwrap_or_else(|| panic!("{what}: pollInterval must be a number of milliseconds: {t}"));
    assert!(poll > 0, "{what}: pollInterval must be positive: {t}");
}

/// A task id is a UUID v4: 36 characters, version 4, RFC 4122 variant (122+ random bits).
fn check_task_id(id: &str, what: &str) {
    let b = id.as_bytes();
    let mut shape = b.len() == 36;
    for (i, &c) in b.iter().enumerate() {
        let want_dash = matches!(i, 8 | 13 | 18 | 23);
        shape &= if want_dash { c == b'-' } else { c.is_ascii_hexdigit() };
    }
    assert!(shape, "{what}: taskId is not a UUID string: {id:?}");
    assert_eq!(b[14], b'4', "{what}: taskId is not version 4 (122 random bits from the OS): {id}");
    assert!(matches!(b[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B'), "{what}: taskId has no RFC 4122 variant: {id}");
}

fn now_epoch() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(_) => 0,
    }
}

/// Seconds since the Unix epoch of an ISO 8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS`, optional fraction, `Z`).
fn iso_epoch(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || !s.ends_with('Z') {
        return None;
    }
    let num = |at: usize, n: usize| -> Option<i64> {
        let t = s.get(at..at + n)?;
        if !t.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        t.parse().ok()
    };
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hour, minute, second) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // days_from_civil (Howard Hinnant): days since 1970-01-01 from a proleptic Gregorian date
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// 1. `initialize` advertises tasks (cancel and tools.call, no list) and the optional tools are marked, the rest are not.
#[test]
fn initialize_advertises_tasks_and_the_optional_tools() {
    let _serial = serial();
    let mut m = Mcp::start("caps");
    let caps = m.init["result"]["capabilities"].clone();
    let tasks = caps.get("tasks").unwrap_or_else(|| panic!("initialize does not advertise capabilities.tasks: {caps}"));
    assert!(tasks.get("cancel").map(Value::is_object).unwrap_or(false), "capabilities.tasks.cancel is missing (a client cannot know it may cancel): {tasks}");
    let requests = tasks.get("requests").unwrap_or_else(|| panic!("capabilities.tasks.requests is missing (a client cannot know tools/call may be a task): {tasks}"));
    assert_eq!(requests, &json!({"tools": {"call": {}}}), "capabilities.tasks.requests must be exactly tools.call (the spec says requests is exhaustive): {requests}");
    assert!(tasks.get("list").is_none(), "tasks.list must not be declared on stdio (no auth context to scope it; the spec says SHOULD NOT): {tasks}");

    let tools = m.result("tools/list", json!({}));
    let list = tools.get("tools").and_then(Value::as_array).unwrap_or_else(|| panic!("tools/list has no tools array: {tools}"));
    let mut optional: Vec<&str> = Vec::new();
    for t in list {
        let name = t["name"].as_str().unwrap_or_else(|| panic!("a tool has no name: {t}"));
        let support = t.pointer("/execution/taskSupport").and_then(Value::as_str);
        assert_ne!(support, Some("required"), "`{name}` must not require a task: an old client that never sends `task` has to keep working (the spec forbids asking it for one): {t}");
        match support {
            Some("optional") => optional.push(name),
            None | Some("forbidden") => {}
            other => panic!("`{name}`: execution.taskSupport is {other:?}, which is neither \"optional\" nor absent/\"forbidden\": {t}"),
        }
    }
    optional.sort_unstable();
    let mut want = OPTIONAL_TOOLS.to_vec();
    want.sort_unstable();
    assert_eq!(optional, want, "the tools that may be task-augmented are exactly {OPTIONAL_TOOLS:?}: the tools that can run long. tools/list marks {optional:?}");
    assert!(list.iter().any(|t| t["name"] == "get_circuit"), "tools/list lost get_circuit; the forbidden-tool case needs a short tool");
    m.finish();
}

/// 2. A task-augmented `tolerance` answers at once with a CreateTaskResult; `tasks/get` goes working -> completed;
///    `tasks/result` is the plain call's result byte for byte, with the related-task `_meta`; the status notifications
///    name the same task.
#[test]
fn a_task_returns_at_once_and_its_result_is_the_plain_answer() {
    let _serial = serial();
    let mut m = Mcp::start("create");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": square_rc()}}));

    let plain_start = Instant::now();
    let plain = m.result("tools/call", json!({"name": "tolerance", "arguments": long_args()}));
    let plain_time = plain_start.elapsed();
    assert!(plain.get("isError").is_none(), "the plain tolerance call failed: {plain}");
    let plain_data = data_object(&plain);
    assert_eq!(plain_data["runs"], LONG_RUNS, "the plain call ran the Monte Carlo: {plain_data}");
    assert!(
        plain_time >= MIN_RUN,
        "the workload runs in {plain_time:?}, under MIN_RUN {MIN_RUN:?}: a blocking call and a background task cannot be told apart. Raise LONG_RUNS."
    );

    let create_start = Instant::now();
    let reply = m.rpc("tools/call", json!({"name": "tolerance", "arguments": long_args(), "task": {"ttl": 60000}}));
    let create_time = create_start.elapsed();
    assert!(reply.get("error").is_none(), "the task-augmented tolerance call was refused: {reply}");
    let result = reply.get("result").unwrap_or_else(|| panic!("the task-augmented call has no result: {reply}"));
    assert!(result.get("content").is_none(), "a task-augmented call must answer with a CreateTaskResult, not the tool result (is the task feature missing?): {reply}");
    let task = result.get("task").unwrap_or_else(|| panic!("no CreateTaskResult: the result has no `task` object: {reply}")).clone();
    check_task(&task, "CreateTaskResult");
    assert_eq!(task["status"], "working", "a new task is working: {task}");
    assert_eq!(task["ttl"], 60000, "the granted ttl is the requested 60000 ms: {task}");
    assert!(
        create_time * 3 < plain_time && create_time < Duration::from_secs(2),
        "the CreateTaskResult took {create_time:?} while the plain run takes {plain_time:?}: the call had to answer long before the work ends"
    );
    let id = task["taskId"].as_str().unwrap().to_string();

    // the tool did not run inside the request: the task is working right after the CreateTaskResult
    let first = m.task(&id);
    assert_eq!(first["status"], "working", "the task must be working right after the CreateTaskResult (with a run of {plain_time:?}): {first}");
    let seen = m.wait_status(&id, &["completed"], LIMIT);
    for t in &seen[..seen.len() - 1] {
        assert_eq!(t["status"], "working", "a task goes working -> completed without going back; it was {t}");
    }
    let done = seen.last().unwrap();
    assert_eq!(done["status"], "completed", "the task completes: {done}");
    assert_eq!(done["taskId"], id);

    let reply = m.rpc("tasks/result", json!({"taskId": id}));
    assert!(reply.get("error").is_none(), "tasks/result failed: {reply}");
    let got = reply["result"].clone();
    let meta = got.get("_meta").unwrap_or_else(|| panic!("tasks/result carries no `_meta` (the related-task metadata): {got}"));
    assert_eq!(meta["io.modelcontextprotocol/related-task"]["taskId"], id, "the related-task metadata names the task: {meta}");
    assert_eq!(
        serde_json::to_string(&without_meta(got)).unwrap(),
        serde_json::to_string(&plain).unwrap(),
        "tasks/result must be exactly what the plain call returned, byte for byte (same seed, same arguments)"
    );

    // notifications/tasks/status on each transition, params = the Task, no related-task _meta
    m.drain_notifications(Duration::from_millis(500));
    let notices = m.status_notifications_for(&id);
    assert!(!notices.is_empty(), "no notifications/tasks/status for task {id}: the plan sends one on each transition");
    for n in &notices {
        check_task(n, "notifications/tasks/status params");
        assert_eq!(n["taskId"], id, "the notification names the task: {n}");
        assert!(
            n.get("_meta").and_then(|m| m.get("io.modelcontextprotocol/related-task")).is_none(),
            "a status notification carries no related-task _meta (the spec says SHOULD NOT): {n}"
        );
    }
    let states: Vec<&str> = notices.iter().filter_map(|n| n["status"].as_str()).collect();
    assert!(states.contains(&"working"), "the status notifications include `working`: {states:?}");
    assert!(states.contains(&"completed"), "the status notifications include `completed`: {states:?}");
    m.finish();
}

/// 3. `tasks/result` on a working task blocks until the work is done and then gives the plain result.
#[test]
fn tasks_result_blocks_until_the_work_is_done() {
    let _serial = serial();
    let mut m = Mcp::start("block");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": square_rc()}}));

    let plain_start = Instant::now();
    let plain = m.result("tools/call", json!({"name": "tolerance", "arguments": long_args()}));
    let plain_time = plain_start.elapsed();
    assert!(plain.get("isError").is_none(), "the plain tolerance call failed: {plain}");
    assert!(plain_time >= MIN_RUN, "the workload runs in {plain_time:?}, under MIN_RUN {MIN_RUN:?}: too short to see blocking. Raise LONG_RUNS.");

    let task = m.create_task("tolerance", long_args(), json!({"ttl": 60000}));
    let id = task["taskId"].as_str().unwrap().to_string();
    assert_eq!(m.status(&id), "working", "the task works before tasks/result is asked");

    let block_start = Instant::now();
    let reply = m.rpc_within("tasks/result", json!({"taskId": id}), LIMIT);
    let blocked = block_start.elapsed();
    assert!(reply.get("error").is_none(), "tasks/result failed: {reply}");
    assert_eq!(
        serde_json::to_string(&without_meta(reply["result"].clone())).unwrap(),
        serde_json::to_string(&plain).unwrap(),
        "tasks/result gives the plain call's result, byte for byte"
    );
    assert!(
        blocked >= plain_time / 2,
        "tasks/result answered in {blocked:?} while the plain run takes {plain_time:?}: it must block until the work is done (it returned the work's length before the work ran?)"
    );
    assert_eq!(m.status(&id), "completed", "the task is completed once tasks/result answered");
    m.finish();
}

/// 4. Cancel a working task -> cancelled and it stays cancelled; cancel of a completed task -> -32602; unknown id ->
///    -32602 (get, result, cancel); a task on a `forbidden` tool -> -32601; plain calls still work.
#[test]
fn cancel_is_terminal_and_bad_targets_are_refused() {
    let _serial = serial();
    let mut m = Mcp::start("cancel");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": square_rc()}}));

    let plain_start = Instant::now();
    let plain = m.result("tools/call", json!({"name": "tolerance", "arguments": long_args()}));
    let plain_time = plain_start.elapsed();
    assert!(plain.get("isError").is_none(), "the plain tolerance call failed: {plain}");
    assert!(plain_time >= MIN_RUN, "the workload runs in {plain_time:?}, under MIN_RUN {MIN_RUN:?}: too short to cancel mid-run. Raise LONG_RUNS.");

    // a task on a tool that is not optional (get_circuit) is refused before any work starts
    let (code, message) = m.error("tools/call", json!({"name": "get_circuit", "arguments": {}, "task": {}}));
    assert_eq!(code, -32601, "a task on a `forbidden` tool is refused with -32601 (the spec MUST): {message}");
    assert!(message.contains("get_circuit"), "the refusal names the tool `get_circuit`: {message}");

    let task = m.create_task("tolerance", long_args(), json!({}));
    let id = task["taskId"].as_str().unwrap().to_string();
    assert_eq!(m.status(&id), "working", "the task works before it is cancelled");

    let cancelled = m.result("tasks/cancel", json!({"taskId": id}));
    let c = cancelled.get("task").unwrap_or_else(|| panic!("tasks/cancel has no result.task: {cancelled}"));
    check_task(c, "tasks/cancel");
    assert_eq!(c["taskId"], id, "the cancelled Task is the one asked for: {c}");
    assert_eq!(c["status"], "cancelled", "a cancelled task is `cancelled` in the reply: {c}");
    assert_eq!(m.status(&id), "cancelled", "a cancelled task stays cancelled");
    std::thread::sleep(plain_time + Duration::from_millis(300));
    assert_eq!(m.status(&id), "cancelled", "a cancelled task must not become `completed` when its work would have finished ({plain_time:?} after the start)");

    // cancel of a completed task: -32602, and the task keeps its status
    let short = m.create_task("tolerance", short_args(), json!({}));
    let short_id = short["taskId"].as_str().unwrap().to_string();
    assert_ne!(short_id, id, "two tasks have two ids");
    let seen = m.wait_status(&short_id, &["completed"], LIMIT);
    assert_eq!(seen.last().unwrap()["status"], "completed", "the short task completes: {seen:?}");
    let (code, message) = m.error("tasks/cancel", json!({"taskId": short_id}));
    assert_eq!(code, -32602, "cancel of a completed task is -32602: {message}");
    assert_eq!(m.status(&short_id), "completed", "the refused cancel does not change the completed task");

    // an unknown taskId is -32602 for get, result and cancel
    let unknown = "3f1a5b7c-9d20-4e84-b0c1-6a2d8e4f1c33";
    for method in ["tasks/get", "tasks/result", "tasks/cancel"] {
        let (code, message) = m.error(method, json!({"taskId": unknown}));
        assert_eq!(code, -32602, "{method} of an unknown taskId is -32602: {message}");
    }
    // a malformed taskId is -32602 too (invalid params, not a crash or an internal error)
    let (code, message) = m.error("tasks/get", json!({"taskId": ""}));
    assert_eq!(code, -32602, "tasks/get of an empty taskId is -32602: {message}");

    // a plain call still works after all that
    let gc = m.result("tools/call", json!({"name": "get_circuit", "arguments": {}}));
    assert!(gc["content"].is_array(), "a plain get_circuit still answers: {gc}");
    m.finish();
}

/// 5. A tool result with `isError: true` (a refused argument) makes the task `failed` with a `statusMessage`, and
///    `tasks/result` returns that same tool error.
#[test]
fn a_tool_error_makes_the_task_fail() {
    let _serial = serial();
    let mut m = Mcp::start("failed");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": divider()}}));

    let bad = json!({"analysis": "nope"});
    let plain = m.result("tools/call", json!({"name": "tolerance", "arguments": bad.clone()}));
    assert_eq!(plain["isError"], true, "the plain call returns a tool error (isError true): {plain}");

    let task = m.create_task("tolerance", bad, json!({}));
    let id = task["taskId"].as_str().unwrap().to_string();
    let seen = m.wait_status(&id, &["failed"], LIMIT);
    let failed = seen.last().unwrap();
    let message = failed["statusMessage"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| panic!("a failed task has a non-empty statusMessage: {failed}"));
    assert_eq!(failed["status"], "failed", "a tool result with isError true makes the task `failed` (statusMessage: {message}): {failed}");

    let reply = m.rpc("tasks/result", json!({"taskId": id}));
    assert!(reply.get("error").is_none(), "tasks/result of a failed task gives its stored tool error: {reply}");
    let got = reply["result"].clone();
    let meta = got.get("_meta").unwrap_or_else(|| panic!("tasks/result carries no related-task _meta: {got}"));
    assert_eq!(meta["io.modelcontextprotocol/related-task"]["taskId"], id, "the related-task metadata names the task: {meta}");
    let stripped = without_meta(got);
    assert_eq!(stripped["isError"], true, "the stored result is the tool error: {stripped}");
    assert_eq!(
        serde_json::to_string(&stripped).unwrap(),
        serde_json::to_string(&plain).unwrap(),
        "a failed task's result is the tool error the plain call returns, byte for byte"
    );
    // failed is terminal: cancel is refused
    let (code, message) = m.error("tasks/cancel", json!({"taskId": id}));
    assert_eq!(code, -32602, "cancel of a failed task is -32602: {message}");
    assert_eq!(m.status(&id), "failed", "the refused cancel keeps the failed task: {message}");
    m.finish();
}

/// 6. A short ttl really expires (lookup -> -32602) and a plain call answers while a long task is working.
#[test]
fn an_expired_task_is_gone_and_plain_calls_answer_during_a_task() {
    let _serial = serial();
    let mut m = Mcp::start("expiry");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": square_rc()}}));

    // ttl expiry: 5 s is granted as asked, and the task and its result are gone afterwards. Shorter, a busy machine can let
    // the task expire before its status is read
    let task = m.create_task("tolerance", short_args(), json!({"ttl": 5000}));
    let id = task["taskId"].as_str().unwrap().to_string();
    assert_eq!(task["ttl"], 5000, "the granted ttl is the requested 5 s (a receiver may lower, never raise, a ttl it can hold): {task}");
    let seen = m.wait_status(&id, &["completed"], LIMIT);
    assert_eq!(seen.last().unwrap()["status"], "completed", "the short task completes: {seen:?}");
    std::thread::sleep(Duration::from_millis(6000));
    for method in ["tasks/get", "tasks/result"] {
        let (code, message) = m.error(method, json!({"taskId": id}));
        assert_eq!(code, -32602, "an expired task is gone ({method}): {message}");
    }

    // a plain call is answered while a long task runs
    let plain_start = Instant::now();
    let plain = m.result("tools/call", json!({"name": "tolerance", "arguments": long_args()}));
    let plain_time = plain_start.elapsed();
    assert!(plain.get("isError").is_none(), "the plain tolerance call failed: {plain}");
    assert!(plain_time >= MIN_RUN, "the workload runs in {plain_time:?}, under MIN_RUN {MIN_RUN:?}: too short to overlap. Raise LONG_RUNS.");

    let task = m.create_task("tolerance", long_args(), json!({}));
    let long_id = task["taskId"].as_str().unwrap().to_string();
    assert_ne!(long_id, id, "two tasks have two ids");
    assert_eq!(m.status(&long_id), "working", "the long task works while the plain calls run");

    let plain_calls = Instant::now();
    let gc = m.result("tools/call", json!({"name": "get_circuit", "arguments": {}}));
    assert!(gc.get("content").and_then(Value::as_array).map(|c| !c.is_empty()).unwrap_or(false), "a plain get_circuit answers while a task runs: {gc}");
    let op = m.result("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    assert!(op.get("content").and_then(Value::as_array).map(|c| !c.is_empty()).unwrap_or(false), "a plain simulate answers while a task runs: {op}");
    let answered = plain_calls.elapsed();
    assert!(
        answered < plain_time / 2,
        "the two plain calls took {answered:?} while the task ran ({plain_time:?} of work): they must be answered while it works, not queued behind it"
    );
    assert_eq!(m.status(&long_id), "working", "the task must still be working when the plain calls answered (if this fails the machine stalled)");

    let cancelled = m.result("tasks/cancel", json!({"taskId": long_id}));
    assert_eq!(cancelled["task"]["status"], "cancelled", "the long task is cancelled to end the case: {cancelled}");
    m.finish();
}

/// 7. Finished tasks are kept only up to a bound (F3): a client creating many short tasks cannot grow the server's
///    table and retained results without limit. The oldest finished tasks are dropped first (a lookup answers -32602,
///    like an expired task); the newest stay visible with their results.
#[test]
fn finished_tasks_are_bounded_and_the_oldest_are_dropped_first() {
    let _serial = serial();
    let mut m = Mcp::start("bounded");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": divider()}}));
    // a tolerance run that fails at once: the shortest terminal task this server has
    let bad = json!({"analysis": "nope"});
    let mut ids: Vec<String> = Vec::new();
    for _ in 0..40 {
        let task = m.create_task("tolerance", bad.clone(), json!({}));
        let id = task["taskId"].as_str().unwrap().to_string();
        m.wait_status(&id, &["failed"], LIMIT);
        ids.push(id);
    }
    assert_eq!(ids.len(), 40);
    // the earliest are gone: the table keeps a bounded number of finished tasks
    for id in &ids[..8] {
        let (code, message) = m.error("tasks/get", json!({"taskId": id}));
        assert_eq!(code, -32602, "a finished task beyond the retained bound is gone (tasks/get): {message}");
        let (code, message) = m.error("tasks/result", json!({"taskId": id}));
        assert_eq!(code, -32602, "a task dropped by the bound keeps no result either (tasks/result): {message}");
    }
    // the newest are still there, with their results: the bound drops the oldest, never the newest
    for id in &ids[32..] {
        assert_eq!(m.status(id), "failed", "a recent finished task stays visible: {id}");
        let reply = m.rpc("tasks/result", json!({"taskId": id}));
        assert_eq!(reply["result"]["isError"], true, "a recent finished task keeps its result: {reply}");
    }
    m.finish();
}

/// 8. A task that finishes while a plain run is in flight must not install its older last result over the newer plain
///    one (F4): the session keeps the run that finished last, and `get_waveform` reads it.
#[test]
fn a_task_finishing_during_a_plain_run_does_not_replace_its_newer_result() {
    let _serial = serial();
    let mut m = Mcp::start("order");
    m.result("tools/call", json!({"name": "open_circuit", "arguments": {"json": square_rc()}}));

    // The task's transient is short against the plain one but far longer than the time it takes to send the plain
    // request (a few ms), so it is still working when the loop starts the plain call and it ends during that call.
    let task = m.create_task("simulate", json!({"analysis": "tran", "stop": "300m", "maxStep": "1u"}), json!({}));
    let id = task["taskId"].as_str().unwrap().to_string();
    assert_eq!(m.status(&id), "working", "the task is still working when the plain call starts: {id}");

    let plain_start = Instant::now();
    let plain = m.result("tools/call", json!({"name": "simulate", "arguments": {"analysis": "tran", "stop": "2500m", "maxStep": "1u"}}));
    let plain_time = plain_start.elapsed();
    assert!(plain.get("isError").is_none(), "the plain simulate failed: {plain}");
    assert!(
        plain_time >= Duration::from_millis(600),
        "the plain run takes {plain_time:?}, too short to overlap the task reliably: raise the plain stop time"
    );

    // the task finished during the plain run, so its last result is older than the plain one
    let seen = m.wait_status(&id, &["completed"], LIMIT);
    assert_eq!(seen.last().unwrap()["status"], "completed", "the task completed while the plain run was in flight: {seen:?}");

    // the session's last result is the plain run (ends at 2.5 s), not the task's older, shorter one (ends at 0.3 s)
    let w = m.result("tools/call", json!({"name": "get_waveform", "arguments": {"name": "V(OUT)", "maxPoints": 5}}));
    let data = data_object(&w);
    let x = data["x"].as_array().unwrap_or_else(|| panic!("get_waveform returned no `x` axis: {w}"));
    let last_x = x.last().and_then(Value::as_f64).unwrap_or_else(|| panic!("get_waveform returned no last point: {w}"));
    assert!(
        last_x > 1.0,
        "the session's last result must be the plain run (it ends at 2.5 s), not the task's older 0.3 s run: the waveform ends at {last_x} s ({w})"
    );

    // the task's own answer is still its own run (the bound only decides what the session's last result is)
    let reply = m.rpc("tasks/result", json!({"taskId": id}));
    assert!(reply.get("error").is_none(), "the completed task still answers tasks/result: {reply}");
    assert!(reply["result"]["content"].is_array(), "the completed task returns its stored result: {reply}");
    m.finish();
}

/// 9. `fmea` may run as a task (M1b): the CreateTaskResult answers long before the analysis ends, `tasks/result` is
///    the plain call's answer (the same rows and summary, with the related-task `_meta`), a working `fmea` task
///    cancels and stays cancelled, and neither the plain call nor the task writes a session result (`fmea` keeps
///    nothing on the session: a plain `get_measurements` still says there is no result after both).
#[test]
fn an_fmea_task_is_the_plain_call_and_writes_no_session_result() {
    let _serial = serial();
    let mut m = Mcp::start("fmea");
    // The bs-engine failure fixture (10 V into R1/R2, OUT at the junction): its own file, never changed. It has no
    // transient source, so `tran` is a 250 ms simulated run per fault in the dev profile and 2 s in the quick profile
    // (see `FMEA_STOP`); the nominal and six R1/R2 fault runs end in seconds on either, which is long enough for the
    // task to answer first and to be cancelled while it works. The measurement makes every row judge a limit
    // (severity 1/2), not only the structural data.
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../bs-engine/tests/fixtures/failure/divider.bsc");
    assert!(fixture.is_file(), "the fmea fixture is missing at {}: the case cannot run", fixture.display());
    let args = json!({
        "path": fixture.to_string_lossy(),
        "analysis": "tran",
        "stop": FMEA_STOP,
        "maxStep": "1u",
        "measurements": [{"name": "Vout", "kind": "final", "signal": "V(OUT)", "min": 4.9, "max": 5.1}],
    });

    let plain_start = Instant::now();
    let plain = m.result("tools/call", json!({"name": "fmea", "arguments": args.clone()}));
    let plain_time = plain_start.elapsed();
    assert!(plain.get("isError").is_none(), "the plain fmea call failed: {plain}");
    let plain_data = data_object(&plain);
    assert_eq!(plain_data["analysis"], "tran", "the plain call ran the tran analysis: {plain_data}");
    assert_eq!(plain_data["faultsPlanned"], 6, "the fixture's six R1/R2 fault rows: {plain_data}");
    let plain_rows = plain_data["rows"].as_array().unwrap_or_else(|| panic!("the plain fmea call returned no `rows`: {plain_data}"));
    assert_eq!(plain_rows.len(), 6, "one row per fault: {plain_data}");
    assert!(
        plain_time >= MIN_RUN,
        "the fmea workload runs in {plain_time:?}, under MIN_RUN {MIN_RUN:?}: a blocking call and a background task cannot be told apart. Raise the stop time."
    );

    // the same call as a task answers at once with a CreateTaskResult
    let create_start = Instant::now();
    let reply = m.rpc("tools/call", json!({"name": "fmea", "arguments": args.clone(), "task": {"ttl": 60000}}));
    let create_time = create_start.elapsed();
    assert!(reply.get("error").is_none(), "the task-augmented fmea call was refused: {reply}");
    let result = reply.get("result").unwrap_or_else(|| panic!("the task-augmented call has no result: {reply}"));
    assert!(result.get("content").is_none(), "a task-augmented call must answer with a CreateTaskResult, not the tool result: {reply}");
    let task = result.get("task").unwrap_or_else(|| panic!("no CreateTaskResult: the result has no `task` object: {reply}")).clone();
    check_task(&task, "CreateTaskResult");
    assert_eq!(task["status"], "working", "a fmea task is working: {task}");
    assert_eq!(task["ttl"], 60000, "the granted ttl is the requested 60000 ms: {task}");
    assert!(
        create_time * 3 < plain_time && create_time < Duration::from_secs(2),
        "the CreateTaskResult took {create_time:?} while the plain fmea run takes {plain_time:?}: the call had to answer long before the work ends"
    );
    let id = task["taskId"].as_str().unwrap().to_string();

    let seen = m.wait_status(&id, &["completed"], LIMIT);
    assert_eq!(seen.last().unwrap()["status"], "completed", "the fmea task completes: {seen:?}");

    // tasks/result is the plain call's answer: same analysis, faults, rows and summary (the measured numbers included).
    // `estimate` is compared below without its two measured wall times (`nominalRunSec`, `totalSec`), which differ run
    // to run; its other fields (parts, faults, runs, maxParallelRuns) are deterministic and must match.
    let reply = m.rpc("tasks/result", json!({"taskId": id}));
    assert!(reply.get("error").is_none(), "tasks/result of the fmea task failed: {reply}");
    let got = reply["result"].clone();
    let meta = got.get("_meta").unwrap_or_else(|| panic!("tasks/result carries no `_meta` (the related-task metadata): {got}"));
    assert_eq!(meta["io.modelcontextprotocol/related-task"]["taskId"], id, "the related-task metadata names the task: {meta}");
    let task_data = data_object(&without_meta(got));
    assert_eq!(task_data["analysis"], plain_data["analysis"], "the task ran the plain call's analysis: {task_data}");
    assert_eq!(task_data["faultsPlanned"], plain_data["faultsPlanned"], "the task planned the plain call's faults: {task_data}");
    assert_eq!(task_data["faultsRun"], plain_data["faultsRun"], "the task ran the plain call's faults: {task_data}");
    assert_eq!(task_data["rows"], plain_data["rows"], "the task's rows are the plain call's rows (the same faults, values and severity)");
    assert_eq!(task_data["summary"], plain_data["summary"], "the task's summary is the plain call's summary");
    assert_eq!(task_data["nominal"], plain_data["nominal"], "the task's nominal measurements are the plain call's");
    // the deterministic estimate fields are the plain call's too; only the two measured wall times are left out
    let estimate_of = |data: &Value| {
        let mut e = data["estimate"].clone();
        let o = e.as_object_mut().unwrap_or_else(|| panic!("the fmea answer has no `estimate` object: {data}"));
        for measured in ["nominalRunSec", "totalSec"] {
            assert!(o.remove(measured).is_some(), "the fmea estimate carries no measured wall time `{measured}`: {data}");
        }
        e
    };
    assert_eq!(
        estimate_of(&task_data),
        estimate_of(&plain_data),
        "the task's estimate is the plain call's apart from the two measured wall times"
    );

    // a completed fmea task cannot be cancelled (terminal), like every other task
    let (code, message) = m.error("tasks/cancel", json!({"taskId": id}));
    assert_eq!(code, -32602, "cancel of the completed fmea task is -32602: {message}");
    assert_eq!(m.status(&id), "completed", "the refused cancel keeps the completed fmea task");

    // fmea writes no session result in a plain call and a task writes none either: the session still has no last result
    let none = m.result("tools/call", json!({"name": "get_measurements", "arguments": {}}));
    assert_eq!(none["isError"], true, "fmea writes no session result, so get_measurements still has none after both calls: {none}");
    let text = none["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("No simulation results yet"), "get_measurements still says no result was written: {text}");

    // a working fmea task cancels: its nominal analysis and every fault-pool run belong to the task's `run_state` owner,
    // so `tasks/cancel` stops them; the task is cancelled before the run would have ended and stays cancelled
    // afterwards
    let second = m.create_task("fmea", args.clone(), json!({}));
    let second_id = second["taskId"].as_str().unwrap().to_string();
    assert_ne!(second_id, id, "two tasks have two ids");
    assert_eq!(m.status(&second_id), "working", "the second fmea task works before it is cancelled");
    let cancelled = m.result("tasks/cancel", json!({"taskId": second_id}));
    assert_eq!(cancelled["task"]["status"], "cancelled", "a working fmea task is cancelled: {cancelled}");
    assert_eq!(m.status(&second_id), "cancelled", "a cancelled fmea task stays cancelled");
    std::thread::sleep(plain_time + Duration::from_millis(300));
    assert_eq!(
        m.status(&second_id),
        "cancelled",
        "a cancelled fmea task must not become `completed` when its work would have finished ({plain_time:?} after it started)"
    );
    m.finish();
}
