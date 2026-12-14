//! End-to-end tests of `bspice app`: every command headless, every command forwarded to a fake app (an in-process
//! control-API hub with a fake window that answers like ui/src/agent/bridge.ts), auth failure, a relay without a
//! window, and the coverage check that every MCP tool has a command and a test here.
//!
//! Every spawned `bspice` gets a scratch APPDATA / USERPROFILE / XDG_CONFIG_HOME and BSPICE_AGENT_TOKEN, and a port
//! that is either 1 (nothing listens) or the fake hub's: no test can reach the user's own BetterSPICE window or token.
use bs_cli::hub::{Hub, UiLink, UiRequest};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A port nothing listens on right now. "1" was used for this, but the real-app scripts start the app on BSPICE_PORT=1 (D40).
fn unused_port() -> String {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string()
}

const TOKEN: &str = "fake-app-token-0123456789abcdef";

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bspice"))
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join(name)
}

fn rc_doc() -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixture("rc.bsc")).unwrap()).unwrap()
}

/// A scratch profile: config folders, a token file, an examples folder with one example.
struct Env {
    dir: PathBuf,
    port: String,
    token_file: PathBuf,
}

impl Env {
    fn new(name: &str, port: &str, token: Option<&str>) -> Env {
        let dir = std::env::temp_dir().join(format!("bs-app-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("examples")).unwrap();
        std::fs::copy(fixture("rc.bsc"), dir.join("examples").join("rc_example.bsc")).unwrap();
        let token_file = dir.join("home").join("agent-token");
        if let Some(t) = token {
            std::fs::write(&token_file, t).unwrap();
        }
        Env { dir, port: if port == "1" { unused_port() } else { port.into() }, token_file }
    }

    /// A fresh copy of the RC fixture.
    fn rc(&self, name: &str) -> String {
        let f = self.dir.join(name);
        std::fs::copy(fixture("rc.bsc"), &f).unwrap();
        f.to_string_lossy().into_owned()
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    fn run(&self, args: &[&str]) -> Out {
        self.run_in(args, None, &[])
    }

    fn run_in(&self, args: &[&str], stdin: Option<&str>, extra: &[(&str, &str)]) -> Out {
        let home = self.dir.join("home");
        let mut c = Command::new(bin());
        c.arg("app")
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("BSPICE_PORT", &self.port)
            .env("BSPICE_AGENT_TOKEN", &self.token_file)
            .env("APPDATA", &home)
            .env("USERPROFILE", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("HOME", &home)
            .env("BSPICE_EXAMPLES", self.dir.join("examples"))
            // the repo's own parts/ library: without this the exe-first search finds any stray parts/ folder above a target dir (a build on another drive)
            .env("BSPICE_PARTS", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("parts"))
            .env("BSPICE_PSPICE", "off")
            .env_remove("BSPICE_HEADLESS")
            .env_remove("BSPICE_AGENT_NAME")
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra {
            c.env(k, v);
        }
        let mut child = c.spawn().unwrap();
        if let Some(t) = stdin {
            let mut s = child.stdin.take().unwrap();
            s.write_all(t.as_bytes()).unwrap();
        }
        let mut so = child.stdout.take().unwrap();
        let mut se = child.stderr.take().unwrap();
        let ro = std::thread::spawn(move || {
            let mut b = String::new();
            let _ = so.read_to_string(&mut b);
            b
        });
        let re = std::thread::spawn(move || {
            let mut b = String::new();
            let _ = se.read_to_string(&mut b);
            b
        });
        let t0 = Instant::now();
        let code = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s.code();
            }
            if t0.elapsed() > Duration::from_secs(300) {
                let _ = child.kill(); // only the process this test started
                panic!("bspice app {args:?} did not finish within 300 s");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        Out { code, stdout: ro.join().unwrap(), stderr: re.join().unwrap(), args: args.iter().map(|s| s.to_string()).collect() }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Debug)]
struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    args: Vec<String>,
}

impl Out {
    fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim()).unwrap_or_else(|e| panic!("{:?}: stdout is not JSON ({e}): {}\nstderr: {}", self.args, self.stdout, self.stderr))
    }
    fn expect(&self, code: i32) -> &Self {
        assert_eq!(self.code, Some(code), "{:?}\nstdout: {}\nstderr: {}", self.args, self.stdout, self.stderr);
        self
    }
}

// ---------------------------------------------------------------- the fake app

/// A control-API hub on a free port with a fake window: every request is recorded and answered (an echo of the
/// method and its params, a document for get_circuit / get_engine_input, a PNG for screenshot). Before each answer
/// it emits `circuit.changed`, as the window does after an edit.
struct FakeApp {
    port: u16,
    hub: Arc<Hub>,
    seen: Arc<Mutex<Vec<(String, Value, String)>>>,
}

struct FakeUi(Mutex<Sender<UiRequest>>);
impl UiLink for FakeUi {
    fn send(&self, req: &UiRequest) -> Result<(), String> {
        self.0.lock().unwrap().send(req.clone()).map_err(|e| e.to_string())
    }
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    l.local_addr().unwrap().port()
}

fn fake_app(window: bool) -> FakeApp {
    let port = free_port();
    let hub = Hub::new(TOKEN.into(), None, false, "BetterSPICE (fake)");
    let (tx, rx) = channel::<UiRequest>();
    if window {
        hub.set_ui(Arc::new(FakeUi(Mutex::new(tx))));
        hub.emit("bridge.ready", json!({}));
    }
    hub.listen(port).unwrap();
    let seen = Arc::new(Mutex::new(vec![]));
    let png = base64_png();
    {
        let hub = hub.clone();
        let seen = seen.clone();
        std::thread::spawn(move || {
            for r in rx {
                seen.lock().unwrap().push((r.method.clone(), r.params.clone(), r.author.clone()));
                hub.emit("circuit.changed", json!({"cause": r.method, "author": r.author}));
                let res = match r.method.as_str() {
                    "get_circuit" => json!({"path": "C:/fake/rc.bsc", "dirty": false, "doc": rc_doc()}),
                    "get_engine_input" => json!({"path": null, "doc": rc_doc()}),
                    "screenshot" => json!({"png": format!("data:image/png;base64,{png}"), "source": "window"}),
                    m => json!({"echo": m, "params": r.params, "author": r.author}),
                };
                hub.reply(r.rid, Some(res), None);
            }
        });
    }
    FakeApp { port, hub, seen }
}

fn base64_png() -> String {
    use base64::Engine as _;
    let png = bs_cli::render::render_png(&rc_doc(), &Default::default()).unwrap();
    base64::engine::general_purpose::STANDARD.encode(png)
}

impl FakeApp {
    fn methods(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|s| s.0.clone()).collect()
    }
    fn last(&self, method: &str) -> Option<(Value, String)> {
        self.seen.lock().unwrap().iter().rev().find(|s| s.0 == method).map(|s| (s.1.clone(), s.2.clone()))
    }
}

// ---------------------------------------------------------------- the tables

