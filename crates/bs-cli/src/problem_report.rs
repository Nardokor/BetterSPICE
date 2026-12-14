//! `bspice report-problem` and the MCP `report_problem` tool: Help > Report a problem (and Suggest a feature) without
//! the window. The body is the one the dialog builds (ui/src/shell/reportSend.ts `reportBody` / `suggestionBody`) and
//! goes out through the same sender as the dialog's Send button (bs-update `bugreport::send`), to the report Worker
//! (web/report/worker.js, docs/REPORTS.md).
//!
//! Nothing is sent by building or previewing a report. The command sends only with `--send` or a typed yes; the MCP
//! tool only after the user accepts the preview in an elicitation form. The circuit, the app log and a contact address
//! are left out unless asked for.
use serde_json::{json, Value};
use std::path::Path;

/// The Worker's limits (web/report/worker.js LIMITS, reportSend.ts LIMITS and SUGGEST_LIMITS).
const MAX_DESCRIPTION: usize = 20_000;
const MAX_CONTACT: usize = 200;
const MAX_CIRCUIT: usize = 1_000_000;
const MAX_CIRCUIT_NAME: usize = 200;
const MAX_DIAGNOSTICS: usize = 200_000;
const MAX_WISH: usize = 200;
/// Lines of the app log the dialog adds (diagnosticsText.ts LOG_LINES).
pub const LOG_LINES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bug,
    Suggestion,
}

impl Kind {
    pub fn parse(s: &str) -> Result<Kind, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "bug" | "problem" => Ok(Kind::Bug),
            "suggestion" | "feature" => Ok(Kind::Suggestion),
            other => Err(format!("Unknown kind `{other}`. Use bug or suggestion.")),
        }
    }
}

/// What the user asked to send.
pub struct Request<'a> {
    pub kind: Kind,
    /// Bug: what happened. Suggestion: the wish on the first line, what it would help with after it.
    pub text: &'a str,
    /// The circuit file to attach (its file name and text are sent).
    pub circuit: Option<&'a Path>,
    pub contact: Option<&'a str>,
    /// Add the last lines of the app's log (bugs only).
    pub log: bool,
    /// The `build` field: how it was sent ("command line", "MCP").
    pub build: &'a str,
}

/// A report ready to send: the JSON body and the text that shows every field of it.
#[derive(Debug)]
pub struct Report {
    pub body: Value,
    pub preview: String,
}

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn os() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The last `n` lines of the desktop app's log, or None when there is none on this PC.
fn log_tail(n: usize) -> Option<String> {
    let b = std::fs::read(crate::hub::config_dir().join("betterspice.log")).ok()?;
    let t = String::from_utf8_lossy(&b);
    let all: Vec<&str> = t.lines().collect();
    Some(all[all.len().saturating_sub(n)..].join("\n"))
}

/// The diagnostics of a bug report: what the dialog's diagnostics say that a command line knows.
fn diagnostics(build: &str, log: bool) -> String {
    let mut l = vec![
        "### BetterSPICE diagnostics".to_string(),
        format!("- Version: {}", version()),
        format!("- Build: {build}"),
        format!("- System: {}", os()),
        format!("- Engine: {}", if crate::sim::engine_available() { "linked" } else { "missing" }),
    ];
    if log {
        l.push(String::new());
        l.push(format!("### Log (last {LOG_LINES} lines)"));
        l.push("```".into());
        l.push(match log_tail(LOG_LINES) {
            Some(t) if !t.trim().is_empty() => t,
            Some(_) => "The log is empty.".into(),
            None => "No app log on this PC.".into(),
        });
        l.push("```".into());
    }
    l.join("\n")
}

fn size_text(n: usize) -> String {
    if n < 1024 {
        format!("{n} bytes")
    } else if n < 1_048_576 {
        format!("{:.1} kB", n as f64 / 1024.0)
    } else {
        format!("{:.2} MB", n as f64 / 1_048_576.0)
    }
}

