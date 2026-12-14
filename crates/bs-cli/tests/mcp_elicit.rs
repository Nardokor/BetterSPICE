//! MCP elicitation (tracker item M2): the server asks the client for the circuit a run tool needs.
//!
//! Tests first, through a real `bspice mcp` child on stdio (newline-delimited JSON-RPC 2.0), the same harness as
//! `mcp_tasks.rs`. On `915d062e8` the server never sends a request and never reads `clientCapabilities` (`handle_in`
//! answers a client response with `None`), so every case below fails: they are the red-first proof for the M2 builder.
//!
//! # The wire contract (the M2 builder implements exactly this)
//!
//! Where the MCP page leaves a choice open, the choice is written here and asserted by a case. Nothing else about the
//! server changes: a `tools/call` that does not need input answers as today, byte for byte, and a client that never
//! declares elicitation sees today's refusals (with the clearer words of section 5 when a run tool has no circuit).
//!
//! ## 1. The capability (client side)
//!
//! `elicitation` is a **client** capability. A client declares form mode in `initialize` (2025-06-18 era):
//!
//! ```json
//! {"jsonrpc":"2.0","id":1,"method":"initialize","params":{
//!   "protocolVersion":"2025-06-18","capabilities":{"elicitation":{}},
//!   "clientInfo":{"name":"mcp-elicit-test","version":"0"}}}
//! ```
//!
//! The server stores that declaration for the session and asks the client only when it is there. The server's own
//! `capabilities` object does not grow an `elicitation` member: asking is the client's choice, not the server's
//! offer. The modern `2026-07-28` era carries the same declaration per request in
//! `_meta["io.modelcontextprotocol/clientCapabilities"].elicitation`. The 23 cases here drive the 2025-06-18 era; the
//! section at the end of this file (T1-T10) drives the modern one, the `InputRequiredResult` reply and the
//! `inputResponses` retry, so both deliveries are asserted here.
//!
//! ## 2. When the server asks
//!
//! The circuit tools that need a document and answer with an error today when none is open: `simulate`,
//! `run_analysis` (the same call), `tolerance`, `temp_sweep`, `fmea` (when it has no `path`), `get_report`,
//! `get_derating` and `verify_circuit`. A `tools/call` for one of them with **no document open in the session** (and,
//! for `fmea`, **no non-empty `path` argument**) needs input:
//!
//! - if the client declared `elicitation`, the server sends one `elicitation/create` request (section 3) before it
//!   answers the `tools/call`, and the tool does not run while the question is open;
//! - if the client did not, the tool answers at once with today's error plus the sentence of section 5 (it is never
//!   asked, and no silent default is used).
//!
//! `measure` is **not** in that set: with no results its missing input is a simulation, which a file path cannot
//! provide, so it keeps today's error and is never asked (a case pins that).
//! With an open document, or with `fmea`'s explicit `path`, there is nothing to ask: the tool runs exactly as today;
//! the explicit path opens that file first, as `open_circuit {path}` does (document and path; last result cleared).
//! The preflight is shared, so every tool of the set asks the same question; these cases pin `simulate`, `fmea` and
//! `tolerance`, and the no-ask side for an open document, `fmea`'s path and `measure`.
//!
//! A second, separate question: a tool that would **overwrite an existing file** asks for confirmation first when
//! the client declared elicitation (the overwrite half of the proof).
//! `get_report` with an existing explicit `out` is the case here: the `confirm` form of section 3b, accept only with
//! `confirm: true`, and a path this session was allowed to write is not asked about again. A client that did not
//! declare elicitation keeps today's behaviour: the file is replaced silently.
//!
//! A third question, **app mode only**: a tool that would **change the circuit open in the user's window** asks for
//! permission first when the client declared elicitation (the tracker proof's edit half; survey class C). The case
//! here is `set_param` through the fake control-API hub of `app_cli.rs` (no app, no window): the confirm form of
//! section 3c, accept only with `confirm: true`, the edit forwarded once *after* the answer, and a declined edit
//! never forwarded. A client without the capability edits exactly as today.
//!
//! ## 3. The request (server -> client)
//!
//! ```json
//! {"jsonrpc":"2.0","id":11,"method":"elicitation/create","params":{
//!   "message":"No circuit is open. Which .bsc file should `simulate` use?",
//!   "requestedSchema":{
//!     "type":"object",
//!     "properties":{"path":{
//!       "type":"string",
//!       "title":"Circuit file",
//!       "description":"Absolute path, or relative to the working folder."}},
//!     "required":["path"]}}}
//! ```
//!
//! - `id`: a JSON-RPC id of the server's choosing (a string or a number), unique in the session and never a client
//!   request id; the client answers with it.
//! - `message`: exactly the string above, with the name of the tool that needs the circuit in place of `simulate`.
//! - `requestedSchema`: exactly the object above, a **flat** form object: one property, `path`, a string with a title
//!   and a description, required; no nested objects or arrays, no other property, no `url` / mode field, and nothing
//!   secret-like (section 6).
//! - It is one JSON line on stdout, sent while the `tools/call` is in flight; notifications may interleave. The
//!   `tools/call` reply comes only after the client answered or the timeout passed.
//!
//! ## 3b. The overwrite confirmation (survey class B)
//!
//! ```json
//! {"jsonrpc":"2.0","id":12,"method":"elicitation/create","params":{
//!   "message":"The report C:\\work\\rc.report.html exists and will be replaced. Nothing is written unless you accept.",
//!   "requestedSchema":{"type":"object","properties":{
//!     "confirm":{"type":"boolean","title":"Overwrite","description":"Replace the existing file.","default":false}},
//!     "required":["confirm"]}}}
//! ```
//!
//! The same shape as section 3 (one flat form property, `<path>` in the message is the file that would be replaced),
//! and the same rules: `params` is exactly message + requestedSchema, no url mode, no secret. Accept counts only when
//! `content.confirm` is exactly `true`; decline, cancel, timeout or an accept without it write nothing.
//!
//! ## 3c. The app-edit permission (survey class C, app mode only)
//!
//! ```json
//! {"jsonrpc":"2.0","id":13,"method":"elicitation/create","params":{
//!   "message":"The agent wants to change the circuit open in your window (`set_param`). Allow it?",
//!   "requestedSchema":{"type":"object","properties":{
//!     "confirm":{"type":"boolean","title":"Allow the change","description":"Change the circuit in your window.","default":false}},
//!     "required":["confirm"]}}}
//! ```
//!
//! Same shape and rules as section 3b, with `<tool>` the forwarded edit. Accept counts only with
//! `content.confirm === true`; the edit is forwarded to the window once, after the answer. Decline/cancel/timeout
//! forward nothing. (Whether the permission lasts the session is the builder's choice, recommended once per session
//! by the survey; these cases send one edit, so they do not pin it.) The question is asked by the MCP server to its
//! MCP client on stdio, never through the window/control API: the window only runs the edit after the answer.
//!
//! ## 4. The answer (client -> server), and what each action does
//!
//! A JSON-RPC response with the request's id and one of:
//!
//! ```json
//! {"jsonrpc":"2.0","id":11,"result":{"action":"accept","content":{"path":"C:\\circuits\\divider.bsc"}}}
//! {"jsonrpc":"2.0","id":11,"result":{"action":"decline"}}
//! {"jsonrpc":"2.0","id":11,"result":{"action":"cancel"}}
//! ```
//!
//! - **accept**: `content` must be an object with a non-empty `path` string matching the schema. The server trims it
//!   and resolves it like `open_circuit` (a relative path is relative to its working folder), opens it (the same code
//!   as `open_circuit {path}`: document and path; the last result is cleared), and then runs the tool as if it had
//!   been called with that document open. The `tools/call` reply is the normal tool result. A missing or wrong
//!   `content` is a refusal (section 5), not a crash and not a default file.
//! - **decline**: the tool refuses with the declined sentence of section 5; nothing runs and no file is opened.
//! - **cancel**: the tool refuses with the cancelled sentence of section 5; nothing runs and no file is opened.
//! - **timeout**: the server waits 300 000 ms (5 min) by default for the answer, then refuses with the timeout
//!   sentence of section 5. `BSPICE_ELICIT_TIMEOUT_MS`, a positive whole number of milliseconds (clamped to
//!   50 ms .. 1 h), sets the wait; the timeout case runs the child with 600 ms. After a timeout the server SHOULD send
//!   `notifications/cancelled` for its request (the mock tolerates it); a late answer is ignored and the question is
//!   never retried.
//! - **accept on an overwrite question** (section 3b): the file is replaced as the tool does today and the path is
//!   remembered for the session, so a second write to it is not asked about again. Decline/cancel/timeout write
//!   nothing and leave the file byte for byte.
//! - **accept on an app-edit question** (section 3c): the edit is forwarded to the window once, after the answer, and
//!   the normal tool result comes back. Decline/cancel/timeout forward nothing.
//!
//! ## 5. The refusals (a `CallToolResult` with `isError: true`, never a silent default)
//!
//! The text is inside the usual `<untrusted-data tool="NAME">` marker. A tool that cannot run because the circuit was
//! not provided refuses with a whole sentence:
//!
//! - decline: "The user declined to give a circuit file, so nothing ran." plus the way out (`path` / `open_circuit`).
//! - cancel: "The user cancelled the question, so nothing ran." plus the way out.
//! - timeout: "The user did not answer within <n> s, so nothing ran." plus the way out.
//! - no capability: today's error, then "This MCP client does not declare elicitation (`capabilities.elicitation`),
//!   so the server cannot ask for a circuit file. Open one with `open_circuit` first."
//! - overwrite declined: "The user kept the existing file, so nothing was written." plus the way out (a different
//!   `out`); the file is unchanged. Cancelled/timeout on an overwrite ask use the cancelled/timeout sentences above.
//! - app edit declined: "The user did not allow changes to the circuit in their window, so nothing was changed."
//!   plus the way out (call it again after the user allows it); the window receives nothing.
//!
//! The cases assert the distinguishing words (declined / cancelled / did not answer / does not declare elicitation),
//! "nothing ran" where the sentence has it, and the way out. They do not assert a diagnostic code: a tool failure is
//! an `isError` result, not a JSON-RPC error.
//!
//! ## 6. No secrets, form mode only
//!
//! The elicitation asks for a file path and nothing else. The schema has exactly one property, `path` (a string with
//! a title and a description); no property name is password/token/secret/key/credential/auth-like; `params` carries
//! no `url` and no `mode: "url"` (the client declared form mode only, so the server must not send a link-mode
//! request); the message asks for no secret; and the accept these cases send contains only `path`.
//!
//! ## 7. `progressToken`
//!
//! A `tools/call` may carry `params._meta.progressToken`. The elicitation round trip leaves it alone: the call gets
//! its normal result, the token is not put in the question (the message and schema a user reads never carry it), and
//! any `notifications/progress` the server sends still carry that token. (This server sends progress only for
//! task-augmented calls today, so the case checks the token if any arrives; `mcp_tasks.rs` owns the task progress.)
//!
//! ## 8. Everything else stays as it is
//!
//! A `tools/call` for a tool with an open document, and any tool that does not run a circuit, answers exactly as
//! before (no ask, no notification, the same bytes). In app mode a client without the capability edits exactly as
//! today (the edit is forwarded with no question). A `bspice app` session or a unit-test session has no MCP client
//! (`Session.out` is `None`), so it never asks and keeps its own path. The M1 task path (`params.task`) creates its
//! task as today; the input questions are asked before it, and a refused question is the plain call's tool error
//! result (cases 20-21).
use bs_cli::hub::{Hub, UiLink, UiRequest};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Every wait for an answer has a limit: a hung child fails its case with a message instead of hanging the suite
/// (each MCP child stays under 120 s).
const LIMIT: Duration = Duration::from_secs(120);
/// How long a case waits for the server's `elicitation/create` while the `tools/call` is in flight. The ask is written
/// before the tool runs, so a long wait only hides a hang; on the unfixed tree the `tools/call` reply arrives first
/// and the case fails at once with the reply that proves the server did not ask.
const ASK_WAIT: Duration = Duration::from_secs(10);
/// How long a case watches for an elicitation it must never get (the no-capability client, `fmea`'s explicit `path`,
/// an open document, `measure`).
const NO_ASK_WAIT: Duration = Duration::from_millis(400);
/// The server's wait for the answer in the timeout case (`BSPICE_ELICIT_TIMEOUT_MS`); the contract's production
/// default is 300 000 ms and the test knob makes the case short.
const TIMEOUT_MS: u64 = 600;
/// The wait every other case grants the server: the mock writes the answer as soon as it has read the ask.
const ANSWER_WAIT_MS: u64 = 60_000;