/// Every tool with the words of a headless test call. `{rc}` is a fresh copy of the RC fixture, `{dir}` the scratch
/// folder. Expected exit code and a piece of stdout (exit 0) or stderr (otherwise).
fn headless_cases() -> Vec<(&'static str, Vec<&'static str>, i32, &'static str)> {
    vec![
        ("open_circuit", vec!["open-circuit", "{rc}"], 0, "\"opened\""),
        ("get_circuit", vec!["--file", "{rc}", "get-circuit"], 0, "RC step"),
        ("save_circuit", vec!["--file", "{rc}", "save-circuit", "{dir}/saved.bsc"], 0, "\"saved\":true"),
        ("apply", vec!["--file", "{rc}", "apply", "--ops", "[{\"op\":\"rotate\",\"ids\":[\"R1\"]}]", "--justify", "test fixture: the turned R1 is wired along C1"], 0, "\"applied\":true"),
        ("add_part", vec!["--file", "{rc}", "add-part", "res", "--at", "10,0", "--p", "r=2200"], 0, "\"added\":[\"R2\"]"),
        ("add_wire", vec!["--file", "{rc}", "add-wire", "--a", "6,0", "--b", "10,0"], 0, "\"applied\":true"),
        ("set_param", vec!["--file", "{rc}", "set-param", "R1", "r", "2200"], 0, "\"applied\":true"),
        ("delete", vec!["--file", "{rc}", "delete", "C1"], 0, "\"applied\":true"),
        ("move", vec!["--file", "{rc}", "move", "R1", "--dx", "0", "--dy", "-2"], 0, "\"applied\":true"),
        ("select", vec!["select", "R1"], 3, "acts on the user's view"),
        ("view_focus", vec!["view-focus", "R1"], 3, "acts on the user's view"),
        ("view_set", vec!["view-set", "--zoom", "2"], 3, "acts on the user's view"),
        ("open_panel", vec!["open-panel", "scope"], 3, "acts on the user's view"),
        ("set_mode", vec!["set-mode", "split"], 3, "acts on the user's view"),
        ("show_trace", vec!["show-trace", "OUT"], 3, "acts on the user's view"),
        ("annotate", vec!["annotate", "a note", "--at", "1,1"], 3, "acts on the user's view"),
        ("run_live", vec!["run-live", "--speed", "0.01"], 3, "acts on the user's view"),
        ("pause", vec!["pause"], 3, "acts on the user's view"),
        ("get_energy", vec!["get-energy"], 3, "acts on the user's view"),
        ("place_part", vec!["--file", "{rc}", "place-part", "1N4148", "--at", "0,0"], 3, "acts on the user's view"),
        ("simulate", vec!["--file", "{rc}", "simulate", "op"], 0, "\"V(OUT)\":1.0"),
        ("get_measurements", vec!["--file", "{rc}", "get-measurements"], 1, "call simulate first"),
        ("tolerance", vec!["--file", "{rc}", "tolerance", "tran", "--stop", "1m", "--max-step", "20u", "--runs", "5"], 0, "\"failedRuns\":0"),
        ("temp_sweep", vec!["--file", "{rc}", "temp-sweep", "op", "--temps", "-40,85"], 0, "\"temp\":85"),
        ("fmea", vec!["--file", "{rc}", "fmea", "--analysis", "op", "--max-faults", "2", "--max-depth", "1"], 0, "\"faultsRun\":2"),
        ("measure", vec!["--file", "{rc}", "measure"], 1, "No measurements"),
        ("get_waveform", vec!["--file", "{rc}", "get-waveform", "V(OUT)"], 1, "call simulate first"),
        ("get_diags", vec!["--file", "{rc}", "get-diags"], 0, "\"diags\""),
        ("screenshot", vec!["--file", "{rc}", "screenshot", "-o", "{dir}/shot.png"], 0, "\"written\""),
        ("list_parts", vec!["list-parts", "1N4148"], 0, "1N4148"),
        ("create_part", vec!["--file", "{rc}", "create-part", "--bspart", "@{repo}/parts/library/1n4148.bspart", "--replace"], 0, "\"userLibrary\""),
        ("create_symbol", vec!["--file", "{rc}", "create-symbol", "--symbol", "{\"id\":\"app-cli-sym\",\"pins\":[{\"name\":\"A\",\"number\":\"1\",\"at\":[-4,0]}]}", "--justify", "a test symbol"], 0, "Symbol app-cli-sym (1 pins)"),
        ("check_drawing", vec!["--file", "{rc}", "check-drawing"], 0, "\"ok\":true"),
        ("parts_list", vec!["parts-list", "--kind", "all", "1n4148"], 0, "lib:1n4148.bspart"),
        ("parts_get", vec!["parts-get", "lib:1n4148.bspart"], 0, "\"mpn\":\"1N4148\""),
        // no such model (or no catalog on this machine): the error names the model, the app is not asked for read-only tools
        ("model_info", vec!["model-info", "no-such-model-xyz"], 1, "No model"),
        ("symbols_list", vec!["--file", "{rc}", "symbols-list"], 0, "\"symbols\""),
        ("list_examples", vec!["list-examples", "--limit", "1"], 0, "rc_example.bsc"),
        ("open_example", vec!["open-example", "rc_example"], 0, "RC step"),
        ("import_file", vec!["import-file", "{dir}/min.kicad_sch", "--flat"], 0, "\"format\":\"kicad\""),
        // a maker's model file as one part: no write option, so nothing is written
        ("import_model", vec!["import-model", "--paths", "{repo}/crates/bs-cli/tests/fixtures/model-import/plain_npn.lib"], 0, "\"kind\":\"transistor.npn\""),
        ("run_analysis", vec!["--file", "{rc}", "run-analysis", "tran", "--stop", "1m", "--max-step", "10u"], 0, "\"analysis\":\"tran\""),
        ("get_report", vec!["--file", "{rc}", "get-report", "--out", "{dir}/report.html", "--max-chars", "200"], 0, "report.html"),
        ("export_spice", vec!["export-spice", "--path", "{rc}"], 0, "\"netlist\""),
        // a real example with a library part: the rows are checked in every_command_runs_headless
        ("get_bom", vec!["get-bom", "--path", "{repo}/examples/vendor-chip-regulators/boost-uc3843-12v-24v-current-limit.bsc"], 0, "\"UC3843\""),
        ("get_derating", vec!["--file", "{rc}", "get-derating", "--op", "--limit", "90"], 0, "\"noRating\":3"),
        ("verify_circuit", vec!["--file", "{rc}", "verify-circuit"], 0, "\"file\""),
        ("export_faust", vec!["--file", "{rc}", "export-faust", "--source", "V1", "--out", "{dir}/rc.dsp"], 0, "rc.dsp"),
        ("get_events", vec!["get-events"], 0, "\"events\":[]"),
        // preview only: nothing is sent without send and the user's yes
        ("report_problem", vec!["report-problem", "The plot froze."], 0, "\"sent\":false"),
    ]
}