/// Build the report: the body the dialog would send and its preview. Err: why it cannot be sent (nothing read is kept).
pub fn build(r: &Request) -> Result<Report, String> {
    let text = r.text.trim();
    if text.is_empty() {
        return Err(match r.kind {
            Kind::Bug => "The report text is empty. Write what happened.".into(),
            Kind::Suggestion => "The suggestion is empty. Write what you would like.".into(),
        });
    }
    let (what, why) = match r.kind {
        Kind::Bug => ("", ""),
        Kind::Suggestion => {
            let (w, y) = text.split_once('\n').unwrap_or((text, ""));
            (w.trim(), y.trim())
        }
    };
    if r.kind == Kind::Suggestion && what.chars().count() > MAX_WISH {
        return Err(format!("The first line is longer than {MAX_WISH} characters. Put the wish on one short line."));
    }
    let description = match r.kind {
        Kind::Bug => text.to_string(),
        Kind::Suggestion if why.is_empty() => what.to_string(),
        Kind::Suggestion => format!("{what}\n\n{why}"),
    };
    if description.chars().count() > MAX_DESCRIPTION {
        return Err(format!("The text is longer than {MAX_DESCRIPTION} characters."));
    }
    let contact = r.contact.map(str::trim).filter(|c| !c.is_empty());
    if let Some(c) = contact {
        if c.chars().count() > MAX_CONTACT || c.contains(['\r', '\n']) {
            return Err(format!("The contact address must be one line of at most {MAX_CONTACT} characters."));
        }
    }
    let circuit = match r.circuit {
        None => None,
        Some(p) => {
            let bytes = std::fs::read(p).map_err(|e| format!("Cannot read the circuit {}: {e}.", p.display()))?;
            let text = String::from_utf8(bytes).map_err(|_| format!("{} is not a text file. Attach the .bsc circuit.", p.display()))?;
            if text.chars().count() > MAX_CIRCUIT {
                return Err("The circuit is bigger than 1 MB. Leave it out, or attach it to a GitHub issue.".into());
            }
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "circuit.bsc".into());
            if name.chars().count() > MAX_CIRCUIT_NAME {
                return Err("The circuit file name is too long. Rename the file.".into());
            }
            Some((name, text))
        }
    };
    let diag = match r.kind {
        Kind::Bug => diagnostics(r.build, r.log),
        // a suggestion carries no diagnostics or log (the dialog's suggestionBody)
        Kind::Suggestion => String::new(),
    };
    if diag.chars().count() > MAX_DIAGNOSTICS {
        return Err("The diagnostics are too long. Leave out the log.".into());
    }

    let mut body = json!({"v": 1, "description": description, "version": version(), "build": r.build, "os": os(), "diagnostics": diag});
    if let Some(c) = contact {
        body["contact"] = json!(c);
    }
    if let Some((name, text)) = &circuit {
        body["circuit"] = json!({"name": name, "text": text});
    }
    if r.kind == Kind::Suggestion {
        body["kind"] = json!("suggestion");
    }

    let circuit_line = match &circuit {
        Some((name, text)) => format!("Circuit file: {name} ({})", size_text(text.len())),
        None => "Circuit file: not attached".into(),
    };
    let mut p: Vec<String> = match r.kind {
        Kind::Bug => vec!["What happened:".into(), description.clone()],
        Kind::Suggestion => vec![
            "What would you like:".into(),
            what.to_string(),
            String::new(),
            "What it would help you do:".into(),
            if why.is_empty() { "Not written.".into() } else { why.to_string() },
        ],
    };
    p.extend([
        String::new(),
        format!("Version: {}", version()),
        format!("Build: {}", r.build),
        format!("System: {}", os()),
        format!("Contact address: {}", contact.unwrap_or("none")),
        circuit_line,
        "Screenshot: not attached".into(),
        String::new(),
    ]);
    match r.kind {
        Kind::Bug => {
            p.push("Diagnostics:".into());
            p.push(diag);
        }
        Kind::Suggestion => p.push("No diagnostics or log are sent with a suggestion.".into()),
    }
    Ok(Report { body, preview: p.join("\n") })
}

