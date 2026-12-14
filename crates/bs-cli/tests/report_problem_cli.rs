//! `bspice report-problem`: the report Help > Report a problem sends, from the command line. A local report service
//! (BS_REPORT_URL, loopback only) stands in for the Worker. Nothing is sent without `--send` or a typed yes; the
//! circuit, log and contact go only when given; the report number or the reason is printed.
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bspice"))
}

/// Every request body the service gets goes to the channel; each is answered with `answer`.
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

const OK: &str = "201 Created\r\ncontent-type: application/json\r\ncontent-length: 19\r\nconnection: close\r\n\r\n{\"id\":\"abcdefghij\"}";
const LIMITED: &str = "429 Too Many Requests\r\ncontent-type: application/json\r\ncontent-length: 55\r\nconnection: close\r\n\r\n{\"error\":{\"code\":\"ip_limit\",\"message\":\"Only 10 a day\"}}";
const QUIET: Duration = Duration::from_millis(500);

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

/// Run `bspice report-problem <words>` against `base`, with stdin closed (no terminal, so no prompt) and a scratch
/// config folder holding an app log.
fn run(base: &str, dir: &std::path::Path, words: &[&str]) -> Out {
    let o = Command::new(bin())
        .arg("report-problem")
        .args(words)
        .env("BS_REPORT_URL", base)
        .env("APPDATA", dir.join("cfg"))
        .env("XDG_CONFIG_HOME", dir.join("cfg"))
        .env("BSPICE_PORT", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Out { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).into(), stderr: String::from_utf8_lossy(&o.stderr).into() }
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-report-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("cfg").join("BetterSPICE")).unwrap();
    std::fs::write(d.join("cfg").join("BetterSPICE").join("betterspice.log"), "line one\nline two\n").unwrap();
    std::fs::write(d.join("report.md"), "The battery reads 10 V at a uic start.\n").unwrap();
    std::fs::write(d.join("test.bsc"), "{\"bsc\":1,\"parts\":[]}").unwrap();
    d
}

#[test]
fn without_send_it_prints_the_report_and_sends_nothing() {
    let (base, got) = report_service(OK);
    let d = scratch("preview");
    let o = run(&base, &d, &["--text", d.join("report.md").to_str().unwrap()]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("This is what will be sent:\n\nWhat happened:\nThe battery reads 10 V at a uic start."), "{}", o.stdout);
    assert!(o.stdout.contains("Contact address: none") && o.stdout.contains("Circuit file: not attached"), "{}", o.stdout);
    assert!(!o.stdout.contains("### Log"), "the log only when asked: {}", o.stdout);
    assert!(o.stdout.trim_end().ends_with("Nothing was sent. Add --send to send it."), "{}", o.stdout);
    assert!(got.recv_timeout(QUIET).is_err(), "nothing reached the service");
}

#[test]
fn send_sends_the_dialogs_body_with_what_was_asked_for_and_prints_the_number() {
    let (base, got) = report_service(OK);
    let d = scratch("send");
    let (text, bsc) = (d.join("report.md"), d.join("test.bsc"));
    let o = run(&base, &d, &["--text", text.to_str().unwrap(), "--circuit", bsc.to_str().unwrap(), "--contact", "me@example.com", "--log", "--send"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.trim_end().ends_with("Sent. Report number: abcdefghij"), "{}", o.stdout);
    let b = got.recv_timeout(Duration::from_secs(30)).expect("the report reached the service");
    assert_eq!(b["v"], 1);
    assert_eq!(b["description"], "The battery reads 10 V at a uic start.");
    assert_eq!(b["build"], "command line");
    assert_eq!(b["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(b["contact"], "me@example.com");
    assert_eq!(b["circuit"]["name"], "test.bsc");
    assert_eq!(b["circuit"]["text"], "{\"bsc\":1,\"parts\":[]}");
    assert!(b.get("kind").is_none(), "a bug report has no kind, as the dialog's");
    let diag = b["diagnostics"].as_str().unwrap();
    assert!(diag.contains("### Log (last 200 lines)\n```\nline one\nline two\n```"), "{diag}");
    assert!(got.recv_timeout(QUIET).is_err(), "sent once");
}

#[test]
fn a_suggestion_and_a_refusal() {
    let (base, got) = report_service(OK);
    let d = scratch("suggest");
    std::fs::write(d.join("wish.md"), "A report command\nSo an agent can send reports.\n").unwrap();
    let o = run(&base, &d, &["--kind", "suggestion", "--text", d.join("wish.md").to_str().unwrap(), "--log", "--send"]);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(o.stdout.contains("No diagnostics or log are sent with a suggestion."), "{}", o.stdout);
    let b = got.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(b["kind"], "suggestion");
    assert_eq!(b["description"], "A report command\n\nSo an agent can send reports.");
    assert_eq!(b["diagnostics"], "");

    let (base, _got) = report_service(LIMITED);
    let o = run(&base, &d, &["--text", d.join("report.md").to_str().unwrap(), "--send"]);
    assert_eq!(o.code, 1);
    assert!(o.stderr.contains("Not sent: Only 10 a day"), "{}", o.stderr);

    let o = run(&base, &d, &["--send"]);
    assert_eq!(o.code, 2, "no --text is a usage error");
    let o = run(&base, &d, &["--text", d.join("report.md").to_str().unwrap(), "--kind", "praise"]);
    assert_eq!(o.code, 2);
    assert!(o.stderr.contains("Use bug or suggestion"), "{}", o.stderr);
}