/// Every tool with the words of a call to the fake app and the method + params the window must receive.
fn app_cases() -> Vec<(&'static str, Vec<&'static str>, &'static str, Value)> {
    vec![
        ("open_circuit", vec!["open-circuit", "C:/x/a.bsc", "--new-tab"], "open_circuit", json!({"path": "C:/x/a.bsc", "newTab": true})),
        ("get_circuit", vec!["get-circuit"], "get_circuit", json!({})),
        ("save_circuit", vec!["save-circuit", "--path", "C:/x/b.bsc"], "save_circuit", json!({"path": "C:/x/b.bsc"})),
        ("apply", vec!["apply", "--ops", "{\"op\":\"del\",\"ids\":[\"R1\"]}"], "apply", json!({"ops": [{"op": "del", "ids": ["R1"]}]})),
        ("add_part", vec!["add-part", "res", "--at", "1,2", "--rot", "1", "--p", "r=1k"], "add_part", json!({"type": "res", "at": [1, 2], "rot": 1, "p": {"r": "1k"}})),
        ("add_wire", vec!["add-wire", "--a", "0,0", "--b", "4,2", "--via", "vh", "--no-avoid"], "add_wire", json!({"a": [0, 0], "b": [4, 2], "via": "vh", "avoid": false})),
        ("set_param", vec!["set-param", "R1", "r", "4.7k"], "set_param", json!({"id": "R1", "key": "r", "value": "4.7k"})),
        ("delete", vec!["delete", "R1", "w:0,6,3,6"], "delete", json!({"ids": ["R1", "w:0,6,3,6"]})),
        ("move", vec!["move", "R1", "--dx", "1", "--dy", "-1"], "move", json!({"ids": ["R1"], "dx": 1, "dy": -1})),
        ("select", vec!["select", "R1", "C1"], "select", json!({"ids": ["R1", "C1"]})),
        ("view_focus", vec!["view-focus", "--points", "1,2;3,4"], "view_focus", json!({"points": [[1, 2], [3, 4]]})),
        ("view_set", vec!["view-set", "--zoom", "2", "--center", "3,4"], "view_set", json!({"zoom": 2.0, "center": [3, 4]})),
        ("open_panel", vec!["open-panel", "scope"], "open_panel", json!({"name": "scope"})),
        ("set_mode", vec!["set-mode", "split"], "set_mode", json!({"mode": "split"})),
        ("show_trace", vec!["show-trace", "OUT"], "show_trace", json!({"probe": "OUT"})),
        ("annotate", vec!["annotate", "a note", "--at", "1,1"], "annotate", json!({"text": "a note", "at": [1, 1]})),
        ("run_live", vec!["run-live", "--speed", "0.001"], "run_live", json!({"speed": 0.001})),
        ("pause", vec!["pause"], "pause", json!({})),
        ("get_energy", vec!["get-energy", "--mode", "instant", "--window-ms", "500", "--limit", "10"], "get_energy", json!({"mode": "instant", "windowMs": 500, "limit": 10})),
        ("simulate", vec!["simulate", "tran", "--stop", "1m"], "simulate", json!({"analysis": "tran", "stop": "1m"})),
        ("get_measurements", vec!["get-measurements", "V(OUT)"], "get_measurements", json!({"names": ["V(OUT)"]})),
        ("tolerance", vec!["tolerance", "ac", "--runs", "50", "--seed", "3", "--mode", "worst"], "tolerance", json!({"analysis": "ac", "runs": 50, "seed": 3, "mode": "worst"})),
        ("temp_sweep", vec!["temp-sweep", "ac", "--temps", "-40,85"], "temp_sweep", json!({"analysis": "ac", "temps": "-40,85"})),
        ("fmea", vec!["fmea", "--analysis", "op", "--max-faults", "2"], "get_engine_input", json!({})),
        ("measure", vec!["measure", "--save"], "measure", json!({"save": true})),
        ("get_waveform", vec!["get-waveform", "V(OUT)", "--max-points", "10"], "get_waveform", json!({"name": "V(OUT)", "maxPoints": 10})),
        ("get_diags", vec!["get-diags"], "get_diags", json!({})),
        ("screenshot", vec!["screenshot", "-o", "{dir}/window.png"], "screenshot", json!({})),
        ("list_parts", vec!["list-parts", "diode"], "list_parts", json!({"query": "diode"})),
        ("create_part", vec!["create-part", "--bspart", "{\"identity\":{\"mpn\":\"X1\"}}", "--replace"], "create_part", json!({"bspart": {"identity": {"mpn": "X1"}}, "replace": true})),
        ("create_symbol", vec!["create-symbol", "--symbol", "@{dir}/sym.json", "--justify", "a test symbol"], "create_symbol", json!({"symbol": {"id": "s", "pins": []}})),
        ("check_drawing", vec!["check-drawing"], "get_circuit", json!({})),
        ("place_part", vec!["place-part", "1N4148", "--at", "0,0", "--rot", "1", "--id", "D9"], "place_part", json!({"partRef": "1N4148", "at": [0, 0], "rot": 1, "id": "D9"})),
        ("parts_list", vec!["parts-list", "--kind", "all", "--source", "user"], "parts_list", json!({"kind": "all", "source": "user"})),
        ("parts_get", vec!["parts-get", "lib:1n4148.bspart"], "parts_get", json!({"id": "lib:1n4148.bspart"})),
        ("model_info", vec!["model-info", "opa-demo"], "model_info", json!({"id": "opa-demo"})),
        ("symbols_list", vec!["symbols-list", "--builtin"], "symbols_list", json!({"builtin": true})),
        ("list_examples", vec!["list-examples", "rc", "--category", "Filters", "--offset", "0", "--limit", "2"], "list_examples", json!({"query": "rc", "category": "Filters", "offset": 0, "limit": 2})),
        ("open_example", vec!["open-example", "rc_lowpass.bsc"], "open_example", json!({"path": "rc_lowpass.bsc"})),
        ("import_file", vec!["import-file", "C:/x/board.kicad_sch", "--flat", "--no-add-supplies"], "import_file", json!({"path": "C:/x/board.kicad_sch", "flat": true, "addSupplies": false})),
        // import_model reads model files on this machine and never forwards to the window
        ("import_model", vec!["import-model", "--paths", "C:/x/model.lib"], "", json!(null)),
        ("run_analysis", vec!["run-analysis", "ac", "--source", "V1", "--f-start", "10", "--f-stop", "1meg"], "run_analysis", json!({"analysis": "ac", "source": "V1", "fStart": 10, "fStop": "1meg"})),
        // computed by bspice on the window's engine-input document
        ("get_report", vec!["get-report", "--out", "{dir}/app-report.html", "--max-chars", "100"], "get_engine_input", json!({})),
        ("export_spice", vec!["export-spice", "--path", "C:/x/a.bsc"], "", json!(null)),
        // get_bom reads a file on disk like `bspice bom`: headless only, never forwarded to the window
        ("get_bom", vec!["get-bom", "--path", "C:/x/a.bsc"], "", json!(null)),
        // the report goes from this process after the user's yes, never through the window
        ("report_problem", vec!["report-problem", "x"], "", json!(null)),
        ("get_derating", vec!["get-derating", "--limit", "90", "--op"], "get_engine_input", json!({})),
        ("verify_circuit", vec!["verify-circuit"], "get_engine_input", json!({})),
        ("export_faust", vec!["export-faust", "--source", "V1", "--method", "dk"], "get_engine_input", json!({})),
        // answered from the events the window pushed (see app_events_are_returned_and_streamed)
        ("get_events", vec!["get-events"], "", json!(null)),
    ]
}