/// The Worker's answer as the report number, or the reason it was refused (reportSend.ts `readAnswer`).
pub fn read_answer(status: u16, text: &str) -> Result<String, String> {
    let j: Option<Value> = serde_json::from_str(text).ok();
    if status == 201 {
        if let Some(id) = j.as_ref().and_then(|j| j["id"].as_str()) {
            return Ok(id.to_string());
        }
    }
    Err(j
        .as_ref()
        .and_then(|j| j["error"]["message"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("The report service answered {status}.")))
}

/// Send the report: Ok(report number) or Err(why it was not taken).
pub fn send(r: &Report) -> Result<String, String> {
    let base = bs_update::bugreport::report_base();
    let (status, text) = bs_update::bugreport::send(&base, &r.body.to_string(), version())?;
    read_answer(status, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req<'a>(kind: Kind, text: &'a str) -> Request<'a> {
        Request { kind, text, circuit: None, contact: None, log: false, build: "command line" }
    }

    #[test]
    fn a_bug_report_is_the_dialogs_body_with_nothing_optional() {
        let r = build(&req(Kind::Bug, "  The battery reads 10 V.\n")).unwrap();
        let b = &r.body;
        assert_eq!(b["v"], 1);
        assert_eq!(b["description"], "The battery reads 10 V.");
        assert_eq!(b["build"], "command line");
        assert_eq!(b["version"], env!("CARGO_PKG_VERSION"));
        for k in ["contact", "circuit", "screenshot", "kind", "pictures"] {
            assert!(b.get(k).is_none(), "{k} is left out unless asked for");
        }
        let d = b["diagnostics"].as_str().unwrap();
        assert!(d.starts_with("### BetterSPICE diagnostics") && !d.contains("### Log"), "{d}");
        assert!(r.preview.contains("Contact address: none") && r.preview.contains("Circuit file: not attached"));
    }

    #[test]
    fn a_suggestion_splits_the_wish_and_sends_no_diagnostics() {
        let r = build(&req(Kind::Suggestion, "A report command\nSo an agent can send reports.")).unwrap();
        assert_eq!(r.body["kind"], "suggestion");
        assert_eq!(r.body["description"], "A report command\n\nSo an agent can send reports.");
        assert_eq!(r.body["diagnostics"], "");
        assert!(r.preview.contains("What would you like:\nA report command"));
        let long = "x".repeat(MAX_WISH + 1);
        assert!(build(&req(Kind::Suggestion, &long)).unwrap_err().contains("first line"));
    }

    #[test]
    fn circuit_and_contact_go_only_when_given_and_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("test.bsc");
        std::fs::write(&f, r#"{"bsc":1,"parts":[]}"#).unwrap();
        let mut q = req(Kind::Bug, "x");
        q.circuit = Some(&f);
        q.contact = Some(" me@example.com ");
        let r = build(&q).unwrap();
        assert_eq!(r.body["circuit"]["name"], "test.bsc");
        assert_eq!(r.body["circuit"]["text"], r#"{"bsc":1,"parts":[]}"#);
        assert_eq!(r.body["contact"], "me@example.com");
        assert!(r.preview.contains("Circuit file: test.bsc (20 bytes)"));
        q.contact = Some("a\nb");
        assert!(build(&q).unwrap_err().contains("one line"));
        q.contact = None;
        let missing = dir.path().join("none.bsc");
        q.circuit = Some(&missing);
        assert!(build(&q).unwrap_err().starts_with("Cannot read the circuit"));
        assert!(build(&req(Kind::Bug, " \n ")).unwrap_err().contains("empty"));
    }

    #[test]
    fn the_answer_is_the_report_number_or_the_services_reason() {
        assert_eq!(read_answer(201, r#"{"id":"aYrpzZMKL5"}"#).unwrap(), "aYrpzZMKL5");
        assert_eq!(read_answer(429, r#"{"error":{"code":"ip_limit","message":"Only 10 a day"}}"#).unwrap_err(), "Only 10 a day");
        assert_eq!(read_answer(502, "bad gateway").unwrap_err(), "The report service answered 502.");
    }
}