/// The client capabilities of a client that declared form-mode elicitation (contract section 1).
fn elicitation() -> Value {
    json!({"elicitation": {}})
}

/// The `bspice mcp` binary under test.
fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bspice"))
}

/// A 10 V source into two 1 k parts: the circuit every case opens (its operating point is V(OUT) = 5 V).
fn divider() -> Value {
    json!({"bsc": 1, "name": "divider", "parts": [
        {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 10]], "p": {"v": 10}},
        {"id": "R1", "type": "res", "pins": [[0, 0], [10, 0]], "p": {"r": 1000}},
        {"id": "R2", "type": "res", "pins": [[10, 0], [10, 10]], "p": {"r": 1000}},
        {"id": "G", "type": "gnd", "pins": [[0, 10]]}],
      "wires": [[10, 10, 0, 10]], "labels": [{"name": "OUT", "at": [10, 0]}], "probes": []})
}

/// A fresh folder for one case: config, examples and the working directory all live in it, and the circuit the case
/// asks for (`divider.bsc`) sits in the working directory so a relative accepted path resolves to it. The child never
/// reaches a running app: `BSPICE_HEADLESS=1` and a port nothing listens on.
fn sandbox(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-mcp-elicit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for sub in ["config/BetterSPICE/parts", "examples", "work"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    std::fs::write(d.join("work").join("divider.bsc"), serde_json::to_string_pretty(&divider()).unwrap() + "\n").unwrap();
    d
}

/// A `bspice mcp` child on stdio, with a reader thread so every wait has a limit, and the capability declaration the
/// case starts it with.
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    id: i64,
    /// The `initialize` reply (the capability cases read it).
    init: Value,
    /// Every `elicitation/create` request the child sent, whole, in order (the answer needs its id).
    asks: Vec<Value>,
    /// Every notification the child sent, whole (`params` included: the progress token case reads it).
    notes: Vec<Value>,
    /// The sandbox: `work/divider.bsc` is the circuit a case accepts.
    dir: PathBuf,
    /// The child has been reaped (so `Drop` must not kill it again).
    reaped: bool,
}

impl Mcp {
    fn start(name: &str, capabilities: Value) -> Mcp {
        Mcp::start_with(name, capabilities, &[])
    }

    fn start_with(name: &str, capabilities: Value, envs: &[(&str, &str)]) -> Mcp {
        Mcp::launch(sandbox(name), capabilities, envs, None)
    }

    /// A child in app mode: no `BSPICE_HEADLESS`, `BSPICE_PORT` the fake control-API hub's, and the hub's token in
    /// the scratch `agent-token` file.
    fn start_app(capabilities: Value, port: u16, dir: PathBuf) -> Mcp {
        Mcp::launch(dir, capabilities, &[], Some(port))
    }

    fn launch(dir: PathBuf, capabilities: Value, envs: &[(&str, &str)], port: Option<u16>) -> Mcp {
        let cfg = dir.join("config");
        let mut cmd = Command::new(bin());
        cmd.arg("mcp")
            .env("BSPICE_PORT", port.map(|p| p.to_string()).unwrap_or_else(|| "1".to_string()))
            .env("BSPICE_PSPICE", "off")
            .env("BSPICE_AGENT_TOKEN", dir.join("agent-token"))
            .env("BSPICE_EXAMPLES", dir.join("examples"))
            .env("APPDATA", &cfg)
            .env("XDG_CONFIG_HOME", &cfg)
            .env("BSPICE_ELICIT_TIMEOUT_MS", ANSWER_WAIT_MS.to_string())
            .current_dir(dir.join("work"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        match port {
            // files only: never the user's window (and never a real app on the default port)
            None => cmd.env("BSPICE_HEADLESS", "1"),
            Some(_) => cmd.env_remove("BSPICE_HEADLESS"),
        };
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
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
        let mut m = Mcp { child, stdin: Some(stdin), lines, id: 0, init: Value::Null, asks: vec![], notes: vec![], dir, reaped: false };
        let init = m.rpc("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": capabilities, "clientInfo": {"name": "mcp-elicit-test", "version": "0"}}));
        assert_eq!(init["result"]["serverInfo"]["name"], "bspice", "the child must be the bspice mcp server: {init}");
        m.init = init;
        m.notify("notifications/initialized", json!({}));
        m
    }

    /// The absolute path of the circuit the case accepts.
    fn circuit(&self) -> String {
        self.dir.join("work").join("divider.bsc").to_string_lossy().to_string()
    }

    fn write(&mut self, v: Value) {
        let stdin = self.stdin.as_mut().expect("the child's stdin is open");
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }

    /// A message with no id: never answered.
    fn notify(&mut self, method: &str, params: Value) {
        self.write(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Send a request; returns its id.
    fn send(&mut self, method: &str, params: Value) -> i64 {
        self.id += 1;
        let id = self.id;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// Keep a line's request/notification for the case's assertions.
    fn record(&mut self, v: &Value) {
        match v.get("method").and_then(Value::as_str) {
            Some("elicitation/create") => self.asks.push(v.clone()),
            Some(_) => self.notes.push(v.clone()),
            None => {}
        }
    }

    /// The next line, within `limit`; a request from the server is recorded before it is returned.
    fn next(&mut self, limit: Duration, what: &str) -> Value {
        let line = self.lines.recv_timeout(limit).unwrap_or_else(|_| panic!("bspice mcp sent nothing within {limit:?} while waiting for {what}"));
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bspice mcp wrote a line that is not JSON ({e}): {line}"));
        self.record(&v);
        v
    }

    /// The reply to the request `id`; notifications and server requests are recorded and skipped.
    fn wait_reply(&mut self, id: i64, limit: Duration) -> Value {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "bspice mcp did not answer request id {id} within {limit:?}: the call hangs");
            let v = self.next(left, &format!("the reply to id {id}"));
            if v.get("method").is_some() {
                continue; // a notification, or another request from the server (a second ask is caught by its case)
            }
            match v.get("id").and_then(Value::as_i64) {
                Some(got) if got == id => return v,
                other => panic!("bspice mcp answered id {other:?} while the case waited for id {id}: {v}"),
            }
        }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        self.wait_reply(id, LIMIT)
    }

    /// Send a `tools/call` and wait for the `elicitation/create` the server must send before it answers. A reply
    /// without an ask is the red-tree evidence, so it fails with the reply.
    fn expect_ask(&mut self, call: i64, limit: Duration) -> Value {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "bspice mcp never sent elicitation/create within {limit:?} for tools/call id {call}: the capability is ignored");
            let v = self.next(left, &format!("elicitation/create for tools/call id {call}"));
            if v.get("method").and_then(Value::as_str) == Some("elicitation/create") {
                return v;
            }
            if v.get("method").is_some() {
                continue; // a notification (progress, cancelled)
            }
            if v.get("id").and_then(Value::as_i64) == Some(call) {
                panic!("bspice mcp answered tools/call id {call} without asking for the circuit, although the client declared elicitation: {v}");
            }
            panic!("bspice mcp answered id {:?} while the case waited for elicitation/create: {v}", v.get("id"));
        }
    }

    /// Answer the last elicitation request (`accept` with content, or `decline` / `cancel` without).
    fn answer(&mut self, action: &str, content: Option<Value>) {
        let ask = self.asks.last().unwrap_or_else(|| panic!("no elicitation/create was received, so there is nothing to answer with `{action}`")).clone();
        let id = ask.get("id").cloned().unwrap_or_else(|| panic!("the elicitation/create request has no id: {ask}"));
        let mut result = json!({"action": action});
        if let Some(c) = content {
            result["content"] = c;
        }
        self.write(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    /// A plain `tools/call` whose reply must be a `CallToolResult` (tool errors included, `isError` checked by the case).
    fn call_tool(&mut self, tool: &str, args: Value) -> Value {
        let reply = self.rpc("tools/call", json!({"name": tool, "arguments": args}));
        assert!(reply.get("error").is_none(), "`{tool}` failed with a JSON-RPC error: {reply}");
        reply.get("result").cloned().unwrap_or_else(|| panic!("`{tool}` has no result: {reply}"))
    }

    /// Watch for `wait` without answering: every line is recorded (the "never asked" cases assert `asks` is empty).
    fn drain(&mut self, wait: Duration) {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bspice mcp wrote a line that is not JSON ({e}): {line}"));
                    self.record(&v);
                }
                Err(_) => return,
            }
        }
    }

    /// Close stdin: the server answers EOF by exiting 0. A child that outlives its stdin by 10 s is killed and the case
    /// fails.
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
        // The case's sandbox folder (config, examples, work) goes with it: the harness used to leave one folder per
        // case under %TMP% after every run.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// ---------------------------------------------------------------- the fake window (app mode)

/// A token no test can confuse with the user's: the fake control-API hub and the child share it through the scratch
/// `agent-token` file.
const APP_TOKEN: &str = "fake-app-token-0123456789abcdef";

/// The circuit the fake window shows: the RC fixture `app_cli.rs` uses, a real drawing that passes the drawing gate.
fn app_doc() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("rc.bsc");
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))).unwrap()
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    l.local_addr().unwrap().port()
}

/// An in-process control-API hub with a fake window: every forwarded request is recorded (the case checks the edit
/// was not forwarded before the answer) and answered like `ui/src/agent/bridge.ts` does (the document for the reads,
/// an echo for the forwards). No app, no Tauri, no UI: the same fake `app_cli.rs` uses.
struct FakeApp {
    port: u16,
    /// The methods the fake window received, in order.
    seen: Arc<Mutex<Vec<String>>>,
    _hub: Arc<Hub>,
}

struct FakeUi(Mutex<Sender<UiRequest>>);
impl UiLink for FakeUi {
    fn send(&self, req: &UiRequest) -> Result<(), String> {
        self.0.lock().unwrap().send(req.clone()).map_err(|e| e.to_string())
    }
}

fn fake_app(dir: &Path) -> FakeApp {
    fake_app_with(dir, Some("C:/fake/rc.bsc"))
}

/// A fake window whose circuit was never saved: the document has no `path`, as the window reports an unsaved drawing.
fn fake_app_unsaved(dir: &Path) -> FakeApp {
    fake_app_with(dir, None)
}