fn fill(words: &[&'static str], env: &Env, rc: &str) -> Vec<String> {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    words.iter().map(|w| w.replace("{rc}", rc).replace("{dir}", &env.dir.to_string_lossy()).replace("{repo}", &repo.to_string_lossy())).collect()
}

fn tool_names() -> BTreeSet<String> {
    bs_cli::mcp::tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect()
}

// ---------------------------------------------------------------- tests

/// The coverage check: the MCP server's tools/list (from a running `bspice mcp`), `bspice app tools` and both test
/// tables name the same tools. A new MCP tool without a CLI test fails here.
#[test]
fn every_mcp_tool_has_a_command_and_a_test() {
    let env = Env::new("cover", "1", None);
    let home = env.dir.join("home");
    let mut mcp = Command::new(bin())
        .arg("mcp")
        .env("BSPICE_PORT", &env.port)
        .env("BSPICE_AGENT_TOKEN", &env.token_file)
        .env("APPDATA", &home)
        .env("USERPROFILE", &home)
        .env("XDG_CONFIG_HOME", &home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut i = mcp.stdin.take().unwrap();
        writeln!(i, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
    }
    let mut text = String::new();
    mcp.stdout.take().unwrap().read_to_string(&mut text).unwrap();
    let _ = mcp.wait();
    let list: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    let from_mcp: BTreeSet<String> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(from_mcp, tool_names());

    let tools = env.run(&["tools"]);
    tools.expect(0);
    let cli = tools.json();
    let from_cli: BTreeSet<String> = cli.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(from_cli, from_mcp, "bspice app tools lists other tools than bspice mcp");
    for t in cli.as_array().unwrap() {
        assert_eq!(t["command"].as_str().unwrap(), t["name"].as_str().unwrap().replace('_', "-"));
        assert!(t["inputSchema"]["properties"].is_object());
    }
    let headless: BTreeSet<String> = headless_cases().iter().map(|c| c.0.to_string()).collect();
    let app: BTreeSet<String> = app_cases().iter().map(|c| c.0.to_string()).collect();
    assert_eq!(headless, from_mcp, "headless_cases() must test every MCP tool");
    assert_eq!(app, from_mcp, "app_cases() must test every MCP tool");
    // --pretty prints a table with every command
    let pretty = env.run(&["tools", "--pretty"]);
    for n in &from_mcp {
        assert!(pretty.stdout.contains(&n.replace('_', "-")), "{n}");
    }
}

/// Every command (the tool commands and the built-in ones) answers --help with its usage, exit 0.
#[test]
fn every_command_has_help() {
    let env = Env::new("help", "1", None);
    for (cmd, tool) in bs_cli::app_cmd::commands() {
        let o = env.run(&[&cmd, "--help"]);
        o.expect(0);
        assert!(o.stdout.starts_with(&format!("bspice app {cmd}")), "{}", o.stdout);
        assert!(o.stdout.contains(&format!("MCP tool `{tool}`")));
    }
    for cmd in ["status", "tools", "call", "watch", "batch"] {
        let o = env.run(&[cmd, "--help"]);
        o.expect(0);
        assert!(o.stdout.starts_with(&format!("bspice app {cmd}")), "{cmd}: {}", o.stdout);
    }
    let o = env.run(&["help"]);
    o.expect(0);
    assert!(o.stdout.contains("Exit codes") && o.stdout.contains("add-part"));
    env.run(&["help", "add-part"]).expect(0);
    env.run(&[]).expect(2);
    let bad = env.run(&["help", "nope"]);
    bad.expect(2);
    // and `bspice help` names the family
    let top = Command::new(bin()).arg("help").output().unwrap();
    assert!(String::from_utf8_lossy(&top.stdout).contains("bspice app <command>"));
}

/// Every command run headless (nothing on the port): edits land in the --file circuit, view tools exit 3.
#[test]
fn every_command_runs_headless() {
    let env = Env::new("headless", "1", None);
    std::fs::write(env.dir.join("min.kicad_sch"), "(kicad_sch (version 20230121) (generator eeschema)\n  (uuid 1)\n  (paper \"A4\")\n  (lib_symbols)\n)\n").unwrap();
    for (tool, words, code, want) in headless_cases() {
        let rc = env.rc(&format!("{tool}.bsc"));
        let args = fill(&words, &env, &rc);
        let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let o = env.run(&refs);
        o.expect(code);
        if code == 0 {
            let v = o.json();
            if v.is_object() {
                assert_eq!(v["mode"], "headless", "{tool}: {}", o.stdout);
            }
            assert!(o.stdout.contains(want), "{tool}: no {want} in {}", o.stdout);
        } else {
            assert!(o.stdout.trim().is_empty(), "{tool}: an error prints nothing on stdout: {}", o.stdout);
            assert!(o.stderr.contains(want), "{tool}: no {want} in {}", o.stderr);
            let last: Value = serde_json::from_str(o.stderr.lines().last().unwrap()).unwrap();
            assert_eq!(last["exit"], code, "{tool}: {}", o.stderr);
        }
        // the edits are in the file
        let saved = std::fs::read_to_string(&rc).unwrap();
        match tool {
            "add_part" => assert!(saved.contains("\"R2\""), "{saved}"),
            "set_param" => assert!(saved.contains("2200"), "{saved}"),
            "delete" => assert!(!saved.contains("\"C1\""), "{saved}"),
            "save_circuit" => assert!(Path::new(&env.path("saved.bsc")).is_file()),
            "screenshot" => assert_eq!(&std::fs::read(env.path("shot.png")).unwrap()[1..4], b"PNG"),
            "get_report" => assert!(std::fs::read_to_string(env.path("report.html")).unwrap().contains("RC step")),
            "create_symbol" => assert!(saved.contains("app-cli-sym")),
            "create_part" => assert!(env.dir.join("home").join("BetterSPICE").join("parts").join("1n4148.bspart").is_file(), "written to the scratch user library"),
            // the bill of materials of a real example that has a library part: the exact counts, the grouped
            // resistors, U1 with the shipped library's part number, maker and package, and the exclusion list
            "get_bom" => {
                let b = o.json();
                assert_eq!(b["counts"], json!({"parts": 33, "rows": 20, "excluded": 11, "real": 22}), "{b}");
                let rows = b["rows"].as_array().unwrap();
                assert_eq!(rows.len(), 20, "{b}");
                let group = rows.iter().find(|r| r["designators"] == json!(["RGS", "R2", "RT"])).unwrap_or_else(|| panic!("no RGS/R2/RT row: {b}"));
                assert_eq!(group["quantity"], json!(3));
                assert_eq!(group["value"], json!("10 kΩ"));
                assert_eq!(group["partNumber"], json!(""));
                let u1 = rows.iter().find(|r| r["designators"] == json!(["U1"])).unwrap_or_else(|| panic!("no U1 row: {b}"));
                assert_eq!(u1["type"], json!("subckt"));
                assert_eq!(u1["partNumber"], json!("UC3843"), "the shipped library's canonical MPN");
                assert_eq!(u1["manufacturer"], json!("Texas Instruments"));
                assert_eq!(u1["package"], json!("PDIP-8"));
                assert_eq!(u1["notes"], json!(["vendor model: bordodynov/lib/lib/sub/UC3843.sub"]));
                assert_eq!(
                    b["excluded"],
                    json!([
                        {"type": "gnd", "quantity": 10, "reason": "a ground symbol"},
                        {"type": "vdc", "quantity": 1, "reason": "an ideal source used as stimulus"}
                    ]),
                    "{b}"
                );
            }
            _ => {}
        }
    }
}

/// `--headless` mirrors BSPICE_HEADLESS=1, and a batch keeps the headless circuit and its last run between lines.
#[test]
fn headless_flag_batch_and_stdin() {
    let env = Env::new("batch", "1", None);
    let rc = env.rc("b.bsc");
    let script = format!("# a comment\nopen-circuit '{rc}'\n\nsimulate tran --stop 1m --max-step 10u\nget-measurements V(OUT)\nget-waveform V(OUT) --max-points 3\n{{\"tool\": \"add_part\", \"args\": {{\"type\": \"res\", \"at\": [10, 0]}}}}\nstatus\n");
    let o = env.run_in(&["batch"], Some(&script), &[]);
    o.expect(0);
    let rows: Vec<Value> = o.stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 6, "{}", o.stdout);
    assert!(rows.iter().all(|r| r["ok"] == true), "{}", o.stdout);
    assert_eq!(rows[1]["line"], 4);
    assert_eq!(rows[2]["result"]["last"]["measurements"]["V(OUT)"]["final"], 1.0);
    assert!(rows[3]["result"]["y"].as_array().unwrap().len() <= 4);
    assert_eq!(rows[4]["result"]["added"], json!(["R2"]));
    assert_eq!(rows[5]["result"]["circuit"]["parts"], 5);
    assert!(std::fs::read_to_string(&rc).unwrap().contains("\"R2\""));

    // a failing line stops the batch with its exit code; --keep-going runs the rest
    let f = env.path("b.txt");
    std::fs::write(&f, "select R1\nget-events\nadd-part\n").unwrap();
    let o = env.run(&["batch", &f]);
    o.expect(3);
    assert_eq!(o.stdout.lines().count(), 1);
    let o = env.run(&["batch", &f, "--keep-going"]);
    o.expect(3);
    let rows: Vec<Value> = o.stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.iter().map(|r| r["exit"].as_i64().unwrap_or(0)).collect::<Vec<_>>(), vec![3, 0, 2]);
    env.run(&["batch", "no/such/batch.txt"]).expect(2);

    // apply --ops - reads stdin; -o writes the JSON result to a file
    // (justify: the wire that keeps the turned R1 joined to C1 runs along C1's body, which the drawing check refuses)
    let o = env.run_in(&["--file", &rc, "apply", "--ops", "-", "-o", &env.path("apply.json"), "--pretty", "--justify", "test fixture: the turned R1 is wired along C1"], Some("[{\"op\":\"rotate\",\"ids\":[\"R1\"]}]"), &[]);
    o.expect(0);
    assert!(o.json()["written"].as_str().unwrap().ends_with("apply.json"));
    assert!(std::fs::read_to_string(env.path("apply.json")).unwrap().contains("\"applied\": true"));
    // the turned R1 still sits between V1 and C1 (the rotate used to drop its connections)
    let text = std::fs::read_to_string(&rc).unwrap();
    let d: Value = serde_json::from_str(&text).unwrap();
    let c = bs_engine::circuit::netlist(bs_engine::circuit::parse_file(&text).unwrap());
    let pin = |id: &str, k: usize| {
        let p = d["parts"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap();
        c.net_at([p["pins"][k][0].as_i64().unwrap() as i32, p["pins"][k][1].as_i64().unwrap() as i32])
    };
    let r1 = BTreeSet::from([pin("R1", 0), pin("R1", 1)]);
    assert!(pin("V1", 0).is_some() && pin("C1", 0).is_some() && pin("V1", 0) != pin("C1", 0), "{}", d["wires"]);
    assert_eq!(r1, BTreeSet::from([pin("V1", 0), pin("C1", 0)]), "R1 shares a net with V1 and with C1: {}", d["wires"]);
    // the global options also go before the command
    let o = env.run(&["--headless", "--pretty", "status"]);
    o.expect(0);
    assert!(o.stdout.contains("\n  \"headlessForced\": true"), "{}", o.stdout);
    let o = env.run(&["status", "--file", &rc]);
    assert_eq!(o.expect(0).json()["circuit"]["name"], "RC step");
    // bad arguments: exit 2, the message on stderr
    for args in [vec!["add-part"], vec!["add-part", "res", "--bogus", "1"], vec!["set-mode", "sideways"], vec!["--port", "0", "status"], vec!["nope"], vec!["call", "pause", "--json", "[]"]] {
        let o = env.run(&args);
        o.expect(2);
        assert!(o.stdout.is_empty() && o.stderr.starts_with("bspice app"), "{args:?}: {}", o.stderr);
    }
    // a missing --file is a tool error, exit 1
    env.run(&["--file", "no/such.bsc", "get-circuit"]).expect(1);
    // `call` takes the JSON arguments of any tool, from stdin too
    let o = env.run_in(&["--file", &rc, "call", "simulate", "--json", "-"], Some("{\"analysis\": \"op\"}"), &[]);
    assert!(o.expect(0).json()["nodeVoltages"].is_object());
    // watch needs the window
    let o = env.run(&["watch", "--count", "1"]);
    o.expect(3);
    assert!(o.stderr.contains("needs the BetterSPICE window"), "{}", o.stderr);
}

/// Every command forwarded to the window: the fake app receives exactly the tool's arguments, the result says
/// mode "app", and the caller is named.
#[test]
fn every_command_is_forwarded_to_the_window() {
    let app = fake_app(true);
    let env = Env::new("app", &app.port.to_string(), Some(TOKEN));
    std::fs::write(env.dir.join("sym.json"), "{\"id\": \"s\", \"pins\": []}").unwrap();
    for (tool, words, method, params) in app_cases() {
        if method.is_empty() {
            continue; // get_events: below
        }
        let args = fill(&words, &env, "");
        let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let before = app.methods().len();
        let o = env.run(&refs);
        o.expect(0);
        let v = o.json();
        assert_eq!(v["mode"], "app", "{tool}: {}", o.stdout);
        let (got, author) = app.last(method).unwrap_or_else(|| panic!("{tool}: the window got no `{method}`; it got {:?}", app.methods()));
        assert!(app.methods().len() > before, "{tool}: nothing new reached the window");
        if method == tool {
            assert_eq!(got, params, "{tool}");
            if !matches!(tool, "screenshot" | "get_circuit") {
                assert_eq!(v["echo"], method, "{tool}: {}", o.stdout);
            }
        }
        assert_eq!(author, "ai:cli", "{tool}");
    }
    // the screenshot is the window's PNG
    assert_eq!(&std::fs::read(env.path("window.png")).unwrap()[1..4], b"PNG");
    // the report was computed on the window's document
    assert!(std::fs::read_to_string(env.path("app-report.html")).unwrap().contains("RC step"));
    // --agent names the caller
    env.run(&["--agent", "tester", "pause"]).expect(0);
    assert_eq!(app.last("pause").unwrap().1, "ai:tester");
    // status: reachable, the app's version, the open circuit
    let o = env.run(&["status"]);
    let s = o.expect(0).json();
    assert_eq!((s["mode"].as_str(), s["reachable"].as_bool(), s["app"].as_str()), (Some("app"), Some(true), Some("BetterSPICE (fake)")));
    assert_eq!(s["appVersion"], env!("CARGO_PKG_VERSION"));
    assert_eq!(s["circuit"]["name"], "RC step");
    assert_eq!(s["circuit"]["path"], "C:/fake/rc.bsc");
    assert_eq!(s["circuit"]["parts"], 4);
    // --headless and --file never touch the window
    let n = app.methods().len();
    let rc = env.rc("h.bsc");
    assert_eq!(env.run(&["--headless", "get-circuit"]).expect(0).json()["mode"], "headless");
    assert_eq!(env.run(&["--file", &rc, "add-part", "res", "--at", "10,0"]).expect(0).json()["mode"], "headless");
    env.run_in(&["get-circuit"], None, &[("BSPICE_HEADLESS", "1")]).expect(0);
    assert_eq!(app.methods().len(), n, "a headless run reached the window: {:?}", &app.methods()[n..]);
    // a batch keeps one connection
    let o = env.run_in(&["batch"], Some("select R1\nset-mode schematic\n"), &[]);
    o.expect(0);
    assert_eq!(o.stdout.lines().count(), 2);
    assert_eq!(app.last("set_mode").unwrap().0, json!({"mode": "schematic"}));
}

/// get_events returns what the window pushed; watch streams it as JSON lines and stops after --count.
#[test]
fn app_events_are_returned_and_streamed() {
    let app = fake_app(true);
    let env = Env::new("events", &app.port.to_string(), Some(TOKEN));
    // the window emits circuit.changed before answering get_circuit: get-events on the same connection returns it
    let o = env.run_in(&["batch"], Some("get-circuit\nget-events\n"), &[]);
    o.expect(0);
    let rows: Vec<Value> = o.stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let ev = &rows[1]["result"];
    assert_eq!(ev["mode"], "app");
    assert!(ev["events"].as_array().unwrap().iter().any(|e| e["event"] == "circuit.changed" && e["data"]["cause"] == "get_circuit"), "{ev}");
    // a single get-events: no events yet, still mode app
    let o = env.run(&["get-events"]);
    assert_eq!(o.expect(0).json(), json!({"events": [], "mode": "app"}));
    // watch: the user selects things every 100 ms
    let stop = Arc::new(AtomicBool::new(false));
    let emitter = {
        let (hub, stop) = (app.hub.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut i = 0;
            while !stop.load(Ordering::SeqCst) {
                hub.emit("selection.changed", json!({"ids": [format!("R{i}")]}));
                i += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    };
    let o = env.run(&["watch", "--count", "3", "--interval", "0.05"]);
    stop.store(true, Ordering::SeqCst);
    let _ = emitter.join();
    o.expect(0);
    let lines: Vec<Value> = o.stdout.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3, "{}", o.stdout);
    assert!(lines.iter().all(|l| l["event"] == "selection.changed"), "{}", o.stdout);
    // --seconds ends a quiet watch with exit 0
    let t0 = Instant::now();
    let o = env.run(&["watch", "--seconds", "0.5"]);
    o.expect(0);
    assert!(o.stdout.is_empty() && t0.elapsed() < Duration::from_secs(20));
}

/// A wrong token: the window refuses the connection, so every edit is refused with the reason (exit 4), view tools
/// exit 3, read-only lookups still answer (with a note on stderr), status says why (exit 3). Nothing reaches the
/// window, and --headless works on files on purpose.
#[test]
fn a_wrong_token_refuses_edits_with_the_reason() {
    let app = fake_app(true);
    let env = Env::new("auth", &app.port.to_string(), Some("wrong-token-0123456789abcdef"));
    for args in [vec!["add-part", "res", "--at", "0,0"], vec!["get-circuit"], vec!["simulate", "op"], vec!["open-circuit", "--json", "{\"bsc\":1}"], vec!["get-report"], vec!["apply", "--ops", "[]"]] {
        let o = env.run(&args);
        o.expect(4);
        // a wrong token never leaves this side: the server cannot prove it holds it
        assert!(o.stderr.contains("cannot reach its window") && o.stderr.contains("did not prove it holds the token") && o.stderr.contains("Nothing was done"), "{args:?}: {}", o.stderr);
        assert!(o.stderr.contains("--headless"), "{}", o.stderr);
        assert!(o.stdout.is_empty());
    }
    let o = env.run(&["select", "R1"]);
    o.expect(3);
    assert!(o.stderr.contains("could not be reached") && o.stderr.contains("refused"), "{}", o.stderr);
    let o = env.run(&["list-examples", "--limit", "1"]);
    o.expect(0);
    assert!(o.stderr.contains("NOT in the BetterSPICE window"), "{}", o.stderr);
    let o = env.run(&["status"]);
    let s = o.expect(3).json();
    assert_eq!((s["reachable"].as_bool(), s["running"].as_bool()), (Some(false), Some(true)));
    assert!(s["problem"].as_str().unwrap().contains("refused"), "{s}");
    let o = env.run(&["watch", "--count", "1"]);
    o.expect(3);
    assert!(o.stderr.contains("refused"), "{}", o.stderr);
    let rc = env.rc("a.bsc");
    env.run(&["--headless", "--file", &rc, "add-part", "res", "--at", "10,0"]).expect(0);
    assert!(app.methods().is_empty(), "a refused caller reached the window: {:?}", app.methods());

    // no token file at all: refused too, the message names the token path
    let none = Env::new("auth-none", &app.port.to_string(), None);
    let o = none.run(&["delete", "R1"]);
    o.expect(4);
    assert!(o.stderr.contains("no agent token"), "{}", o.stderr);
}

/// The relay answers but no window is connected to it: edits refused (exit 4), view tools exit 3.
#[test]
fn a_hub_without_a_window_refuses_edits() {
    let app = fake_app(false);
    let env = Env::new("nowin", &app.port.to_string(), Some(TOKEN));
    let o = env.run(&["get-circuit"]);
    o.expect(4);
    assert!(o.stderr.contains("no window is connected"), "{}", o.stderr);
    env.run(&["pause"]).expect(3);
    let s = env.run(&["status"]);
    assert!(s.expect(3).json()["problem"].as_str().unwrap().contains("no window is connected"));
}

/// What a report is made of must not depend on the road: the same circuit through the window (its engine-input document)
/// and headless on the file gives the same page, for every option. Only the clock and the file name differ.
#[test]
fn get_report_is_the_same_through_the_window_and_headless() {
    let app = fake_app(true);
    let env = Env::new("report-same", &app.port.to_string(), Some(TOKEN));
    let rc = env.rc("same.bsc");
    let strip = |html: String| -> String {
        // the clock, the file name, and the date in the title block
        html.lines().filter(|l| !l.contains("same.bsc") && !l.contains("untitled.bsc") && !l.contains("generated") && !l.contains("UTC") && !l.contains("fake")).collect::<Vec<_>>().join("
")
    };
    let cases: Vec<Vec<&str>> = vec![
        vec![],
        vec!["--sections", "tran", "--sections", "summary"],
        vec!["--sections", "parts", "--theme", "light"],
        vec!["--theme", "dark", "--run-missing"],
        vec!["--run-missing", "--sections", "ac", "--sections", "tol", "--sections", "dc"],
        vec!["--sections", "spectrum", "--run-missing", "--fft-window", "hann"],
    ];
    for (i, extra) in cases.iter().enumerate() {
        let (a, b) = (env.path(&format!("h{i}.html")), env.path(&format!("w{i}.html")));
        let mut h = vec!["--file", rc.as_str(), "get-report", "--out", a.as_str()];
        h.extend(extra);
        let mut w = vec!["get-report", "--out", b.as_str()];
        w.extend(extra);
        let (oh, ow) = (env.run(&h), env.run(&w));
        assert_eq!(oh.code, ow.code, "{extra:?}
headless: {} {}
window: {} {}", oh.stdout, oh.stderr, ow.stdout, ow.stderr);
        if oh.code != Some(0) {
            assert_eq!(oh.json()["error"]["message"], ow.json()["error"]["message"], "{extra:?}");
            continue;
        }
        assert_eq!(oh.json()["mode"], "headless");
        assert_eq!(ow.json()["mode"], "app");
        let (ha, hb) = (strip(std::fs::read_to_string(&a).unwrap()), strip(std::fs::read_to_string(&b).unwrap()));
        if ha != hb {
            let at = ha.lines().zip(hb.lines()).position(|(x, y)| x != y).unwrap_or(0);
            panic!("{extra:?}: the report differs at line {at}:
headless: {}
window:   {}", ha.lines().nth(at).unwrap_or(""), hb.lines().nth(at).unwrap_or(""));
        }
        assert_eq!(oh.json()["bytes"].as_u64().is_some(), true);
    }
}

/// RV3-2: `-o` naming the open circuit wrote the result JSON over the circuit (exit 0, "written"), and the MCP
/// `get_report` `out` the report HTML. Both are refused with E_FILE and the circuit stays, in any spelling of its path.
#[test]
fn an_output_that_is_the_open_circuit_is_refused() {
    let env = Env::new("same-out", "1", None);
    let rc = env.rc("Same é.bsc");
    let before = std::fs::read_to_string(&rc).unwrap();
    let upper = env.path("SAME é.BSC");
    // "SAME é.BSC" is the same file only where names ignore case (Windows, macOS): on Linux it is another file, which may be
    // written (the Linux run in WSL failed here, T1). There the case-variant checks use the circuit's own name
    let folds = std::path::Path::new(&upper).exists();
    let upper = if folds { upper } else { rc.clone() };
    for out in [rc.as_str(), upper.as_str()] {
        let o = env.run(&["--file", &rc, "simulate", "op", "-o", out]);
        o.expect(1);
        assert!(o.stderr.contains("E_FILE") && o.stderr.contains("is the circuit file itself"), "{}", o.stderr);
        assert_eq!(std::fs::read_to_string(&rc).unwrap(), before, "the circuit was overwritten through {out}");
    }
    let o = env.run(&["--file", &rc, "get-report", "--out", &upper]);
    o.expect(1);
    assert!(o.stderr.contains("is the circuit file itself"), "{}", o.stderr);
    assert_eq!(std::fs::read_to_string(&rc).unwrap(), before, "the report replaced the circuit");
    // another output file is written as before
    env.run(&["--file", &rc, "simulate", "op", "-o", &env.path("op.json")]).expect(0);
    assert!(std::fs::read_to_string(env.path("op.json")).unwrap().contains("nodeVoltages"));
}

// ------------------------------------------------------------------------------------------------
// W86 fixes outside `bspice app`: the command-aware flag parsing (W85 finding 1) and `--fail-on` on `derate` (P4 review
// follow-up). Each one spawns the real binary, because the regression lives in the argument parser `main()` runs.

fn scratch_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-cli-w86-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run_bspice(args: &[&str]) -> std::process::Output {
    Command::new(bin()).args(args).env("BSPICE_PORT", unused_port()).env("BSPICE_PSPICE", "off").stdin(Stdio::null()).output().unwrap()
}

fn output_text(o: &std::process::Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// W85 finding 1: `--json` was made a global switch, so the documented `bspice verify <target> --json out.json` exited 2
/// (`verify takes one file but got: <target> <out.json>`) and wrote nothing. The value form and the `=` form both run and
/// write valid JSON now.
#[test]
fn verify_json_takes_its_file() {
    let dir = scratch_dir("verify-json");
    let f = fixture("rc.bsc");
    let f = f.to_string_lossy().to_string();
    let out = dir.join("verify.json");
    let o = run_bspice(&["verify", f.as_str(), "--json", out.to_str().unwrap()]);
    let text = output_text(&o);
    if text.contains("ngspice.dll was not found") || text.contains("libngspice.so was not found") || text.contains("ngspice not found") {
        let why = text.lines().find(|l| l.contains("not found")).unwrap_or("the run said ngspice is missing").trim();
        bs_ngspice::skip_test!("ngspice library not found for `bspice verify --json` (set BSPICE_NGSPICE to {} or its folder): {why}", bs_ngspice::library_name());
    }
    assert_ne!(o.status.code(), Some(2), "`--json` swallowed out.json as a file: {text}");
    assert_eq!(o.status.code(), Some(0), "{text}");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap_or_else(|e| panic!("no JSON written: {e}: {text}"))).unwrap();
    assert!(v["summary"].is_object() && v["results"].is_array(), "{v}");
    // the `=` form keeps working
    let eq = dir.join("verify-eq.json");
    let eq_arg = format!("--json={}", eq.display());
    let o = run_bspice(&["verify", f.as_str(), eq_arg.as_str()]);
    assert_eq!(o.status.code(), Some(0), "{}", output_text(&o));
    serde_json::from_str::<Value>(&std::fs::read_to_string(&eq).unwrap()).expect("valid JSON from the = form");
    let _ = std::fs::remove_dir_all(&dir);
}

/// W85 finding 1: `bspice verify-approx --json out.json` exited 2 (`takes no file arguments but got: out.json`). The full
/// fixture run takes about a minute, which the suite does not need for a parser regression: `--models` naming a file
/// stops it after the argument checks, and reaching that check is the proof that the space form parsed.
#[test]
fn verify_approx_json_takes_its_file() {
    let dir = scratch_dir("approx-json");
    let out = dir.join("approx.json");
    let not_a_folder = dir.join("not-a-folder");
    std::fs::write(&not_a_folder, "x").unwrap();
    let o = run_bspice(&["verify-approx", "--json", out.to_str().unwrap(), "--models", not_a_folder.to_str().unwrap()]);
    let text = output_text(&o);
    assert_ne!(o.status.code(), Some(2), "`--json` swallowed out.json as a file: {text}");
    assert!(text.contains("is not a folder"), "the --models check runs after the parse: {text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A circuit for the `derate` tests: a resistor at `prated` watts driven at 10 V through 1 kOhm (0.1 W).
fn derate_circuit(dir: &Path, name: &str, prated: f64) -> String {
    let doc = json!({"bsc": 1, "name": name, "parts": [
        {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 8]], "p": {"v": 10}},
        {"id": "G", "type": "gnd", "pins": [[0, 8]]},
        {"id": "R1", "type": "res", "pins": [[10, 0], [10, 8]], "p": {"r": 1000}, "prated": prated}],
        "wires": [[0, 0, 10, 0], [0, 8, 10, 8]], "labels": []});
    let f = dir.join(format!("{name}.bsc"));
    std::fs::write(&f, doc.to_string()).unwrap();
    f.to_string_lossy().into_owned()
}

/// `derate --json` stays a switch (the report object prints; it takes no file), and `--fail-on smoke` makes a part over a
/// rating exit 1 while the report is still printed.
#[test]
fn derate_fail_on_smoke_exits_1_with_a_smoke_part() {
    let dir = scratch_dir("derate-smoke");
    let f = derate_circuit(&dir, "smoke", 0.05); // 0.1 W against 50 mW = 200 %: smoke
    let o = run_bspice(&["derate", f.as_str(), "--op", "--json"]);
    assert_eq!(o.status.code(), Some(0), "without --fail-on a smoke row is still exit 0: {}", output_text(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("--json must print the object: {e}: {}", output_text(&o)));
    assert_eq!(v["summary"]["smoke"], json!(1), "{v}");
    let o = run_bspice(&["derate", f.as_str(), "--op", "--json", "--fail-on", "smoke"]);
    assert_eq!(o.status.code(), Some(1), "--fail-on smoke must exit 1: {}", output_text(&o));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("the report is printed before the exit code: {e}"));
    assert_eq!(v["summary"]["smoke"], json!(1), "{v}");
    assert!(output_text(&o).contains("1 part(s) are over a rating (--fail-on smoke)"), "{}", output_text(&o));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--fail-on derate` with only passing parts: the report is produced and the exit stays 0.
#[test]
fn derate_fail_on_derate_exits_0_with_only_passes() {
    let dir = scratch_dir("derate-pass");
    let f = derate_circuit(&dir, "pass", 0.2); // 0.1 W against 200 mW = 50 %: pass
    for args in [vec!["derate", f.as_str(), "--op", "--fail-on", "derate"], vec!["derate", f.as_str(), "--op", "--json", "--fail-on", "derate"]] {
        let o = run_bspice(&args);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", output_text(&o));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `--fail-on` value that is not `smoke` or `derate` is a usage error (exit 2) naming both.
#[test]
fn derate_fail_on_refuses_a_bad_value() {
    let dir = scratch_dir("derate-bad");
    let f = derate_circuit(&dir, "bad", 0.2);
    let o = run_bspice(&["derate", f.as_str(), "--op", "--fail-on", "bogus"]);
    assert_eq!(o.status.code(), Some(2), "{}", output_text(&o));
    let text = output_text(&o);
    assert!(text.contains("--fail-on takes `smoke`") && text.contains("`derate`") && text.contains("bogus"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `bspice app measure` surface on a real run of the square reference deck: THD in percent from the run's own
/// fundamental (no f0), THD+N in dB limited to a 20 Hz..20 kHz band, and the 49-harmonic THD in the same answer. The
/// definitions go through `--measurements @file`, the shape a shell uses.
#[test]
fn measure_reads_thd_and_thdn_from_a_run() {
    let env = Env::new("thd", "1", None);
    let deck = env.path("four_square.bsc");
    std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../verification/circuits/four_square.bsc"), &deck).expect("the square reference deck");
    let defs = env.path("defs.json");
    std::fs::write(
        &defs,
        json!([
            {"name": "THD out", "kind": "thd", "signal": "V(OUT)"},
            {"name": "THD+N out", "kind": "thd+n", "signal": "V(OUT)", "unit": "dB", "bw": 20000, "high_pass": 20},
            {"name": "THD 49", "kind": "thd", "signal": "V(OUT)", "harmonics": 49}
        ])
        .to_string(),
    )
    .unwrap();
    let script = format!("open-circuit \"{deck}\" --purpose scratch\nsimulate tran --stop 4m --max-step 5e-7\nmeasure --measurements \"@{defs}\"\n");
    // the deck is a verification circuit (a source, a ground and a label): purpose scratch is the CLI's way to open a
    // circuit nobody sees, so the drawing check does not refuse it
    let o = env.run_in(&["batch"], Some(&script), &[]);
    o.expect(0);
    let lines: Vec<Value> = o.stdout.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON ({e}): {l}"))).collect();
    assert_eq!(lines.len(), 3, "{}", o.stdout);
    assert!(lines.iter().all(|r| r["ok"] == true), "{}", o.stdout);
    let m = &lines[2]["result"];
    let rows = m["results"].as_array().unwrap_or_else(|| panic!("no results: {m}"));
    assert_eq!(rows.len(), 3, "{m}");
    assert_eq!(rows[0]["name"], "THD out");
    assert_eq!(rows[0]["kind"], "thd");
    assert_eq!(rows[0]["unit"], "%");
    let v = rows[0]["value"].as_f64().unwrap_or_else(|| panic!("no THD value: {m}"));
    assert!((v - 42.9).abs() < 0.5, "the square's THD over 2..9 is {v} %");
    assert_eq!(rows[1]["kind"], "thdn", "the thd+n spelling is the thdn kind: {m}");
    assert_eq!(rows[1]["unit"], "dB");
    let db = rows[1]["value"].as_f64().unwrap_or_else(|| panic!("no THD+N value: {m}"));
    assert!(db < 0.0 && db > -30.0, "the 20 Hz..20 kHz THD+N in dB is {db}");
    let v49 = rows[2]["value"].as_f64().unwrap_or_else(|| panic!("no 49-harmonic value: {m}"));
    assert!(v49 > 46.0 && v49 < 48.0, "the square's THD over 2..49 is {v49} %");
    assert_eq!(m["allPass"], json!(true));
}