/// A fake window whose circuit file is `circuit_path` (`None`: an unsaved drawing; the path is never read, a report
/// only names it).
fn fake_app_with(dir: &Path, circuit_path: Option<&str>) -> FakeApp {
    let port = free_port();
    let hub = Hub::new(APP_TOKEN.into(), None, false, "BetterSPICE (fake)");
    let (tx, rx) = channel::<UiRequest>();
    hub.set_ui(Arc::new(FakeUi(Mutex::new(tx))));
    hub.emit("bridge.ready", json!({}));
    hub.listen(port).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let circuit_path = circuit_path.map(str::to_string);
    {
        let hub = hub.clone();
        let seen = seen.clone();
        std::thread::spawn(move || {
            for r in rx {
                seen.lock().unwrap_or_else(|e| e.into_inner()).push(r.method.clone());
                hub.emit("circuit.changed", json!({"cause": r.method, "author": r.author}));
                let res = match r.method.as_str() {
                    "get_circuit" | "get_engine_input" => json!({"path": circuit_path.clone(), "dirty": false, "doc": app_doc()}),
                    m => json!({"echo": m, "params": r.params, "author": r.author}),
                };
                hub.reply(r.rid, Some(res), None);
            }
        });
    }
    // the child reads its token from BSPICE_AGENT_TOKEN, which Mcp::start_app points at this file
    std::fs::write(dir.join("agent-token"), APP_TOKEN).unwrap();
    FakeApp { port, seen, _hub: hub }
}

impl FakeApp {
    fn methods(&self) -> Vec<String> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn forwarded(&self, method: &str) -> usize {
        self.methods().iter().filter(|m| *m == method).count()
    }
}

/// The message of the elicitation request for `tool` (contract section 3), exactly.
fn message_for(tool: &str) -> String {
    format!("No circuit is open. Which .bsc file should `{tool}` use?")
}

/// The flat `requestedSchema` of the elicitation request (contract section 3), exactly.
fn requested_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": {
                "type": "string",
                "title": "Circuit file",
                "description": "Absolute path, or relative to the working folder."
            }
        },
        "required": ["path"]
    })
}

/// Is `key` a JSON object key anywhere in `v`?
fn json_has_key(v: &Value, key: &str) -> bool {
    match v {
        Value::Object(o) => o.iter().any(|(k, x)| k == key || json_has_key(x, key)),
        Value::Array(a) => a.iter().any(|x| json_has_key(x, key)),
        _ => false,
    }
}

/// Is the string `s` (ignoring ASCII case) a string anywhere in `v`?
fn json_has_string(v: &Value, s: &str) -> bool {
    match v {
        Value::String(t) => t.trim().eq_ignore_ascii_case(s),
        Value::Object(o) => o.values().any(|x| json_has_string(x, s)),
        Value::Array(a) => a.iter().any(|x| json_has_string(x, s)),
        _ => false,
    }
}

/// A property name that would ask for a secret (contract section 6).
fn secret_like(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["pass", "secret", "token", "key", "credential", "auth", "apikey", "api_key"].iter().any(|w| n.contains(w))
}

/// Check one `elicitation/create` request against contract section 3 and section 6.
fn check_ask(ask: &Value, tool: &str) {
    assert_eq!(ask["jsonrpc"], "2.0", "an elicitation/create is a JSON-RPC request: {ask}");
    assert_eq!(ask["method"], "elicitation/create", "the server asks with elicitation/create: {ask}");
    let id = &ask["id"];
    assert!(id.is_string() || id.is_number(), "the elicitation/create request carries a JSON-RPC id the client answers with: {ask}");
    let p = ask.get("params").unwrap_or_else(|| panic!("the elicitation/create request has no params: {ask}"));
    assert_eq!(p["message"], json!(message_for(tool)), "the message is exactly the contract's (tool name and the way out): {p}");
    assert_eq!(p["requestedSchema"], requested_schema(), "the requestedSchema is exactly the contract's flat object: {p}");
    let mut keys: Vec<&str> = p.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    keys.sort_unstable();
    assert_eq!(keys, vec!["message", "requestedSchema"], "the params are exactly message + requestedSchema (no url mode, no token): {p}");
    assert!(!json_has_key(p, "url"), "the client declared form mode only, so no url-mode field is sent: {p}");
    assert!(!json_has_string(p, "url"), "the client declared form mode only, so no url-mode value is sent: {p}");
    let props = p["requestedSchema"]["properties"].as_object().unwrap_or_else(|| panic!("the requestedSchema has a properties object: {p}"));
    assert_eq!(props.len(), 1, "the elicitation asks for exactly one input, the path: {p}");
    assert_eq!(props.keys().next().map(String::as_str), Some("path"), "the one input is `path`: {p}");
    for (name, prop) in props {
        assert!(!secret_like(name), "the elicitation asks for no secret-like field, got `{name}`: {p}");
        assert_eq!(prop["type"], "string", "the requestedSchema is flat: `{name}` is a string: {p}");
        assert!(prop.get("properties").is_none() && prop.get("items").is_none(), "the requestedSchema is flat: no nested `{name}`: {p}");
    }
}

/// Check a class A' question (a missing `path` argument): the same flat `path` form, the message naming the tool and
/// what it needs.
fn check_path_ask(ask: &Value, tool: &str, what: &str) {
    assert_eq!(ask["jsonrpc"], "2.0", "an elicitation/create is a JSON-RPC request: {ask}");
    assert_eq!(ask["method"], "elicitation/create", "the server asks with elicitation/create: {ask}");
    assert!(ask["id"].is_string() || ask["id"].is_number(), "the elicitation/create request carries a JSON-RPC id the client answers with: {ask}");
    let p = ask.get("params").unwrap_or_else(|| panic!("the elicitation/create request has no params: {ask}"));
    assert_eq!(
        p["message"],
        json!(format!("`{tool}` needs {what}. Which path should it use?")),
        "the message names the tool and what it needs: {p}"
    );
    assert_eq!(p["requestedSchema"], requested_schema(), "a missing path asks the same flat `path` form: {p}");
    let mut keys: Vec<&str> = p.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    keys.sort_unstable();
    assert_eq!(keys, vec!["message", "requestedSchema"], "the params are exactly message + requestedSchema: {p}");
}

/// The text of a tool result's first text block, without the `<untrusted-data>` marker.
fn body_text(result: &Value) -> String {
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("the tool result carries no text block: {result}"));
    let body = text.strip_prefix("<untrusted-data").and_then(|r| r.split_once('\n')).map(|(_, r)| r).unwrap_or(text);
    let body = body.strip_suffix("</untrusted-data>").unwrap_or(body).trim_end_matches('\n');
    body.to_string()
}

/// The message of the overwrite confirmation for `file` (contract section 3b), exactly.
fn overwrite_message_for(file: &str) -> String {
    format!("The report {file} exists and will be replaced. Nothing is written unless you accept.")
}

/// The flat `requestedSchema` of the overwrite confirmation (contract section 3b), exactly.
fn confirm_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "confirm": {
                "type": "boolean",
                "title": "Overwrite",
                "description": "Replace the existing file.",
                "default": false
            }
        },
        "required": ["confirm"]
    })
}

/// The message of the app-edit permission (contract section 3c), exactly.
fn edit_message_for(tool: &str) -> String {
    format!("The agent wants to change the circuit open in your window (`{tool}`). Allow it?")
}

/// The flat `requestedSchema` of the app-edit permission (contract section 3c), exactly.
fn edit_confirm_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "confirm": {
                "type": "boolean",
                "title": "Allow the change",
                "description": "Change the circuit in your window.",
                "default": false
            }
        },
        "required": ["confirm"]
    })
}

/// Check one confirm-form `elicitation/create` request against contract sections 3b/3c.
fn check_confirm_form(ask: &Value, message: String, schema: Value) {
    assert_eq!(ask["jsonrpc"], "2.0", "an elicitation/create is a JSON-RPC request: {ask}");
    assert_eq!(ask["method"], "elicitation/create", "the server asks with elicitation/create: {ask}");
    let id = &ask["id"];
    assert!(id.is_string() || id.is_number(), "the elicitation/create request carries a JSON-RPC id the client answers with: {ask}");
    let p = ask.get("params").unwrap_or_else(|| panic!("the elicitation/create request has no params: {ask}"));
    assert_eq!(p["message"], json!(message), "the message is exactly the contract's: {p}");
    assert_eq!(p["requestedSchema"], schema, "the requestedSchema is exactly the contract's flat confirm object: {p}");
    let mut keys: Vec<&str> = p.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    keys.sort_unstable();
    assert_eq!(keys, vec!["message", "requestedSchema"], "the params are exactly message + requestedSchema: {p}");
    assert!(!json_has_key(p, "url"), "form mode only: no url-mode field: {p}");
    assert!(!json_has_string(p, "url"), "form mode only: no url-mode value: {p}");
    let props = p["requestedSchema"]["properties"].as_object().unwrap_or_else(|| panic!("the requestedSchema has a properties object: {p}"));
    assert_eq!(props.keys().map(String::as_str).collect::<Vec<_>>(), vec!["confirm"], "the one input is `confirm`: {p}");
    let prop = &p["requestedSchema"]["properties"]["confirm"];
    assert_eq!(prop["type"], "boolean", "the confirm input is a boolean: {p}");
    assert!(prop["title"].is_string() && prop["description"].is_string(), "the confirm input has a title and a description: {p}");
    assert_eq!(p["requestedSchema"]["required"], json!(["confirm"]), "`confirm` is required: {p}");
    for name in props.keys() {
        assert!(!secret_like(name), "the confirm question asks for no secret-like field, got `{name}`: {p}");
    }
}

/// Check one overwrite `elicitation/create` request against contract section 3b.
fn check_confirm_ask(ask: &Value, file: &str) {
    check_confirm_form(ask, overwrite_message_for(file), confirm_schema());
}

/// Check one app-edit `elicitation/create` request against contract section 3c.
fn check_edit_ask(ask: &Value, tool: &str) {
    check_confirm_form(ask, edit_message_for(tool), edit_confirm_schema());
}

/// The JSON body inside a successful tool result's `<untrusted-data ...>` marker.
fn data_object(result: &Value) -> Value {
    let body = body_text(result);
    serde_json::from_str(&body).unwrap_or_else(|e| panic!("the tool result is not the JSON of the data marker ({e}): {}", clip(&body)))
}

/// A successful tool result's data.
fn ok_data(result: &Value) -> Value {
    assert_ne!(result["isError"], true, "the tool had to succeed: {result}");
    data_object(result)
}

/// A refused tool result's text; fails when the tool did not refuse with `isError: true`.
fn error_text(result: &Value) -> String {
    assert_eq!(result["isError"], true, "the tool had to refuse with a tool error (`isError: true`): {result}");
    body_text(result)
}

/// The shared refusal rules of contract section 5: a tool error whose text says what happened, plus the case's
/// distinguishing words. A tool failure is an `isError` result, not a JSON-RPC error, so no diagnostic code is
/// required (survey doubt 11).
fn check_refusal(text: &str, extra: &[&str]) {
    let low = text.to_ascii_lowercase();
    assert!(!low.trim().is_empty(), "the refusal carries a message: {text:?}");
    for e in extra {
        assert!(low.contains(&e.to_ascii_lowercase()), "the refusal must say `{e}`: {text}");
    }
}

fn clip(s: &str) -> String {
    let mut t: String = s.chars().take(600).collect();
    if t.len() < s.len() {
        t.push_str(" ...");
    }
    t
}

/// 1. A client that declared elicitation gets the `elicitation/create` request of a `simulate` with no open circuit;
///    accept opens the accepted path and runs the tool, and that answer is the same as open_circuit + simulate.
#[test]
fn accept_opens_the_file_and_the_tool_runs() {
    let mut m = Mcp::start("accept", elicitation());
    let path = m.circuit();
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");
    assert_eq!(m.asks.len(), 1, "one missing path is one question: {:?}", m.asks);

    m.answer("accept", Some(json!({"path": path.clone()})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered call gets its tool result, not a JSON-RPC error: {reply}");
    let data = ok_data(&reply["result"]);
    assert_eq!(data["analysis"], "op", "the accepted file ran the analysis: {data}");
    let vout = data["nodeVoltages"]["V(OUT)"].as_f64().unwrap_or_else(|| panic!("the divider's operating point has V(OUT): {data}"));
    assert!((vout - 5.0).abs() < 1e-6, "the divider's V(OUT) is 5 V, got {vout}: {data}");

    // accept is open_circuit + the tool: the session's circuit is the file the user named
    let g = ok_data(&m.call_tool("get_circuit", json!({})));
    assert_eq!(g["path"], json!(path.clone()), "the accepted path is the open document, as open_circuit opens it: {g}");

    // the same call with that document opened explicitly gives the same answer, byte for byte
    m.call_tool("open_circuit", json!({"path": path}));
    let again = ok_data(&m.call_tool("simulate", json!({"analysis": "op"})));
    assert_eq!(
        serde_json::to_string(&again).unwrap(),
        serde_json::to_string(&data).unwrap(),
        "accept + simulate is exactly open_circuit + simulate (same document, same arguments)"
    );
    m.finish();
}

/// 2. `fmea` elicits the same way; a relative accepted path is resolved against the server's working directory and
///    the failure analysis runs on that circuit.
#[test]
fn an_accepted_relative_path_runs_fmea() {
    let mut m = Mcp::start("fmea", elicitation());
    let call = m.send("tools/call", json!({"name": "fmea", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "fmea");

    m.answer("accept", Some(json!({"path": "divider.bsc"})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered fmea gets its tool result: {reply}");
    let result = reply["result"].clone();
    let data = ok_data(&result);
    assert!(
        data["faultsRun"].as_u64().unwrap_or(0) >= 1,
        "the accepted circuit ran the failure analysis (one fault per part row at least): {data}"
    );
    assert!(data["partsTotal"].as_u64().unwrap_or(0) >= 3, "the divider's parts are in the analysis: {data}");
    let file = data["file"].as_str().unwrap_or_else(|| panic!("fmea names the circuit it read: {data}")).replace('\\', "/");
    assert!(file.ends_with("divider.bsc"), "the relative accepted path resolved to the working directory's divider.bsc, got {file}: {data}");
    m.finish();
}

/// 3. Decline: the tool refuses with the declined sentence, nothing runs, no file is opened, and there is no retry.
#[test]
fn decline_is_refused_and_nothing_runs() {
    let mut m = Mcp::start("decline", elicitation());
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");

    m.answer("decline", None);
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "a declined ask answers the tool call with a tool error, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["declined", "circuit file", "nothing ran"]);
    m.drain(NO_ASK_WAIT);
    assert_eq!(m.asks.len(), 1, "a declined question is not asked again: {:?}", m.asks);

    // nothing was opened by the declined ask
    let g = ok_data(&m.call_tool("get_circuit", json!({})));
    assert!(g["path"].is_null(), "a declined elicitation opens no file: {g}");
    m.finish();
}

/// 4. Cancel: the tool refuses with the cancelled sentence, nothing runs, no file is opened, no retry.
#[test]
fn cancel_is_a_refusal_with_the_cancelled_note() {
    let mut m = Mcp::start("cancel", elicitation());
    let call = m.send("tools/call", json!({"name": "fmea", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "fmea");

    m.answer("cancel", None);
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "a cancelled ask answers the tool call with a tool error, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["cancelled", "nothing ran"]);
    m.drain(NO_ASK_WAIT);
    assert_eq!(m.asks.len(), 1, "a cancelled question is not asked again: {:?}", m.asks);

    let g = ok_data(&m.call_tool("get_circuit", json!({})));
    assert!(g["path"].is_null(), "a cancelled elicitation opens no file: {g}");
    m.finish();
}

/// 5. A client that did not declare elicitation is never asked: the tool refuses with today's error plus the "does
///    not declare elicitation / open one first" sentence, and the same client runs normally once a circuit is open.
#[test]
fn a_client_without_elicitation_is_never_asked_and_gets_a_clear_refusal() {
    let mut m = Mcp::start("nocaps", json!({}));
    // the server does not advertise an elicitation capability of its own: asking is the client's choice
    assert!(
        m.init["result"]["capabilities"].get("elicitation").is_none(),
        "the server capabilities do not grow an `elicitation` member: {}",
        m.init["result"]["capabilities"]
    );
    let reply = m.rpc("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    assert!(reply.get("error").is_none(), "the refusal is a tool result, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["does not declare elicitation", "circuit file", "open_circuit"]);

    // never asked, not even after the answer
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "a client that did not declare clientCapabilities.elicitation is never asked: {:?}", m.asks);

    // the capability is only needed for the missing input: with a circuit open the same client runs normally
    let path = m.circuit();
    m.call_tool("open_circuit", json!({"path": path}));
    let data = ok_data(&m.call_tool("simulate", json!({"analysis": "op"})));
    assert!(data["nodeVoltages"].is_object(), "the same client simulates an open circuit: {data}");
    m.finish();
}

/// 6. An unanswered request is refused with the timeout sentence after the server's wait; it is not retried.
#[test]
fn an_unanswered_request_times_out_and_changes_nothing() {
    let ms = TIMEOUT_MS.to_string();
    let mut m = Mcp::start_with("timeout", elicitation(), &[("BSPICE_ELICIT_TIMEOUT_MS", ms.as_str())]);
    // The clock starts before the request is written, so it covers the whole ask delivery and the server's wait. The old
    // clock started after the ask arrived and required only half of the granted wait: a scheduling delay between the ask
    // and that clock shortened what it measured, so a server timeout of 600 ms could be argued by 300 ms or less. The
    // bound now is the granted wait itself, the one the server was started with in this run; its multiple is the
    // measured ratio of that case (the whole case took 1.04-1.19 s around the 600 ms grant), not a fixed wall time.
    let start = Instant::now();
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");
    let asked = start.elapsed();

    // never answer: the server must give up on its own and refuse the call
    let reply = m.wait_reply(call, Duration::from_secs(30));
    let waited = start.elapsed();
    assert!(reply.get("error").is_none(), "the timeout is a tool error, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["did not answer", "nothing ran"]);
    println!("elicitation timeout: the ask arrived {asked:?} after the request went out, the refusal {waited:?} (granted {TIMEOUT_MS} ms)");
    assert!(
        waited >= Duration::from_millis(TIMEOUT_MS),
        "the server refused {waited:?} after the request went out ({asked:?} to the ask), under the {TIMEOUT_MS} ms it granted the client in this run: it must wait for the answer"
    );
    assert_eq!(m.asks.len(), 1, "a timeout is one question, never a retry: {:?}", m.asks);
    // nothing was opened by the timed-out ask
    m.drain(NO_ASK_WAIT);
    let g = ok_data(&m.call_tool("get_circuit", json!({})));
    assert!(g["path"].is_null(), "a timed-out elicitation opens no file: {g}");
    m.finish();
}

/// 7. The question is form mode only and asks for no secret: one flat `path` string, no url/mode field, no
///    password/token-like property, no secret in the message; the accept carries the path and nothing else.
#[test]
fn the_elicitation_never_asks_for_secrets_or_url_mode() {
    let mut m = Mcp::start("secrets", elicitation());
    let path = m.circuit();
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");

    // stated again on its own so a failure names the rule, not the shape helper
    let p = &ask["params"];
    assert!(!json_has_key(p, "url"), "the client declared form mode only: no url-mode field: {p}");
    assert!(!json_has_string(p, "url"), "the client declared form mode only: no url-mode value: {p}");
    let schema = &p["requestedSchema"];
    let props = schema["properties"].as_object().unwrap_or_else(|| panic!("the requestedSchema has properties: {schema}"));
    assert_eq!(props.len(), 1, "the elicitation asks for one input, the path: {schema}");
    let props_json = json!(props);
    for w in ["password", "passphrase", "secret", "token", "api key", "api_key", "credential", "private key", "authorization"] {
        assert!(!props_json.to_string().to_ascii_lowercase().contains(w), "the requestedSchema asks for no secret (`{w}`): {schema}");
        assert!(!p["message"].as_str().unwrap_or("").to_ascii_lowercase().contains(w), "the message asks for no secret (`{w}`): {p}");
    }
    assert_eq!(props.keys().next().map(String::as_str), Some("path"), "the one input is `path`: {schema}");

    m.answer("accept", Some(json!({"path": path})));
    let data = ok_data(&m.wait_reply(call, LIMIT)["result"]);
    assert_eq!(data["analysis"], "op", "the form was answered with the path and the tool ran: {data}");
    m.finish();
}

/// 8. A `tools/call` carrying `_meta.progressToken` still elicits and gets its result; the token is not put in the
///    question, and any progress notification carries that same token.
#[test]
fn a_progress_token_survives_the_elicitation_round_trip() {
    let mut m = Mcp::start("progress", elicitation());
    let path = m.circuit();
    let token = "tok-elicit-42";
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}, "_meta": {"progressToken": token}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");
    assert!(ask["params"].get("progressToken").is_none(), "the client's progress token is not put in the question: {ask}");

    m.answer("accept", Some(json!({"path": path})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the progress-carrying call gets its result: {reply}");
    let data = ok_data(&reply["result"]);
    assert_eq!(data["analysis"], "op", "the call ran through the elicitation round trip: {data}");
    for n in &m.notes {
        if n["method"] == "notifications/progress" {
            assert_eq!(n["params"]["progressToken"], json!(token), "every progress notification carries the request's token: {n}");
        }
    }
    m.finish();
}

/// 9. With a document open there is nothing to ask: an elicitation-declaring client gets no request and the tool runs.
#[test]
fn an_open_circuit_is_not_elicited() {
    let mut m = Mcp::start("opendoc", elicitation());
    let path = m.circuit();
    m.call_tool("open_circuit", json!({"path": path}));
    let data = ok_data(&m.call_tool("simulate", json!({"analysis": "op"})));
    assert_eq!(data["analysis"], "op", "the open document ran the analysis: {data}");
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "an open document needs no question: {:?}", m.asks);
    m.finish();
}

/// 10. `fmea` with its `path` given needs no question: it reads that file (and does not open it as the session's
///     document, as today).
#[test]
fn fmea_with_its_path_is_not_elicited() {
    let mut m = Mcp::start("fmeapath", elicitation());
    let path = m.circuit();
    let data = ok_data(&m.call_tool("fmea", json!({"analysis": "op", "path": path})));
    assert!(data["faultsRun"].as_u64().unwrap_or(0) >= 1, "the explicit path ran the failure analysis: {data}");
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "fmea with its path asks nothing: {:?}", m.asks);
    let g = ok_data(&m.call_tool("get_circuit", json!({})));
    assert!(g["path"].is_null(), "fmea with an explicit path does not open the file as the session document: {g}");
    m.finish();
}

/// 11. The question is shared: `tolerance` (another tool of the set) asks the same question and runs the analysis on
///     the accepted file.
#[test]
fn tolerance_asks_and_runs_on_the_accepted_file() {
    let mut m = Mcp::start("tolerance", elicitation());
    let path = m.circuit();
    let args = json!({"analysis": "op", "mode": "mc", "runs": 3, "seed": 1,
                      "measurements": [{"name": "Vout", "kind": "final", "signal": "V(OUT)"}]});
    let call = m.send("tools/call", json!({"name": "tolerance", "arguments": args}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "tolerance");

    m.answer("accept", Some(json!({"path": path})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered tolerance call gets its tool result: {reply}");
    let data = ok_data(&reply["result"]);
    assert_eq!(data["analysis"], "op", "the accepted file ran the tolerance analysis: {data}");
    assert_eq!(data["runs"], 3, "the requested runs ran on the accepted file: {data}");
    m.finish();
}

/// 12. `measure` is deliberately not in the set: with no results its missing input is a simulation, which a path
///     cannot provide, so it keeps today's error and is never asked, although the client declared elicitation.
#[test]
fn measure_keeps_its_error_and_is_not_elicited() {
    let mut m = Mcp::start("measureskip", elicitation());
    let args = json!({"measurements": [{"name": "Vout", "kind": "final", "signal": "V(OUT)"}]});
    let reply = m.rpc("tools/call", json!({"name": "measure", "arguments": args}));
    assert!(reply.get("error").is_none(), "measure answers a tool result: {reply}");
    let text = error_text(&reply["result"]);
    assert!(
        text.to_ascii_lowercase().contains("no simulation results yet"),
        "measure keeps its normal error (a path would not give it a run to read): {text}"
    );
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "measure is never asked for a circuit file: {:?}", m.asks);
    m.finish();
}

/// 13. An overwrite asks first (the tracker proof's overwrite half): `get_report` to an existing `out` sends the
///     confirm question; accept with `confirm: true` replaces the file, and the session remembers the path it was
///     allowed to write (a second report to it is not asked again).
#[test]
fn an_overwrite_asks_first_and_accept_replaces_the_file() {
    let mut m = Mcp::start("overwrite", elicitation());
    let path = m.circuit();
    m.call_tool("open_circuit", json!({"path": path}));
    let out = m.dir.join("work").join("report.html").to_string_lossy().to_string();
    std::fs::write(&out, "OLD REPORT\n").unwrap();

    let call = m.send("tools/call", json!({"name": "get_report", "arguments": {"out": out, "sections": ["summary"]}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_confirm_ask(&ask, &out);
    m.answer("accept", Some(json!({"confirm": true})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered report gets its tool result: {reply}");
    let data = ok_data(&reply["result"]);
    assert_eq!(
        data["out"].as_str().map(|s| s.replace('\\', "/")),
        Some(out.replace('\\', "/")),
        "the report was written to the path the question named: {data}"
    );
    let written = std::fs::read_to_string(&out).unwrap();
    assert_ne!(written, "OLD REPORT\n", "accept replaced the existing file");
    assert!(written.to_ascii_lowercase().contains("<html"), "the report HTML was written: {:.200}", written);

    // a path this session was allowed to write is not asked about again
    let again = ok_data(&m.call_tool("get_report", json!({"out": out, "sections": ["summary"]})));
    assert!(again["bytes"].as_u64().unwrap_or(0) > 0, "the second report wrote a page: {again}");
    assert!(
        std::fs::read_to_string(&out).unwrap().to_ascii_lowercase().contains("<html"),
        "the second report replaced the file with its page"
    );
    m.drain(NO_ASK_WAIT);
    assert_eq!(m.asks.len(), 1, "a path the user already allowed is not asked about again: {:?}", m.asks);
    m.finish();
}

/// 14. A declined overwrite writes nothing: the file stays byte for byte and the tool refuses naming the kept file.
#[test]
fn a_declined_overwrite_keeps_the_file() {
    let mut m = Mcp::start("owdecline", elicitation());
    let path = m.circuit();
    m.call_tool("open_circuit", json!({"path": path}));
    let out = m.dir.join("work").join("keep.html").to_string_lossy().to_string();
    std::fs::write(&out, "OLD REPORT\n").unwrap();

    let call = m.send("tools/call", json!({"name": "get_report", "arguments": {"out": out, "sections": ["summary"]}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_confirm_ask(&ask, &out);
    m.answer("decline", None);
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "a declined overwrite answers a tool error, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["kept the existing file", "nothing was written"]);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "OLD REPORT\n", "a declined overwrite leaves the file byte for byte");
    m.finish();
}

/// 15. Without the capability today's behaviour stays: the existing file is replaced silently and the client is
///     never asked.
#[test]
fn a_client_without_elicitation_overwrites_as_today() {
    let mut m = Mcp::start("ownocaps", json!({}));
    let path = m.circuit();
    m.call_tool("open_circuit", json!({"path": path}));
    let out = m.dir.join("work").join("silent.html").to_string_lossy().to_string();
    std::fs::write(&out, "OLD REPORT\n").unwrap();

    let data = ok_data(&m.call_tool("get_report", json!({"out": out, "sections": ["summary"]})));
    assert_eq!(
        data["out"].as_str().map(|s| s.replace('\\', "/")),
        Some(out.replace('\\', "/")),
        "the report was written to the existing path: {data}"
    );
    assert_ne!(
        std::fs::read_to_string(&out).unwrap(),
        "OLD REPORT\n",
        "a client without elicitation keeps today's silent overwrite"
    );
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "a client without elicitation is never asked, not even before an overwrite: {:?}", m.asks);
    m.finish();
}

/// 16. An edit of the circuit open in the user's window asks first (the tracker proof's edit half): the fake window
///     receives the `set_param` only after `confirm: true`, then the normal tool result comes back.
#[test]
fn an_edit_of_the_open_window_asks_first() {
    let dir = sandbox("appedit");
    let app = fake_app(&dir);
    let mut m = Mcp::start_app(elicitation(), app.port, dir);
    let call = m.send("tools/call", json!({"name": "set_param", "arguments": {"id": "R1", "key": "r", "value": 2200}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_edit_ask(&ask, "set_param");
    assert_eq!(
        app.forwarded("set_param"),
        0,
        "the edit is not forwarded before the question is answered: {:?}",
        app.methods()
    );

    m.answer("accept", Some(json!({"confirm": true})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered edit gets its tool result: {reply}");
    assert_ne!(reply["result"]["isError"], true, "the edit was applied in the window: {reply}");
    assert_eq!(
        app.forwarded("set_param"),
        1,
        "the edit was forwarded exactly once, after the answer: {:?}",
        app.methods()
    );
    m.finish();
}

/// 17. A declined edit never reaches the window: the tool refuses with the "did not allow changes" sentence and the
///     fake window receives no `set_param`.
#[test]
fn a_declined_edit_is_not_forwarded() {
    let dir = sandbox("appeditdecline");
    let app = fake_app(&dir);
    let mut m = Mcp::start_app(elicitation(), app.port, dir);
    let call = m.send("tools/call", json!({"name": "set_param", "arguments": {"id": "R1", "key": "r", "value": 2200}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_edit_ask(&ask, "set_param");

    m.answer("decline", None);
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "a declined edit answers a tool error, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["did not allow changes", "nothing was changed"]);
    assert_eq!(
        app.forwarded("set_param"),
        0,
        "a declined edit never reaches the window: {:?}",
        app.methods()
    );
    m.finish();
}

/// 18. Without the capability the edit is forwarded as today: no question, one `set_param` in the window.
#[test]
fn a_client_without_elicitation_edits_as_today() {
    let dir = sandbox("appeditnocaps");
    let app = fake_app(&dir);
    let mut m = Mcp::start_app(json!({}), app.port, dir);
    let reply = m.rpc("tools/call", json!({"name": "set_param", "arguments": {"id": "R1", "key": "r", "value": 2200}}));
    assert!(reply.get("error").is_none(), "the edit answers a tool result: {reply}");
    assert_ne!(reply["result"]["isError"], true, "the edit was applied as today: {reply}");
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "a client without elicitation is never asked before an edit: {:?}", m.asks);
    assert_eq!(
        app.forwarded("set_param"),
        1,
        "the edit was forwarded as today: {:?}",
        app.methods()
    );
    m.finish();
}

/// 19. In app mode with an unsaved window circuit and no `out`, the overwrite question names the file the report
///     actually writes: `%TEMP%\<circuit name>-report.html`, not another path (MINOR 1).
#[test]
fn an_app_report_without_out_asks_about_the_file_it_writes() {
    let dir = sandbox("appreport");
    let app = fake_app_unsaved(&dir);
    let mut m = Mcp::start_app(elicitation(), app.port, dir);
    // The window's circuit was never saved, so the report goes to the temp folder under the document's name
    // ("RC step" -> rc-step, the editor's slug rule).
    let out = std::env::temp_dir().join("rc-step-report.html");
    let shown = out.to_string_lossy().to_string();
    std::fs::write(&out, "OLD REPORT\n").unwrap();

    let call = m.send("tools/call", json!({"name": "get_report", "arguments": {"sections": ["summary"]}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_confirm_ask(&ask, &shown);
    m.answer("accept", Some(json!({"confirm": true})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered report gets its tool result: {reply}");
    let data = ok_data(&reply["result"]);
    assert_eq!(
        data["out"].as_str().map(|s| s.replace('\\', "/")),
        Some(shown.replace('\\', "/")),
        "the report was written to the file the question named: {data}"
    );
    assert_ne!(
        std::fs::read_to_string(&out).unwrap(),
        "OLD REPORT\n",
        "accept replaced the file the question named"
    );
    m.finish();
    let _ = std::fs::remove_file(&out);
}

/// 20. A declined question on a task-augmented `tools/call` refuses that call with the same `isError` tool result a
///     plain call gets, not a JSON-RPC error (MINOR 2).
#[test]
fn a_declined_task_question_is_a_tool_error() {
    let mut m = Mcp::start("taskdecline", elicitation());
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}, "task": {"ttl": 60000}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");

    m.answer("decline", None);
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "a declined task question answers a tool error, not a JSON-RPC error: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["declined", "circuit file", "nothing ran"]);
    assert!(reply["result"].get("task").is_none(), "a refused question creates no task: {reply}");
    m.finish();
}

/// 21. A task-augmented call from a client without the capability gets the missing-input note in its stored result:
///     the task's `isError` result is the plain call's result (the note included) (MINOR 2).
#[test]
fn a_task_without_elicitation_carries_the_note() {
    let mut m = Mcp::start("tasknocaps", json!({}));
    let reply = m.rpc("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}, "task": {"ttl": 60000}}));
    assert!(reply.get("error").is_none(), "the task is created: {reply}");
    let id = reply["result"]["task"]["taskId"]
        .as_str()
        .unwrap_or_else(|| panic!("the reply is a CreateTaskResult: {reply}"))
        .to_string();
    let got = m.rpc("tasks/result", json!({"taskId": id}));
    assert!(got.get("error").is_none(), "the task result is available: {got}");
    let mut task = got["result"].clone();
    let text = error_text(&task);
    check_refusal(&text, &["does not declare elicitation", "circuit file", "open_circuit"]);
    if let Some(o) = task.as_object_mut() {
        o.remove("_meta"); // tasks/result adds the related-task metadata to the reply, not to the tool result
    }

    // the plain call on the same session refuses with exactly the same CallToolResult (same document, same note)
    let plain = m.rpc("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    assert!(plain.get("error").is_none(), "the plain call answers a tool result: {plain}");
    assert_eq!(
        serde_json::to_string(&plain["result"]).unwrap(),
        serde_json::to_string(&task).unwrap(),
        "the task's stored result is exactly the plain call's, the capability note included"
    );
    m.finish();
}

/// 22. A present-but-empty `path` is missing, not a path: `open_circuit {"path": ""}` asks for a file, as a call
///     with no `path` does (NIT 5).
#[test]
fn an_empty_path_argument_asks_for_the_path() {
    let mut m = Mcp::start("emptypath", elicitation());
    let path = m.circuit();
    let call = m.send("tools/call", json!({"name": "open_circuit", "arguments": {"path": ""}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_path_ask(&ask, "open_circuit", "a file path");

    m.answer("accept", Some(json!({"path": path.clone()})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered open_circuit gets its tool result: {reply}");
    assert_ne!(reply["result"]["isError"], true, "the accepted path opened: {reply}");
    let g = ok_data(&m.call_tool("get_circuit", json!({})));
    assert_eq!(g["path"], json!(path.clone()), "the accepted path is the open document: {g}");
    m.finish();
}

/// 23. An `out` that is the circuit file itself is refused before any question: no ask whose accept could not be
///     honoured (NIT 6).
#[test]
fn an_out_that_is_the_circuit_file_asks_nothing_and_is_refused() {
    let ms = "500".to_string();
    let mut m = Mcp::start_with("samefile", elicitation(), &[("BSPICE_ELICIT_TIMEOUT_MS", ms.as_str())]);
    let path = m.circuit();
    let before = std::fs::read_to_string(&path).unwrap();
    m.call_tool("open_circuit", json!({"path": path.clone()}));

    let reply = m.rpc("tools/call", json!({"name": "get_report", "arguments": {"out": path.clone(), "sections": ["summary"]}}));
    assert!(reply.get("error").is_none(), "the refusal is a tool result: {reply}");
    let text = error_text(&reply["result"]);
    check_refusal(&text, &["is the circuit file itself", "it was not written"]);
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "an `out` the report refuses is not asked about: {:?}", m.asks);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "the circuit file is untouched");
    m.finish();
}

// ------------------------------------------------ the 2026-07-28 InputRequiredResult (M2b, cases T1-T10)
//
// In the `2026-07-28` era the server sends no server -> client request for a question: the `tools/call` reply is an
// `InputRequiredResult`,
//
//   {"resultType":"input_required","inputRequests":{"<key>":{"method":"elicitation/create","params":{
//     "mode":"form","message":...,"requestedSchema":...}}}}
//
// and the client retries the same call (a NEW JSON-RPC id - nothing may be keyed on the id) with
// `params.inputResponses`, keyed like `inputRequests`. Each value is the old era's answer object `{action, content}`
// and is validated by the same code, so decline/cancel/unusable give the same sentences. The keys are server-assigned
// identifiers (`path` for the circuit, `overwrite` for the file question, `edit` for the window edit), never an id and
// never a counter. The server is stateless between requests: the retry carries every answer it holds, and a call can
// ask up to two questions (the circuit, then the overwrite). The capability is THIS request's
// `_meta["io.modelcontextprotocol/clientCapabilities"].elicitation` only (never `initialize`); a question needed
// without it is `-32021` MISSING_REQUIRED_CLIENT_CAPABILITY with `data.requiredCapabilities.elicitation`.

/// The revision these cases drive, and the one the server serves as its "modern" era.
const MODERN_ERA: &str = "2026-07-28";

/// The `_meta` a `2026-07-28` client puts on every request: the revision, this request's capabilities and its name.
fn modern_era_meta(capabilities: Value) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": MODERN_ERA,
        "io.modelcontextprotocol/clientCapabilities": capabilities,
        "io.modelcontextprotocol/clientInfo": {"name": "mcp-elicit-modern-test", "version": "0"}
    })
}

/// A `bspice mcp` child spoken to as a `2026-07-28` client: no `initialize`, the era `_meta` on every request. Every
/// server -> client request it sends is recorded (a modern server must send none) and every notification too.
struct ModernMcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    id: i64,
    /// The capability object `send_modern` puts in `_meta.clientCapabilities`.
    caps: Value,
    /// Every server -> client request the child sent (there must be none), whole.
    asks: Vec<Value>,
    /// Every other notification the child sent, whole (task status, progress).
    notes: Vec<Value>,
    /// `params` of every `notifications/tasks/status`, in order.
    statuses: Vec<Value>,
    /// The sandbox: `work/divider.bsc` is the circuit a case accepts.
    dir: PathBuf,
    reaped: bool,
}

impl ModernMcp {
    fn start(name: &str) -> ModernMcp {
        ModernMcp::start_with(name, elicitation())
    }

    fn start_with(name: &str, capabilities: Value) -> ModernMcp {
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
            // The modern era never waits for an answer; a regression that sends a bare request must not hang the case.
            .env("BSPICE_ELICIT_TIMEOUT_MS", "5000")
            .current_dir(dir.join("work"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = channel();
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
        ModernMcp { child, stdin: Some(stdin), lines, id: 0, caps: capabilities, asks: vec![], notes: vec![], statuses: vec![], dir, reaped: false }
    }

    /// The absolute path of the circuit the case accepts.
    fn circuit(&self) -> String {
        self.dir.join("work").join("divider.bsc").to_string_lossy().to_string()
    }

    fn write(&mut self, v: Value) {
        let stdin = self.stdin.as_mut().expect("the child's stdin is open");
        writeln!(stdin, "{v}").unwrap();
        stdin.flush().unwrap();
    }

    /// Send a request as it is (an old-era `initialize`, which carries no `_meta`); returns its id.
    fn send(&mut self, method: &str, params: Value) -> i64 {
        self.id += 1;
        let id = self.id;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// Send a `2026-07-28` request with the case's capabilities on it; returns its id.
    fn send_modern(&mut self, method: &str, params: Value) -> i64 {
        let caps = self.caps.clone();
        self.send_modern_with(caps, method, params)
    }

    /// Send a `2026-07-28` request declaring `caps` on this request only.
    fn send_modern_with(&mut self, caps: Value, method: &str, mut params: Value) -> i64 {
        params["_meta"] = modern_era_meta(caps);
        self.send(method, params)
    }

    /// Keep a line for the case's assertions: a server request, a task status or another notification.
    fn record(&mut self, v: &Value) {
        if v.get("method").is_none() {
            return;
        }
        if v.get("id").is_some() {
            self.asks.push(v.clone());
        } else if v.get("method").and_then(Value::as_str) == Some("notifications/tasks/status") {
            self.statuses.push(v["params"].clone());
        } else {
            self.notes.push(v.clone());
        }
    }

    /// The next line, within `limit`; a server request is recorded before it is returned.
    fn next(&mut self, limit: Duration, what: &str) -> Value {
        let line = self.lines.recv_timeout(limit).unwrap_or_else(|_| panic!("bspice mcp sent nothing within {limit:?} while waiting for {what}"));
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bspice mcp wrote a line that is not JSON ({e}): {line}"));
        self.record(&v);
        v
    }

    /// The reply to request `id`; notifications and any server request are recorded and skipped.
    fn wait_reply(&mut self, id: i64, limit: Duration) -> Value {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "bspice mcp did not answer request id {id} within {limit:?}: the call hangs");
            let v = self.next(left, &format!("the reply to id {id}"));
            if v.get("method").is_some() {
                continue;
            }
            match v.get("id").and_then(Value::as_i64) {
                Some(got) if got == id => return v,
                other => panic!("bspice mcp answered id {other:?} while the case waited for id {id}: {v}"),
            }
        }
    }

    fn rpc_modern(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_modern(method, params);
        self.wait_reply(id, LIMIT)
    }

    /// A `tools/call` whose reply must be a `CallToolResult` (tool errors are checked by the case).
    fn call_modern(&mut self, tool: &str, args: Value) -> Value {
        let reply = self.rpc_modern("tools/call", json!({"name": tool, "arguments": args}));
        assert!(reply.get("error").is_none(), "`{tool}` failed with a JSON-RPC error: {reply}");
        reply.get("result").cloned().unwrap_or_else(|| panic!("`{tool}` has no result: {reply}"))
    }

    /// Watch for `wait` without answering: every line is recorded (the "never asked" cases assert `asks` is empty).
    fn drain(&mut self, wait: Duration) {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bspice mcp wrote a line that is not JSON ({e}): {line}"));
                    self.record(&v);
                }
                Err(_) => return,
            }
        }
    }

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

impl Drop for ModernMcp {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The `inputRequests` keys of an `InputRequiredResult`, sorted.
fn input_request_keys(reply: &Value) -> Vec<String> {
    let mut keys: Vec<String> = reply["result"]["inputRequests"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    keys.sort_unstable();
    keys
}

/// T1. A modern `tools/call` that needs input answers an `InputRequiredResult` (not a `CallToolResult`): the question
/// is inside `inputRequests`, keyed `path`, with `mode: "form"`; no server -> client request is sent and the tool does
/// not run.
#[test]
fn t1_a_modern_call_gets_an_input_required_result_and_no_server_request() {
    let mut m = ModernMcp::start("t1");
    let call = m.send_modern("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "an unanswered modern call is a result, not a JSON-RPC error: {reply}");
    let r = &reply["result"];
    assert_eq!(r["resultType"], "input_required", "the InputRequiredResult is the discriminator: {r}");
    assert!(r.get("content").is_none() && r.get("isError").is_none(), "an InputRequiredResult is not a CallToolResult: {r}");
    assert_eq!(input_request_keys(&reply), vec!["path".to_string()], "one question, keyed `path` (a server-assigned identifier): {r}");
    let entry = &r["inputRequests"]["path"];
    assert_eq!(entry["method"], "elicitation/create", "the question stays elicitation/create inside inputRequests: {entry}");
    let p = &entry["params"];
    assert_eq!(p["mode"], "form", "every 2026-07-28 request carries its mode: {p}");
    assert_eq!(p["message"], json!(message_for("simulate")), "the message is today's: {p}");
    assert_eq!(p["requestedSchema"], requested_schema(), "the schema is today's: {p}");
    let mut pkeys: Vec<String> = p.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    pkeys.sort_unstable();
    assert_eq!(pkeys, vec!["message".to_string(), "mode".to_string(), "requestedSchema".to_string()], "params are mode + message + requestedSchema: {p}");
    assert_eq!(r["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "bspice", "the result names the server: {r}");
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "the modern era sends no server -> client request: {:?}", m.asks);
    let g = ok_data(&m.call_modern("get_circuit", json!({})));
    assert!(g["path"].is_null(), "the tool did not run (no circuit was opened): {g}");
    m.finish();
}

/// T2. The old era is byte-identical: an `initialize` client gets the plain `elicitation/create` request with `params`
/// exactly message + requestedSchema (no `mode`, no era members), answers by JSON-RPC id, and the reply carries no
/// `resultType`. (The 23 old-era cases above stay as they are; this pins the era split from the modern file's side.)
#[test]
fn t2_the_old_era_question_and_result_are_unchanged() {
    let mut m = Mcp::start("t2-old", elicitation());
    let path = m.circuit();
    let call = m.send("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");
    let p = &ask["params"];
    assert!(p.get("mode").is_none(), "the old era's params carry no mode: {p}");
    assert!(p.get("inputRequests").is_none() && ask.get("resultType").is_none(), "the old era question has no result-era members: {ask}");
    m.answer("accept", Some(json!({"path": path.clone()})));
    let reply = m.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the answered call gets its result: {reply}");
    let r = &reply["result"];
    assert!(r.get("resultType").is_none(), "old-era results carry no resultType: {r}");
    assert!(r.get("inputRequests").is_none(), "old-era results carry no inputRequests: {r}");
    let data = ok_data(r);
    assert_eq!(data["analysis"], "op", "the accepted file ran the analysis: {data}");
    m.finish();
}

/// T3. The retry (a new JSON-RPC id) carrying `inputResponses.path` is used, not asked again: the normal
/// `CallToolResult` comes back and the accepted file is opened as the session document.
#[test]
fn t3_a_modern_retry_with_input_responses_runs_the_tool() {
    let mut m = ModernMcp::start("t3");
    let path = m.circuit();
    let first = m.send_modern("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let asked = m.wait_reply(first, LIMIT);
    assert_eq!(asked["result"]["resultType"], "input_required", "round 1 asks for the circuit: {asked}");
    let retry = m.send_modern(
        "tools/call",
        json!({"name": "simulate", "arguments": {"analysis": "op"},
               "inputResponses": {"path": {"action": "accept", "content": {"path": path.clone()}}}}),
    );
    assert_ne!(retry, first, "the retry is a new JSON-RPC id");
    let reply = m.wait_reply(retry, LIMIT);
    assert!(reply.get("error").is_none(), "the answered retry gets its tool result: {reply}");
    let r = &reply["result"];
    assert_eq!(r["resultType"], "complete", "the retry's result is a CallToolResult: {r}");
    assert!(r.get("inputRequests").is_none(), "an answered call is not asked again: {r}");
    let data = ok_data(r);
    let vout = data["nodeVoltages"]["V(OUT)"].as_f64().unwrap_or_else(|| panic!("the divider's operating point has V(OUT): {data}"));
    assert!((vout - 5.0).abs() < 1e-6, "the divider's V(OUT) is 5 V, got {vout}: {data}");
    assert_eq!(data["mode"], "headless", "the accepted file ran headless: {data}");
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "the modern era sent no server -> client request: {:?}", m.asks);
    let g = ok_data(&m.call_modern("get_circuit", json!({})));
    assert_eq!(g["path"], json!(path.clone()), "the accepted path is the open document, as open_circuit opens it: {g}");
    m.finish();
}

/// T4. The retry's answer is validated exactly as the old era's answer: decline and cancel give the two distinct
/// sentences, an accept without usable content, an unknown action and a JSON-RPC error give the two existing
/// refusals, and nothing is opened or written.
#[test]
fn t4_a_modern_retry_answer_is_validated_as_the_old_era_answer() {
    let mut m = ModernMcp::start("t4");
    let ask = |m: &mut ModernMcp| {
        let call = m.send_modern("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
        let reply = m.wait_reply(call, LIMIT);
        assert_eq!(reply["result"]["resultType"], "input_required", "each attempt asks for the circuit: {reply}");
    };
    let retry = |m: &mut ModernMcp, answer: Value| -> Value {
        let call = m.send_modern(
            "tools/call",
            json!({"name": "simulate", "arguments": {"analysis": "op"}, "inputResponses": {"path": answer}}),
        );
        let reply = m.wait_reply(call, LIMIT);
        assert!(reply.get("error").is_none(), "a retry answer is a tool result, not a JSON-RPC error: {reply}");
        reply["result"].clone()
    };
    ask(&mut m);
    check_refusal(&error_text(&retry(&mut m, json!({"action": "decline"}))), &["declined", "circuit file", "nothing ran"]);
    ask(&mut m);
    let cancelled = error_text(&retry(&mut m, json!({"action": "cancel"})));
    check_refusal(&cancelled, &["cancelled", "nothing ran"]);
    assert!(!cancelled.to_ascii_lowercase().contains("declined"), "decline and cancel are different sentences: {cancelled}");
    for (why, answer) in [
        ("an accept with no content", json!({"action": "accept"})),
        ("an unknown action", json!({"action": "maybe"})),
        ("a path of the wrong type", json!({"action": "accept", "content": {"path": 5}})),
        ("a path that is only space", json!({"action": "accept", "content": {"path": "   "}})),
    ] {
        ask(&mut m);
        // the case name (`why`) says which answer shape failed; `check_refusal` quotes the text
        check_refusal(&format!("{why}: {}", error_text(&retry(&mut m, answer))), &["could not be used", "nothing was done"]);
    }
    ask(&mut m);
    check_refusal(&error_text(&retry(&mut m, json!({"error": {"code": -32603, "message": "no ui"}}))), &["could not show the question"]);
    let g = ok_data(&m.call_modern("get_circuit", json!({})));
    assert!(g["path"].is_null(), "no refused answer opened a file: {g}");
    m.finish();
}

/// T5. A modern call that needs two answers rounds through both keys: the report asks `path` first, then `overwrite`;
/// a retry that answers only `overwrite` before `path` is ignored (the path question is asked again, nothing is
/// written), and the last retry carries both answers. The round-2 state is the old era's: the circuit is open, the
/// report is not written.
#[test]
fn t5_a_modern_two_question_call_rounds_through_both_keys() {
    let mut m = ModernMcp::start("t5");
    let path = m.circuit();
    let report = m.dir.join("work").join("divider.report.html");
    let shown = report.to_string_lossy().to_string();
    std::fs::write(&report, "OLD REPORT\n").unwrap();
    let ask = |m: &mut ModernMcp, responses: Value| -> Value {
        let mut params = json!({"name": "get_report", "arguments": {"sections": ["summary"]}});
        if !responses.is_null() {
            params["inputResponses"] = responses;
        }
        let call = m.send_modern("tools/call", params);
        m.wait_reply(call, LIMIT)
    };

    let round1 = ask(&mut m, Value::Null);
    assert_eq!(round1["result"]["resultType"], "input_required", "round 1 asks for the circuit: {round1}");
    assert_eq!(input_request_keys(&round1), vec!["path".to_string()]);
    // a premature retry answering the later key: nothing acts on it and the needed question is asked again
    let premature = ask(&mut m, json!({"overwrite": {"action": "accept", "content": {"confirm": true}}}));
    assert_eq!(premature["result"]["resultType"], "input_required", "the unasked key did not answer the path question: {premature}");
    assert_eq!(input_request_keys(&premature), vec!["path".to_string()]);
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "OLD REPORT\n", "the premature answer wrote nothing");
    // the path answer opens the circuit and the call reaches the overwrite question
    let round2 = ask(&mut m, json!({"path": {"action": "accept", "content": {"path": path.clone()}}}));
    assert_eq!(round2["result"]["resultType"], "input_required", "round 2 asks for the overwrite: {round2}");
    assert_eq!(input_request_keys(&round2), vec!["overwrite".to_string()], "the keys are stable across rounds: {round2}");
    let entry = &round2["result"]["inputRequests"]["overwrite"];
    assert_eq!(entry["method"], "elicitation/create");
    assert_eq!(entry["params"]["mode"], "form", "the overwrite question carries mode too: {entry}");
    assert_eq!(entry["params"]["requestedSchema"], confirm_schema());
    assert_eq!(entry["params"]["message"], json!(overwrite_message_for(&shown)));
    let g = ok_data(&m.call_modern("get_circuit", json!({})));
    assert_eq!(g["path"], json!(path.clone()), "the accepted path opened the document before the second question: {g}");
    assert_eq!(std::fs::read_to_string(&report).unwrap(), "OLD REPORT\n", "the round-2 question wrote nothing");
    // the last retry carries both answers
    let round3 = ask(&mut m, json!({
        "path": {"action": "accept", "content": {"path": path.clone()}},
        "overwrite": {"action": "accept", "content": {"confirm": true}}
    }));
    assert!(round3.get("error").is_none(), "the fully answered call gets its result: {round3}");
    let data = ok_data(&round3["result"]);
    assert_eq!(data["out"].as_str().map(|s| s.replace('\\', "/")), Some(shown.replace('\\', "/")), "the report was written where the question said: {data}");
    assert_ne!(std::fs::read_to_string(&report).unwrap(), "OLD REPORT\n", "the accepted overwrite wrote the report");
    m.finish();
}

/// T6. A modern task-augmented call asks before the task exists: round 1 is an `InputRequiredResult` and no task is
/// created; the retry (same `task` plus `inputResponses`) creates the task and its result is the tool's; a declined
/// answer is the plain call's `isError` result and creates no task.
#[test]
fn t6_a_modern_task_call_asks_before_the_task_exists() {
    let mut m = ModernMcp::start("t6");
    let path = m.circuit();
    let ask_call = |m: &mut ModernMcp, responses: Value| -> Value {
        let mut params = json!({"name": "simulate", "arguments": {"analysis": "op"}, "task": {"ttl": 60000}});
        if !responses.is_null() {
            params["inputResponses"] = responses;
        }
        let call = m.send_modern("tools/call", params);
        m.wait_reply(call, LIMIT)
    };

    let round1 = ask_call(&mut m, Value::Null);
    assert_eq!(round1["result"]["resultType"], "input_required", "the task call asks first: {round1}");
    assert!(round1["result"].get("task").is_none(), "the asking round creates no task: {round1}");
    m.drain(Duration::from_millis(500));
    assert!(m.statuses.is_empty(), "no task was announced by the asking round: {:?}", m.statuses);

    // a declined answer on a task call is the plain call's isError result and creates no task (nothing is open yet,
    // so the circuit question is still the one asked)
    let declined = ask_call(&mut m, json!({"path": {"action": "decline"}}));
    assert!(declined.get("error").is_none(), "a declined task question is a tool result: {declined}");
    assert!(declined["result"].get("task").is_none(), "a refused question creates no task: {declined}");
    check_refusal(&error_text(&declined["result"]), &["declined", "nothing ran"]);
    m.drain(Duration::from_millis(300));
    assert!(m.statuses.is_empty(), "a refused question announced no task: {:?}", m.statuses);

    let retry = ask_call(&mut m, json!({"path": {"action": "accept", "content": {"path": path.clone()}}}));
    assert!(retry.get("error").is_none(), "the answered task call is accepted: {retry}");
    let task = retry["result"]["task"].clone();
    let id = task["taskId"].as_str().unwrap_or_else(|| panic!("the answered retry creates the task: {retry}")).to_string();
    let deadline = Instant::now() + LIMIT;
    loop {
        let got = m.rpc_modern("tasks/get", json!({"taskId": id}));
        assert!(got.get("error").is_none(), "tasks/get answers: {got}");
        let status = got["result"]["task"]["status"].as_str().unwrap_or("").to_string();
        if status == "completed" {
            break;
        }
        assert_eq!(status, "working", "a task goes working -> completed: {got}");
        assert!(Instant::now() < deadline, "the task did not complete within {LIMIT:?}: {got}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let res = m.rpc_modern("tasks/result", json!({"taskId": id}));
    assert!(res.get("error").is_none(), "tasks/result answers: {res}");
    let data = ok_data(&res["result"]);
    let vout = data["nodeVoltages"]["V(OUT)"].as_f64().unwrap_or_else(|| panic!("the task ran the accepted circuit: {data}"));
    assert!((vout - 5.0).abs() < 1e-6, "the task's V(OUT) is 5 V: {data}");
    m.drain(Duration::from_millis(300));
    assert!(!m.statuses.is_empty(), "the accepted task was announced: {:?}", m.statuses);
    assert!(m.statuses.iter().all(|s| s["taskId"] == json!(id)), "only the accepted task was announced: {:?}", m.statuses);
    m.finish();
}

/// T7. A modern client whose THIS request declares no form-mode elicitation is never asked: `-32021`
/// MISSING_REQUIRED_CLIENT_CAPABILITY with `data.requiredCapabilities.elicitation`, no `InputRequiredResult` and no
/// request. An `initialize` declaration (the old era) does not count, and a url-only declaration does not count.
#[test]
fn t7_a_modern_client_without_the_per_request_capability_gets_32021() {
    let mut m = ModernMcp::start_with("t7", json!({}));
    // the old handshake declares the capability: the modern request must not use it
    let init_id = m.send("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}}, "clientInfo": {"name": "t7", "version": "0"}}));
    let init = m.wait_reply(init_id, LIMIT);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18", "the old handshake works: {init}");

    let call = m.send_modern_with(json!({}), "tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let reply = m.wait_reply(call, LIMIT);
    let e = reply.get("error").unwrap_or_else(|| panic!("-32021, not a result: {reply}"));
    assert_eq!(e["code"], -32021, "MISSING_REQUIRED_CLIENT_CAPABILITY: {reply}");
    assert_eq!(e["data"]["requiredCapabilities"]["elicitation"], json!({}), "data names the capability the request needs: {reply}");
    assert!(
        e["message"].as_str().unwrap_or("").contains("elicitation capability"),
        "the message says the server requires the elicitation capability: {reply}"
    );
    assert!(reply["error"].get("inputRequests").is_none() && reply["error"].get("resultType").is_none(), "not an InputRequiredResult: {reply}");

    let call = m.send_modern_with(json!({"elicitation": {"url": {}}}), "tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}}));
    let reply = m.wait_reply(call, LIMIT);
    assert_eq!(reply["error"]["code"], -32021, "a url-only declaration is not form mode: {reply}");
    m.drain(NO_ASK_WAIT);
    assert!(m.asks.is_empty(), "a client without the capability is never asked: {:?}", m.asks);
    m.finish();
}

/// T8. `initialize` never echoes a version the server does not serve: `2026-07-28` is negotiated down to
/// `2025-06-18` with the old-era capabilities (the design's recommended answer, not -32022), while the revisions the
/// old path serves still echo.
#[test]
fn t8_initialize_never_echoes_a_version_above_the_protocol() {
    let mut m = ModernMcp::start("t8");
    let ask = |m: &mut ModernMcp, pv: &str| -> Value {
        let id = m.send("initialize", json!({"protocolVersion": pv, "capabilities": {"elicitation": {}}, "clientInfo": {"name": "t8", "version": "0"}}));
        m.wait_reply(id, LIMIT)
    };
    let future = ask(&mut m, MODERN_ERA);
    assert!(future.get("error").is_none(), "a handshake is negotiated, not refused: {future}");
    assert_eq!(future["result"]["protocolVersion"], "2025-06-18", "the server never claims a version it does not serve: {future}");
    assert_eq!(future["result"]["capabilities"]["tools"], json!({"listChanged": false}), "the negotiated-down era's capabilities: {future}");
    assert!(future["result"].get("resultType").is_none(), "the old era's handshake result carries no resultType: {future}");
    assert_eq!(ask(&mut m, "2025-06-18")["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(ask(&mut m, "2025-03-26")["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(ask(&mut m, "2024-11-05")["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(ask(&mut m, "2099-01-01")["result"]["protocolVersion"], "2025-06-18", "a future version is negotiated down too");
    m.finish();
}

/// T9. Answers the server did not ask for can never act: `inputResponses` on a call that needs no input is ignored, a
/// non-object `inputResponses` (or a non-object answer) is `-32602`, a key the server never asked is ignored (the
/// needed question is asked again), and an old-era call carrying `inputResponses` still gets the plain request.
#[test]
fn t9_stray_answers_are_ignored_or_refused() {
    let mut m = ModernMcp::start("t9");
    // (first, before anything touches the document) an answer keyed for a question the server does not ask: ignored,
    // and the question the attempt actually needs is asked again
    let call = m.send_modern(
        "tools/call",
        json!({"name": "simulate", "arguments": {"analysis": "op"},
               "inputResponses": {"other": {"action": "accept", "content": {"path": "nope.bsc"}}}}),
    );
    let reply = m.wait_reply(call, LIMIT);
    assert_eq!(reply["result"]["resultType"], "input_required", "the unasked key did not answer the question: {reply}");
    assert_eq!(input_request_keys(&reply), vec!["path".to_string()], "the needed `path` question is asked again: {reply}");
    let g = ok_data(&m.call_modern("get_circuit", json!({})));
    assert!(g["path"].is_null(), "nothing was opened by the stray answer: {g}");
    // a stray `inputResponses` on a call that needs no input is ignored
    let gc = m.rpc_modern(
        "tools/call",
        json!({"name": "get_circuit", "arguments": {},
               "inputResponses": {"path": {"action": "accept", "content": {"path": "nope.bsc"}}}}),
    );
    assert!(gc.get("error").is_none(), "the call runs: {gc}");
    assert_ne!(gc["result"]["isError"], true, "the stray answer is ignored, not an error: {gc}");
    let bad = m.rpc_modern("tools/call", json!({"name": "get_circuit", "arguments": {}, "inputResponses": [1]}));
    assert_eq!(bad["error"]["code"], -32602, "a non-object inputResponses is invalid params: {bad}");
    let bad = m.rpc_modern("tools/call", json!({"name": "get_circuit", "arguments": {}, "inputResponses": {"path": "accept"}}));
    assert_eq!(bad["error"]["code"], -32602, "an answer that is not an object is invalid params: {bad}");
    m.finish();

    // the old era ignores the member: the plain request still arrives and is answered by its id
    let mut old = Mcp::start("t9-old", elicitation());
    let path = old.circuit();
    let call = old.send(
        "tools/call",
        json!({"name": "simulate", "arguments": {"analysis": "op"},
               "inputResponses": {"path": {"action": "accept", "content": {"path": path.clone()}}}}),
    );
    let ask = old.expect_ask(call, ASK_WAIT);
    check_ask(&ask, "simulate");
    assert!(ask["params"].get("mode").is_none(), "the old era question is unchanged: {ask}");
    old.answer("accept", Some(json!({"path": path})));
    let reply = old.wait_reply(call, LIMIT);
    assert!(reply.get("error").is_none(), "the old era still answers by id: {reply}");
    assert!(reply["result"].get("resultType").is_none(), "the old era result is unchanged: {reply}");
    assert_eq!(ok_data(&reply["result"])["analysis"], "op", "the old era ran the accepted file");
    old.finish();
}

/// T10. A modern task-augmented call from a client without the per-request capability is `-32021` like a plain one
/// (the reviewer's 02:19 change 2 supersedes the design's "note in the task's stored result" for this era; the old era
/// keeps that note, case 21 `a_task_without_elicitation_carries_the_note`), and no task is created.
#[test]
fn t10_a_modern_task_call_without_the_capability_is_32021_and_creates_no_task() {
    let mut m = ModernMcp::start_with("t10", json!({}));
    let call = m.send_modern("tools/call", json!({"name": "simulate", "arguments": {"analysis": "op"}, "task": {"ttl": 60000}}));
    let reply = m.wait_reply(call, LIMIT);
    assert_eq!(reply["error"]["code"], -32021, "no capability, no task: -32021: {reply}");
    assert_eq!(reply["error"]["data"]["requiredCapabilities"]["elicitation"], json!({}));
    m.drain(Duration::from_millis(400));
    assert!(m.statuses.is_empty(), "no task was created or announced: {:?}", m.statuses);
    assert!(m.asks.is_empty(), "no question and no bare request was sent: {:?}", m.asks);
    m.finish();
}

// ---------------------------------------------------------------- report_problem: sent only after the user's yes

/// A local report service (BS_REPORT_URL takes only a loopback http address): every request body it gets goes to the
/// channel, and each is answered with `answer` (a status line and the rest of the HTTP answer).
fn report_service(answer: &'static str) -> (String, Receiver<Value>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body = vec![0u8; len];
            let _ = std::io::Read::read_exact(&mut r, &mut body);
            let mut s = s;
            let _ = write!(s, "HTTP/1.1 {answer}");
            let _ = tx.send(serde_json::from_slice(&body).unwrap_or(Value::Null));
        }
    });
    (base, rx)
}

const REPORT_OK: &str = "201 Created\r\ncontent-type: application/json\r\ncontent-length: 19\r\nconnection: close\r\n\r\n{\"id\":\"abcdefghij\"}";

/// Accept: the user is shown the whole report and the report goes once, as built; the result is the report number.
#[test]
fn report_problem_sends_only_after_the_user_accepts() {
    let (base, got) = report_service(REPORT_OK);
    let mut m = Mcp::start_with("report-accept", elicitation(), &[("BS_REPORT_URL", base.as_str())]);
    // without send: the preview, and nothing is asked or sent
    let p = ok_data(&m.call_tool("report_problem", json!({"text": "The plot froze."})));
    assert_eq!(p["sent"], false, "{p}");
    assert!(p["preview"].as_str().unwrap().starts_with("What happened:\nThe plot froze."), "{p}");
    assert!(m.asks.is_empty() && got.recv_timeout(NO_ASK_WAIT).is_err(), "a preview asks nothing and sends nothing");

    let call = m.send("tools/call", json!({"name": "report_problem", "arguments": {"text": "The plot froze.", "send": true}}));
    let ask = m.expect_ask(call, ASK_WAIT);
    let msg = ask["params"]["message"].as_str().unwrap();
    assert!(msg.starts_with("Send this to the BetterSPICE developers? Nothing is sent unless you accept."), "{msg}");
    assert!(msg.contains("What happened:\nThe plot froze.") && msg.contains("Contact address: none"), "the user sees the report: {msg}");
    assert_eq!(ask["params"]["requestedSchema"]["properties"]["confirm"]["type"], "boolean", "{ask}");
    assert!(got.recv_timeout(NO_ASK_WAIT).is_err(), "nothing is sent while the question is open");

    m.answer("accept", Some(json!({"confirm": true})));
    let r = ok_data(&m.wait_reply(call, LIMIT)["result"]);
    assert_eq!((r["sent"].clone(), r["id"].clone()), (json!(true), json!("abcdefghij")), "{r}");
    let body = got.recv_timeout(LIMIT).expect("the report reached the service");
    assert_eq!(body["description"], "The plot froze.");
    assert_eq!(body["build"], "MCP");
    assert_eq!(body["v"], 1);
    assert!(body.get("contact").is_none() && body.get("circuit").is_none(), "{body}");
    assert!(got.recv_timeout(NO_ASK_WAIT).is_err(), "sent once");
    m.finish();
}

/// Decline sends nothing; a client that cannot be asked cannot send.
#[test]
fn report_problem_is_never_sent_without_a_yes() {
    let (base, got) = report_service(REPORT_OK);
    let mut m = Mcp::start_with("report-decline", elicitation(), &[("BS_REPORT_URL", base.as_str())]);
    let call = m.send("tools/call", json!({"name": "report_problem", "arguments": {"text": "x", "send": true}}));
    m.expect_ask(call, ASK_WAIT);
    m.answer("decline", None);
    let text = error_text(&m.wait_reply(call, LIMIT)["result"]);
    check_refusal(&text, &["nothing was sent"]);
    // an accept without confirm: true is no yes either
    let call = m.send("tools/call", json!({"name": "report_problem", "arguments": {"text": "x", "send": true}}));
    m.expect_ask(call, ASK_WAIT);
    m.answer("accept", Some(json!({"confirm": false})));
    check_refusal(&error_text(&m.wait_reply(call, LIMIT)["result"]), &["nothing was sent"]);
    m.finish();

    let mut m = Mcp::start_with("report-nocap", json!({}), &[("BS_REPORT_URL", base.as_str())]);
    let text = error_text(&m.call_tool("report_problem", json!({"text": "x", "send": true})));
    check_refusal(&text, &["cannot ask", "nothing was sent", "bspice report-problem"]);
    assert!(m.asks.is_empty(), "{:?}", m.asks);
    m.finish();
    assert!(got.recv_timeout(NO_ASK_WAIT).is_err(), "no report reached the service");
}
