//! `bspice app ...`: drive the running BetterSPICE window from a shell, one command per MCP tool.
//!
//! The commands, their flags and their help come from the MCP tool schema ([`crate::mcp::tools`]), and every call runs
//! through the same dispatch as `bspice mcp` ([`crate::mcp::Session::call_tool`]): forwarded to the window when it is
//! reachable (mode "app"), refused when the app runs but cannot be reached, headless on files otherwise. A new MCP
//! tool is a new command without a change here.
//!
//! Exit codes: 0 ok, 1 the tool failed, 2 bad arguments, 3 the window is needed but cannot be reached (view tools,
//! `watch`, a lost connection, `status` of an app that runs but cannot be used), 4 an edit refused because the app
//! runs but its window cannot be reached.
use crate::hub::{self, RpcError};
use crate::mcp::{self, Session};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub const EXIT_OK: u8 = 0;
pub const EXIT_TOOL: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_UNREACHABLE: u8 = 3;
pub const EXIT_REFUSED: u8 = 4;

/// Options every `bspice app` command takes, before or after the command name.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Global {
    pub port: Option<u16>,
    pub headless: bool,
    pub file: Option<String>,
    pub pretty: bool,
    pub output: Option<String>,
    pub agent: Option<String>,
    pub help: bool,
    /// `--scratch`: a headless quick run nobody sees, no drawing check (drawing.rs).
    pub scratch: bool,
}

/// Names of the global options (no MCP tool parameter may take one of them).
pub const GLOBAL_NAMES: &[&str] = &["port", "headless", "file", "pretty", "output", "o", "agent", "help", "h", "scratch"];

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// `bspice app` / `bspice app help`: the command list.
    Overview,
    /// `bspice app <command> --help`.
    Help(String),
    Status,
    Tools,
    Tool { tool: String, args: Value },
    Watch { interval: Duration, count: Option<usize>, seconds: Option<f64> },
    Batch { src: String, keep_going: bool },
}

/// State of one argument parse: stdin (`-`) can be read once.
#[derive(Default)]
pub struct Ctx {
    stdin_used: bool,
    /// Test hook: text served as stdin.
    pub stdin_text: Option<String>,
}

// ---------------------------------------------------------------- the schema

/// The MCP tool `name` (snake_case) as listed by `tools/list`.
pub fn tool_schema(name: &str) -> Option<Value> {
    mcp::tools().into_iter().find(|t| t["name"] == name)
}

/// `add_part` -> `add-part`.
pub fn command_name(tool: &str) -> String {
    tool.replace('_', "-")
}

/// Every tool and its command, in the MCP server's order.
pub fn commands() -> Vec<(String, String)> {
    mcp::tools().iter().filter_map(|t| t["name"].as_str().map(|n| (command_name(n), n.to_string()))).collect()
}

/// A command name (`add-part`, or the tool name `add_part`) to its tool.
pub fn resolve(cmd: &str) -> Option<String> {
    let want = cmd.replace('-', "_");
    mcp::tools().iter().filter_map(|t| t["name"].as_str()).find(|n| *n == want).map(String::from)
}

/// `maxStep` -> `max-step` (the flag of a parameter).
pub fn flag_name(prop: &str) -> String {
    let mut s = String::new();
    for c in prop.chars() {
        if c.is_ascii_uppercase() {
            s.push('-');
            s.push(c.to_ascii_lowercase());
        } else if c == '_' {
            s.push('-');
        } else {
            s.push(c);
        }
    }
    s
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| *c != '-' && *c != '_').collect::<String>().to_ascii_lowercase()
}

/// Parameters that may be given without a flag, in order. An array parameter takes every remaining word.
pub fn positionals(tool: &str) -> &'static [&'static str] {
    match tool {
        "open_circuit" | "save_circuit" | "import_file" | "open_example" | "check_drawing" => &["path"],
        "add_part" => &["type"],
        "set_param" => &["id", "key", "value"],
        "delete" | "move" | "select" | "view_focus" => &["ids"],
        "open_panel" => &["name"],
        "set_mode" => &["mode"],
        "show_trace" => &["probe"],
        "annotate" | "report_problem" => &["text"],
        "simulate" | "run_analysis" | "tolerance" | "temp_sweep" => &["analysis"],
        // `bspice app fmea <file>`: the file is a positional; without it the `--file` circuit (or the open one) runs
        "fmea" => &["path"],
        "get_waveform" => &["name"],
        "get_measurements" => &["names"],
        "parts_get" | "model_info" => &["id"],
        "place_part" => &["partRef"],
        "list_parts" | "parts_list" | "list_examples" => &["query"],
        _ => &[],
    }
}

/// How a parameter's words become JSON.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Str(Option<Vec<String>>),
    Int,
    Num,
    Bool,
    /// `x,y` grid point
    Point,
    /// `x,y;x,y`, repeatable
    Points,
    /// one word each, repeatable (no comma split: wire ids hold commas)
    Strings,
    /// JSON array or object, `@file`, `-`
    Objects,
    /// JSON object, `@file`, `-`, or `key=value,...`
    Object,
    /// JSON object or a string (open_circuit's `json`)
    ObjOrStr,
    /// JSON if it parses, else the word as a string (`10m`)
    Any,
}

pub fn kind_of(s: &Value) -> Kind {
    match s.get("type") {
        Some(Value::String(t)) => match t.as_str() {
            "string" => Kind::Str(s.get("enum").and_then(|e| e.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())),
            "integer" => Kind::Int,
            "number" => Kind::Num,
            "boolean" => Kind::Bool,
            "object" => Kind::Object,
            "array" => match s.pointer("/items/type").and_then(|t| t.as_str()) {
                Some("integer") | Some("number") => Kind::Point,
                Some("array") => Kind::Points,
                Some("string") => Kind::Strings,
                Some("object") => Kind::Objects,
                _ => Kind::Any,
            },
            _ => Kind::Any,
        },
        Some(Value::Array(ts)) if ts.iter().any(|t| t == "object") && ts.iter().any(|t| t == "string") => Kind::ObjOrStr,
        _ => Kind::Any,
    }
}

fn hint(k: &Kind) -> String {
    match k {
        Kind::Str(Some(e)) => format!("<{}>", e.join("|")),
        Kind::Str(None) => "<text>".into(),
        Kind::Int => "<n>".into(),
        Kind::Num => "<x>".into(),
        Kind::Bool => String::new(),
        Kind::Point => "<x,y>".into(),
        Kind::Points => "<x,y;x,y...>".into(),
        Kind::Strings => "<item>...".into(),
        Kind::Objects => "<json|@file|->".into(),
        Kind::Object => "<json|@file|-|key=value,...>".into(),
        Kind::ObjOrStr => "<json|@file|->".into(),
        Kind::Any => "<value>".into(),
    }
}

// ---------------------------------------------------------------- word -> JSON

fn load(raw: &str, ctx: &mut Ctx) -> Result<String, String> {
    if raw == "-" {
        if ctx.stdin_used {
            return Err("stdin (`-`) can be read only once per command".into());
        }
        ctx.stdin_used = true;
        let text = match ctx.stdin_text.take() {
            Some(t) => t,
            None => {
                let mut t = String::new();
                std::io::stdin().read_to_string(&mut t).map_err(|e| format!("cannot read stdin: {e}"))?;
                t
            }
        };
        return Ok(text.trim_start_matches('\u{feff}').to_string());
    }
    if let Some(p) = raw.strip_prefix('@') {
        return crate::fsx::read_text(Path::new(p));
    }
    Ok(raw.to_string())
}

fn parse_json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text.trim()).map_err(|e| format!("not valid JSON ({e})"))
}

fn parse_bool(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("`{raw}` is not true or false")),
    }
}

fn parse_point(raw: &str) -> Result<Value, String> {
    let t = raw.trim();
    let nums: Vec<&str> = if t.starts_with('[') {
        t.trim_start_matches('[').trim_end_matches(']').split(',').collect()
    } else {
        t.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).collect()
    };
    let v: Vec<i64> = nums.iter().map(|s| s.trim().parse::<i64>()).collect::<Result<_, _>>().map_err(|_| format!("`{raw}` is not a grid point x,y in whole grid units"))?;
    if v.len() != 2 {
        return Err(format!("`{raw}` is not a grid point x,y (two whole numbers)"));
    }
    Ok(json!(v))
}

fn append(prev: Option<Value>, items: Vec<Value>) -> Value {
    let mut a = prev.and_then(|p| p.as_array().cloned()).unwrap_or_default();
    a.extend(items);
    Value::Array(a)
}

/// One word for a parameter of kind `k` (`prev`: what earlier words of a repeatable parameter gave).
pub fn convert(k: &Kind, raw: &str, prev: Option<Value>, ctx: &mut Ctx) -> Result<Value, String> {
    Ok(match k {
        Kind::Str(e) => {
            if let Some(e) = e {
                if !e.iter().any(|x| x == raw) {
                    return Err(format!("`{raw}` is not one of {}", e.join(", ")));
                }
            }
            json!(raw)
        }
        Kind::Int => json!(raw.trim().parse::<i64>().map_err(|_| format!("`{raw}` is not a whole number"))?),
        Kind::Num => {
            let x = raw.trim().parse::<f64>().ok().or_else(|| bs_engine::params::parse_value(raw)).filter(|x| x.is_finite()).ok_or_else(|| format!("`{raw}` is not a finite number"))?;
            json!(x)
        }
        Kind::Bool => json!(parse_bool(raw)?),
        Kind::Point => parse_point(raw)?,
        Kind::Points => {
            if raw.trim().starts_with("[[") {
                let v = parse_json(raw)?;
                append(prev, v.as_array().cloned().ok_or("expected a JSON array of points")?)
            } else {
                let pts = raw.split(';').filter(|s| !s.trim().is_empty()).map(parse_point).collect::<Result<Vec<_>, _>>()?;
                append(prev, pts)
            }
        }
        Kind::Strings => {
            if raw.trim_start().starts_with('[') {
                let v = parse_json(raw)?;
                append(prev, v.as_array().cloned().ok_or("expected a JSON array")?)
            } else {
                append(prev, vec![json!(raw)])
            }
        }
        Kind::Objects => {
            let v = parse_json(&load(raw, ctx)?)?;
            match v {
                Value::Array(a) => append(prev, a),
                o @ Value::Object(_) => append(prev, vec![o]),
                _ => return Err("expected a JSON array of objects (or one object)".into()),
            }
        }
        Kind::Object => {
            let text = load(raw, ctx)?;
            let mut base = prev.and_then(|p| p.as_object().cloned()).unwrap_or_default();
            if text.trim_start().starts_with('{') {
                let v = parse_json(&text)?;
                base.extend(v.as_object().cloned().ok_or("expected a JSON object")?);
            } else {
                for kv in text.split(',').filter(|s| !s.trim().is_empty()) {
                    let (k, v) = kv.split_once('=').ok_or_else(|| format!("`{kv}` is not key=value (or pass a JSON object)"))?;
                    let v = v.trim();
                    base.insert(k.trim().to_string(), serde_json::from_str(v).unwrap_or_else(|_| json!(v)));
                }
            }
            Value::Object(base)
        }
        Kind::ObjOrStr => {
            let text = load(raw, ctx)?;
            if text.trim_start().starts_with('{') {
                parse_json(&text)?
            } else {
                json!(text)
            }
        }
        Kind::Any => {
            let text = if raw == "-" || raw.starts_with('@') { load(raw, ctx)? } else { raw.to_string() };
            serde_json::from_str(text.trim()).unwrap_or_else(|_| json!(text))
        }
    })
}

// ---------------------------------------------------------------- parsing

/// `--name=value` / `--name` / `-o` -> (name, inline value). Other words (`-5`, `-`, `R1`) are not options.
fn split_flag(s: &str) -> Option<(&str, Option<&str>)> {
    if let Some(n) = s.strip_prefix("--") {
        if n.is_empty() {
            return None;
        }
        return Some(match n.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (n, None),
        });
    }
    let b = s.as_bytes();
    if b.len() == 2 && b[0] == b'-' && b[1].is_ascii_alphabetic() {
        return Some((&s[1..], None));
    }
    None
}

/// A global option at `toks[i]`: Some(index of the next word), None when it is not one.
fn global(toks: &[String], i: usize, g: &mut Global) -> Result<Option<usize>, String> {
    let Some((name, inline)) = split_flag(&toks[i]) else { return Ok(None) };
    let mut next = i + 1;
    let mut value = |what: &str| -> Result<String, String> {
        if let Some(v) = inline {
            return Ok(v.to_string());
        }
        let v = toks.get(i + 1).cloned().ok_or_else(|| format!("`{}` needs {what}", toks[i]))?;
        next = i + 2;
        Ok(v)
    };
    match name {
        "port" => {
            let v = value("a port")?;
            g.port = Some(v.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("--port {v} is not a TCP port (1-65535)"))?);
        }
        "headless" => g.headless = inline.map(parse_bool).transpose()?.unwrap_or(true),
        "pretty" => g.pretty = inline.map(parse_bool).transpose()?.unwrap_or(true),
        "scratch" => g.scratch = inline.map(parse_bool).transpose()?.unwrap_or(true),
        "file" => g.file = Some(value("a .bsc file")?),
        "o" | "output" => g.output = Some(value("a file name")?),
        "agent" => g.agent = Some(value("a name")?),
        "help" | "h" => g.help = true,
        _ => return Ok(None),
    }
    Ok(Some(next))
}

/// Only global options (and the listed own ones) in `toks`; returns the own ones and the positional words.
fn simple_opts(cmd: &str, toks: &[String], g: &mut Global, own: &[&str], switches: &[&str]) -> Result<(Map<String, Value>, Vec<String>), String> {
    let mut m = Map::new();
    let mut pos = vec![];
    let mut i = 0;
    while i < toks.len() {
        if let Some(n) = global(toks, i, g)? {
            i = n;
            continue;
        }
        if let Some((name, inline)) = split_flag(&toks[i]) {
            if switches.contains(&name) {
                m.insert(name.into(), json!(inline.map(parse_bool).transpose()?.unwrap_or(true)));
                i += 1;
                continue;
            }
            if own.contains(&name) {
                let v = match inline {
                    Some(v) => v.to_string(),
                    None => toks.get(i + 1).cloned().ok_or_else(|| format!("`{}` needs a value", toks[i]))?,
                };
                i += if inline.is_some() { 1 } else { 2 };
                m.insert(name.into(), json!(v));
                continue;
            }
            let mut known: Vec<String> = own.iter().chain(switches).map(|o| format!("--{o}")).collect();
            known.extend(["--port", "--headless", "--file", "--scratch", "--pretty", "-o", "--agent"].iter().map(|s| s.to_string()));
            return Err(format!("unknown option `{}` for `{cmd}` (known: {})", toks[i], known.join(", ")));
        }
        pos.push(toks[i].clone());
        i += 1;
    }
    Ok((m, pos))
}

/// The words after a tool command -> its arguments object.
pub fn parse_tool_args(tool: &str, toks: &[String], g: &mut Global, ctx: &mut Ctx) -> Result<Value, String> {
    let cmd = command_name(tool);
    let schema = tool_schema(tool).ok_or_else(|| format!("unknown tool `{tool}`"))?;
    let props = schema.pointer("/inputSchema/properties").and_then(|p| p.as_object()).cloned().unwrap_or_default();
    let required: Vec<String> = schema.pointer("/inputSchema/required").and_then(|r| r.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let pos_spec = positionals(tool);
    let find = |name: &str| -> Option<(String, bool)> {
        let n = norm(name);
        if let Some(k) = props.keys().find(|k| norm(k) == n) {
            return Some((k.clone(), false));
        }
        let bare = name.strip_prefix("no-").or_else(|| name.strip_prefix("no_"))?;
        props.keys().find(|k| norm(k) == norm(bare)).map(|k| (k.clone(), true))
    };
    let mut args = Map::new();
    let (mut pos_i, mut only_pos, mut i) = (0usize, false, 0usize);
    while i < toks.len() {
        let t = &toks[i];
        if !only_pos && t == "--" {
            only_pos = true;
            i += 1;
            continue;
        }
        if !only_pos {
            if let Some((name, inline)) = split_flag(t) {
                if let Some(n) = global(toks, i, g)? {
                    i = n;
                    continue;
                }
                let Some((key, negated)) = find(name) else {
                    let mut known: Vec<String> = props.keys().map(|k| format!("--{}", flag_name(k))).collect();
                    known.sort();
                    let list = if known.is_empty() { "it takes no options".to_string() } else { format!("options: {}", known.join(", ")) };
                    return Err(format!("unknown option `{t}` for `{cmd}` ({list}). `bspice app {cmd} --help` lists them"));
                };
                let kind = kind_of(&props[&key]);
                let flag = format!("--{}", flag_name(&key));
                if kind == Kind::Bool {
                    let v = match inline {
                        Some(x) => parse_bool(x).map_err(|e| format!("{flag}: {e}"))? != negated,
                        None => !negated,
                    };
                    args.insert(key, json!(v));
                    i += 1;
                    continue;
                }
                if negated {
                    return Err(format!("`{t}`: only switches take a no- form"));
                }
                let raw = match inline {
                    Some(x) => x.to_string(),
                    None => {
                        i += 1;
                        toks.get(i).cloned().ok_or_else(|| format!("`{t}` needs a value {}", hint(&kind)))?
                    }
                };
                let prev = args.remove(&key);
                let v = convert(&kind, &raw, prev, ctx).map_err(|e| format!("{flag}: {e}"))?;
                args.insert(key, v);
                i += 1;
                continue;
            }
        }
        let Some(key) = pos_spec.get(pos_i).map(|k| k.to_string()) else {
            let what = if pos_spec.is_empty() { "no words without an option".to_string() } else { format!("at most {} word(s) without an option ({})", pos_spec.len(), pos_spec.join(", ")) };
            return Err(format!("`{cmd}` takes {what}. Got `{t}`"));
        };
        let kind = kind_of(&props[&key]);
        let prev = args.remove(&key);
        let v = convert(&kind, t, prev, ctx).map_err(|e| format!("<{key}>: {e}"))?;
        args.insert(key, v);
        if !matches!(kind, Kind::Strings | Kind::Points) {
            pos_i += 1;
        }
        i += 1;
    }
    if !g.help {
        for r in &required {
            if !args.contains_key(r) {
                let as_pos = if pos_spec.contains(&r.as_str()) { format!(" (or as the word <{r}>)") } else { String::new() };
                return Err(format!("`{cmd}` needs --{}{as_pos}. `bspice app {cmd} --help` shows the usage", flag_name(r)));
            }
        }
    }
    Ok(Value::Object(args))
}

/// The whole `bspice app` argument list -> the command.
pub fn parse(argv: &[String], g: &mut Global, ctx: &mut Ctx) -> Result<Cmd, String> {
    let mut i = 0;
    while i < argv.len() && split_flag(&argv[i]).is_some() {
        match global(argv, i, g)? {
            Some(n) => i = n,
            None => return Err(format!("unknown option `{}` before the command. Options of a command go after its name", argv[i])),
        }
    }
    let Some(cmd) = argv.get(i).cloned() else {
        return Ok(if g.help { Cmd::Help(String::new()) } else { Cmd::Overview });
    };
    let rest = &argv[i + 1..];
    let wants_help = rest.iter().take_while(|t| *t != "--").any(|t| t == "--help" || t == "-h");
    match cmd.as_str() {
        "help" => Ok(Cmd::Help(rest.first().cloned().unwrap_or_default())),
        "status" | "tools" => {
            let (_, pos) = simple_opts(&cmd, rest, g, &[], &[])?;
            if let Some(p) = pos.first() {
                return Err(format!("`{cmd}` takes no words. Got `{p}`"));
            }
            Ok(if g.help { Cmd::Help(cmd) } else if cmd == "status" { Cmd::Status } else { Cmd::Tools })
        }
        "watch" => {
            let (m, pos) = simple_opts(&cmd, rest, g, &["interval", "count", "seconds"], &[])?;
            if let Some(p) = pos.first() {
                return Err(format!("`watch` takes no words. Got `{p}`"));
            }
            if g.help {
                return Ok(Cmd::Help(cmd));
            }
            let num = |k: &str| -> Result<Option<f64>, String> {
                m.get(k).and_then(|v| v.as_str()).map(|s| bs_engine::params::parse_value(s).filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| format!("--{k} {s} is not a positive number"))).transpose()
            };
            let interval = Duration::from_secs_f64(num("interval")?.unwrap_or(0.25));
            let count = num("count")?.map(|c| c as usize);
            Ok(Cmd::Watch { interval, count, seconds: num("seconds")? })
        }
        "batch" => {
            let (m, pos) = simple_opts(&cmd, rest, g, &[], &["keep-going"])?;
            if g.help {
                return Ok(Cmd::Help(cmd));
            }
            if pos.len() > 1 {
                return Err(format!("`batch` takes one file (or - for stdin). Got {}", pos.join(" ")));
            }
            Ok(Cmd::Batch { src: pos.first().cloned().unwrap_or_else(|| "-".into()), keep_going: m.get("keep-going").and_then(|v| v.as_bool()).unwrap_or(false) })
        }
        "call" => {
            if wants_help {
                g.help = true;
                return Ok(Cmd::Help(cmd));
            }
            let (m, pos) = simple_opts(&cmd, rest, g, &["json"], &[])?;
            let Some(name) = pos.first() else { return Err("`call` needs a tool name: bspice app call <tool> --json '{...}'".into()) };
            if pos.len() > 1 {
                return Err(format!("`call` takes one tool name. Got {}", pos.join(" ")));
            }
            let tool = resolve(name).ok_or_else(|| format!("unknown tool `{name}`. `bspice app tools` lists them"))?;
            let args = match m.get("json").and_then(|v| v.as_str()) {
                None => json!({}),
                Some(raw) => {
                    let v = parse_json(&load(raw, ctx)?).map_err(|e| format!("--json: {e}"))?;
                    if !v.is_object() {
                        return Err("--json must be a JSON object of the tool's arguments".into());
                    }
                    v
                }
            };
            Ok(Cmd::Tool { tool, args })
        }
        other => {
            let Some(tool) = resolve(other) else {
                return Err(format!("unknown command `{other}`. `bspice app help` lists the commands"));
            };
            if wants_help {
                g.help = true;
                return Ok(Cmd::Help(other.to_string()));
            }
            let args = parse_tool_args(&tool, rest, g, ctx)?;
            if g.help {
                return Ok(Cmd::Help(other.to_string()));
            }
            Ok(Cmd::Tool { tool, args })
        }
    }
}

/// Split a batch line into words: whitespace separates, '...' is literal, "..." takes \" and \\.
pub fn split_words(line: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut in_word, mut q) = (vec![], String::new(), false, None::<char>);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match q {
            Some('\'') if c == '\'' => q = None,
            Some('"') if c == '"' => q = None,
            Some('"') if c == '\\' && matches!(chars.peek(), Some('"') | Some('\\')) => cur.push(chars.next().unwrap()),
            Some(_) => cur.push(c),
            None if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            None if c == '\'' || c == '"' => {
                q = Some(c);
                in_word = true;
            }
            None => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if q.is_some() {
        return Err("a quote is not closed".into());
    }
    if in_word {
        out.push(cur);
    }
    Ok(out)
}

// ---------------------------------------------------------------- help

const GLOBAL_HELP: &str = "Global options (before or after the command):
  --port <n>        control-API port (default BSPICE_PORT, else 47800)
  --headless        work on files only, never the window (as BSPICE_HEADLESS=1)
  --file <f.bsc>    open this circuit headless first (implies --headless), edits are saved to it
  --scratch         a headless quick run only you read: no drawing check (the window is always checked)
  --pretty          indented JSON
  -o, --output <f>  write the result to a file (screenshot: the PNG) and print {written, bytes}
  --agent <name>    the name the window shows for this caller (default BSPICE_AGENT_NAME, else cli)";

const EXIT_HELP: &str = "Exit codes: 0 ok, 1 the tool failed, 2 bad arguments, 3 the window is needed but cannot be reached,
4 an edit refused because BetterSPICE runs but its window cannot be reached. Results are JSON on stdout, errors on stderr.";

fn first_sentence(s: &str) -> String {
    let end = s.find(". ").map(|i| i + 1).unwrap_or(s.len());
    s[..end].to_string()
}

/// `bspice app <command> --help`, from the tool's schema.
pub fn command_help(tool: &str) -> String {
    let t = tool_schema(tool).unwrap_or(Value::Null);
    let cmd = command_name(tool);
    let props = t.pointer("/inputSchema/properties").and_then(|p| p.as_object()).cloned().unwrap_or_default();
    let required: Vec<&str> = t.pointer("/inputSchema/required").and_then(|r| r.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    let mut usage = format!("bspice app {cmd}");
    for p in positionals(tool) {
        let k = kind_of(&props[*p]);
        let dots = if matches!(k, Kind::Strings | Kind::Points) { "..." } else { "" };
        usage.push_str(&if required.contains(p) { format!(" <{p}>{dots}") } else { format!(" [<{p}>{dots}]") });
    }
    if !props.is_empty() {
        usage.push_str(" [options]");
    }
    let mut s = format!("{usage}\n\n{}\n", t["description"].as_str().unwrap_or(""));
    if !props.is_empty() {
        s.push_str("\nOptions:\n");
        let rows: Vec<(String, String)> = props
            .iter()
            .map(|(k, v)| {
                let kind = kind_of(v);
                let mut left = format!("  --{}", flag_name(k));
                let h = hint(&kind);
                if !h.is_empty() {
                    left.push(' ');
                    left.push_str(&h);
                }
                let mut notes = vec![];
                if required.contains(&k.as_str()) {
                    notes.push("required".to_string());
                }
                if let Some(n) = positionals(tool).iter().position(|p| p == k) {
                    notes.push(format!("also word {}", n + 1));
                }
                if kind == Kind::Bool {
                    notes.push(format!("--no-{} for false", flag_name(k)));
                }
                if matches!(kind, Kind::Strings | Kind::Points | Kind::Objects) {
                    notes.push("repeatable".into());
                }
                let mut right = v.get("description").and_then(|d| d.as_str()).map(String::from).unwrap_or_default();
                if !notes.is_empty() {
                    right = if right.is_empty() { format!("({})", notes.join(", ")) } else { format!("{right} ({})", notes.join(", ")) };
                }
                (left, right)
            })
            .collect();
        let w = rows.iter().map(|r| r.0.len()).max().unwrap_or(0) + 2;
        for (l, r) in rows {
            if r.is_empty() {
                s.push_str(&format!("{l}\n"));
            } else {
                s.push_str(&format!("{l:w$}{r}\n"));
            }
        }
    }
    s.push_str(&format!("\nThe arguments are those of the MCP tool `{tool}`. `bspice app call {tool} --json '{{...}}'` takes them as one JSON object.\n\n{GLOBAL_HELP}\n\n{EXIT_HELP}"));
    s
}

fn builtin_help(cmd: &str) -> Option<String> {
    let body = match cmd {
        "status" => "bspice app status\n\nWhether the BetterSPICE window is reachable on the control-API port, the mode tools would run in (app or\nheadless), the app's name and version, and the open circuit (name, path, parts, wires). Exit 3 when the app\nruns but cannot be used (the reason is in `problem`).",
        "tools" => "bspice app tools\n\nEvery tool with its command and its argument schema (the MCP tools/list), as JSON. --pretty prints a table.",
        "call" => "bspice app call <tool> [--json <json|@file|->]\n\nCall any tool by its MCP name (or command name) with its arguments as one JSON object (default {}).",
        "watch" => "bspice app watch [--interval 0.25] [--count N] [--seconds S]\n\nStream what happens in the window (get_events: circuit.changed, selection.changed, view.changed, sim.state,\nsim.diags, file.changed) as JSON lines until --count events or --seconds have passed, or the window goes away\n(exit 3). Needs the window.",
        "batch" => "bspice app batch [<file>|-] [--keep-going]\n\nRun several commands in one connection, one per line: a command line as typed after `bspice app` (quotes as in\na shell), or a JSON object {\"tool\": \"add_part\", \"args\": {...}}. Blank lines and lines starting with # are skipped.\nEach line prints one JSON line {line, ok, result | error, exit}. Headless state carries from line to line, so\n`open-circuit x.bsc` then `add-part res --at 0,0` edits x.bsc. Stops at the first failure unless --keep-going.\nThe exit code is that of the first failure.",
        _ => return None,
    };
    Some(format!("{body}\n\n{GLOBAL_HELP}\n\n{EXIT_HELP}"))
}

/// `bspice app help`: every command.
pub fn overview() -> String {
    let mut s = String::from("bspice app: drive the running BetterSPICE window from the command line (or work on .bsc files headless)\n\nUSAGE\n  bspice app <command> [words] [options]\n  bspice app <command> --help\n\nCommands:\n");
    let mut rows: Vec<(String, String)> = vec![
        ("status".into(), "Whether the window is reachable, with mode, app version and open circuit.".into()),
        ("tools".into(), "Every tool with its argument schema (JSON).".into()),
        ("call <tool> --json {...}".into(), "Call any tool with JSON arguments.".into()),
        ("watch".into(), "Stream the window's events as JSON lines.".into()),
        ("batch [<file>|-]".into(), "Run several commands in one connection.".into()),
    ];
    for (cmd, tool) in commands() {
        let t = tool_schema(&tool).unwrap_or(Value::Null);
        rows.push((cmd, first_sentence(t["description"].as_str().unwrap_or(""))));
    }
    let w = rows.iter().map(|r| r.0.len()).max().unwrap_or(0) + 2;
    for (l, r) in rows {
        s.push_str(&format!("  {l:w$}{r}\n"));
    }
    s.push_str(&format!("\nEvery tool command takes its MCP tool's arguments as --flags (camelCase as kebab-case: --max-step), points as\n--at x,y, lists by repeating the flag or as words, objects as JSON, @file or - (stdin).\n\n{GLOBAL_HELP}\n\n{EXIT_HELP}\n\nWith the window reachable every command runs there and the user sees it (\"mode\": \"app\"). With nothing on the\nport it runs headless on files (\"mode\": \"headless\"). If BetterSPICE runs but cannot be reached (a stale token,\nno window on the relay), edits are refused with the reason (exit 4) instead of going to a file nobody sees.

Drawing for the user: everything the user sees (the window, a file saved or opened for them) is drawn with
library symbols, real parts, wires between neighbouring parts (net labels only for long runs, buses and rails),
no shorts, no wire through a part, no dangling ends or open pins. Each drawing command is checked and refused
(exit 1) with the parts, points and fix; --justify \"<why>\" lets it through when it must be drawn that way.
`bspice app check-drawing <f.bsc>` runs the same check. --scratch skips it for headless runs nobody sees."));
    s
}

// ---------------------------------------------------------------- running

/// Exit code of a tool error.
pub fn exit_for(code: i64) -> u8 {
    match code {
        mcp::E_REFUSED => EXIT_REFUSED,
        mcp::E_APP_ONLY | hub::E_NO_UI | hub::E_TIMEOUT => EXIT_UNREACHABLE,
        hub::E_PARAMS => EXIT_USAGE,
        _ => EXIT_TOOL,
    }
}

fn session(g: &Global) -> Session {
    let port = g.port.unwrap_or_else(mcp::env_port);
    let agent = g.agent.clone().or_else(|| std::env::var("BSPICE_AGENT_NAME").ok()).map(|a| hub::sanitize_agent(&a)).unwrap_or_else(|| "cli".into());
    let mut s = Session::new(agent, port);
    s.set_name("bspice app");
    s.set_headless(g.headless || g.file.is_some());
    s.set_scratch(g.scratch);
    s
}

fn json_text(v: &Value, pretty: bool) -> String {
    if pretty {
        serde_json::to_string_pretty(v).unwrap_or_default()
    } else {
        serde_json::to_string(v).unwrap_or_default()
    }
}

/// Print one line on stdout; false when the reader went away.
fn out_line(s: &str) -> bool {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{s}").and_then(|_| o.flush()).is_ok()
}

fn err_out(cmd: &str, e: &RpcError) {
    let e = &mcp::clip_error(e);
    eprintln!("bspice app {cmd}: {}", e.message);
    eprintln!("{}", json!({"error": e.to_value(), "exit": exit_for(e.code)}));
}

/// Run one tool and shape its result for output (`-o`: the file is written, the result says so).
fn run_tool(s: &mut Session, tool: &str, args: &Value, output: Option<&str>) -> Result<Value, RpcError> {
    // RV3-2: `-o` naming the open circuit file wrote the result JSON over the circuit (exit 0, "written"). Refused
    // before the tool runs, as the plain commands refuse it (HO6, docs/AGENT_API.md)
    if let (Some(o), Some(c)) = (output, s.headless_mut().path.clone()) {
        if crate::fsx::same_file(Path::new(o), &c) {
            return Err(RpcError {
                code: -32010,
                message: format!("The output {o} is the circuit file itself, so nothing was run or written (it would replace the circuit). Choose another output file name."),
                data: Some(json!({"diags": [crate::diag::DiagJson::error("E_FILE", format!("The output {o} is the circuit file itself, so nothing was run or written."), "Choose another output file name.")]})),
            });
        }
    }
    let (v, mode) = s.call_tool(tool, args)?;
    if mode == "headless" {
        if let Some(p) = s.app_problem() {
            eprintln!("bspice app: Note: this ran headless on files, NOT in the BetterSPICE window: {p}.");
        }
    }
    let v = mcp::tag_mode(&v, mode);
    let Some(path) = output else { return Ok(v) };
    let bytes = if tool == "screenshot" {
        mcp::screenshot_png(&v).ok_or_else(|| RpcError::new(-32010, "The screenshot result holds no PNG."))?
    } else {
        (serde_json::to_string_pretty(&v).unwrap_or_default() + "\n").into_bytes()
    };
    std::fs::write(path, &bytes).map_err(|e| RpcError::new(-32010, format!("Cannot write {path}: {e}. Check the folder exists and is writable.")))?;
    let mut r = json!({"written": path, "bytes": bytes.len(), "mode": mode});
    if let Some(src) = v.get("source") {
        r["source"] = src.clone();
    }
    Ok(r)
}

/// D02: several `bspice app --file f ...` runs at once on the same file. Each one reads the file, changes it and writes
/// it back: without a lock the last writer won, and edits that had been reported saved were gone. The lock is a file in
/// the temp folder named after the circuit's full path, held from the open to the save (released when dropped).
pub struct FileLock(#[allow(dead_code)] std::fs::File);

/// Tools that only read the circuit and may run long: they do not wait for an edit of the same file to finish.
const NO_LOCK: &[&str] = &["simulate", "run_analysis", "tolerance", "fmea", "temp_sweep", "get_report", "verify_circuit", "get_derating", "export_faust"];

/// The lock file of a circuit path (one per file, whatever way the path is written).
fn lock_path(file: &str) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let p = Path::new(file);
    let full = std::fs::canonicalize(p).unwrap_or_else(|_| std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf()));
    let mut key = full.to_string_lossy().to_string();
    if cfg!(windows) {
        key = key.to_lowercase();
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    let dir = std::env::temp_dir().join("bspice-locks");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("{:016x}.lock", h.finish())))
}

/// Take the edit lock of `file`, waiting up to `wait` for another run to finish with it. None when no lock file can be
/// made (a temp folder that takes no files): the edit then goes ahead as before.
pub fn lock_file(file: &str, wait: Duration) -> Result<Option<FileLock>, RpcError> {
    let Some(lp) = lock_path(file) else { return Ok(None) };
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lp) else { return Ok(None) };
    let t0 = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(Some(FileLock(f))),
            Err(std::fs::TryLockError::WouldBlock) if t0.elapsed() < wait => std::thread::sleep(Duration::from_millis(15)),
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(RpcError::new(
                    -32010,
                    format!("Another bspice run is still editing {file} (waited {} s). Try again when it has finished.", wait.as_secs()),
                ))
            }
            Err(std::fs::TryLockError::Error(_)) => return Ok(None),
        }
    }
}

/// The lock a command takes: an edit (or a batch, which may hold edits) of a `--file` circuit.
fn lock_for(g: &Global, tool: Option<&str>) -> Result<Option<FileLock>, RpcError> {
    let Some(f) = &g.file else { return Ok(None) };
    if tool.is_some_and(|t| NO_LOCK.contains(&t) || mcp::READ_ONLY.contains(&t)) {
        return Ok(None);
    }
    lock_file(f, Duration::from_secs(120))
}

fn open_file(s: &mut Session, g: &Global) -> Result<(), RpcError> {
    if let Some(f) = &g.file {
        s.headless_mut().call("open_circuit", &json!({ "path": f }))?;
    }
    Ok(())
}

fn tools_list() -> Value {
    Value::Array(
        mcp::tools()
            .into_iter()
            .map(|mut t| {
                let name = t["name"].as_str().unwrap_or("").to_string();
                t["command"] = json!(command_name(&name));
                t["positional"] = json!(positionals(&name));
                t["appOnly"] = json!(mcp::APP_ONLY.contains(&name.as_str()));
                t["readOnly"] = json!(mcp::READ_ONLY.contains(&name.as_str()));
                t
            })
            .collect(),
    )
}

fn usage_err(msg: &str) -> ExitCode {
    eprintln!("bspice app: {msg}");
    eprintln!("{}", json!({"error": {"code": hub::E_PARAMS, "message": msg}, "exit": EXIT_USAGE}));
    ExitCode::from(EXIT_USAGE)
}

/// `bspice app <argv...>`.
pub fn run(argv: &[String]) -> ExitCode {
    let mut g = Global::default();
    let mut ctx = Ctx::default();
    let cmd = match parse(argv, &mut g, &mut ctx) {
        Ok(c) => c,
        Err(m) => return usage_err(&m),
    };
    match cmd {
        Cmd::Overview => {
            println!("{}", overview());
            ExitCode::from(EXIT_USAGE)
        }
        Cmd::Help(c) => {
            let text = if c.is_empty() || c == "help" { Some(overview()) } else { builtin_help(&c).or_else(|| resolve(&c).map(|t| command_help(&t))) };
            match text {
                Some(t) => {
                    println!("{t}");
                    ExitCode::SUCCESS
                }
                None => usage_err(&format!("unknown command `{c}`. `bspice app help` lists the commands")),
            }
        }
        Cmd::Tools => {
            let list = tools_list();
            if g.pretty {
                let mut s = String::new();
                for t in list.as_array().unwrap() {
                    let props: Vec<String> = t.pointer("/inputSchema/properties").and_then(|p| p.as_object()).map(|o| o.keys().map(|k| format!("--{}", flag_name(k))).collect()).unwrap_or_default();
                    s.push_str(&format!("{:<18} {:<18} {}\n", t["command"].as_str().unwrap_or(""), t["name"].as_str().unwrap_or(""), props.join(" ")));
                }
                print!("{s}");
            } else {
                out_line(&json_text(&list, false));
            }
            ExitCode::SUCCESS
        }
        Cmd::Status => {
            let mut s = session(&g);
            if let Err(e) = open_file(&mut s, &g) {
                err_out("status", &e);
                return ExitCode::from(exit_for(e.code));
            }
            let v = s.status();
            out_line(&json_text(&v, g.pretty));
            ExitCode::from(if v.get("problem").is_some() { EXIT_UNREACHABLE } else { EXIT_OK })
        }
        Cmd::Tool { tool, args } => {
            // held until the command has saved its edit (the end of this arm)
            let _lock = match lock_for(&g, Some(&tool)) {
                Ok(l) => l,
                Err(e) => {
                    err_out(&command_name(&tool), &e);
                    return ExitCode::from(exit_for(e.code));
                }
            };
            let mut s = session(&g);
            if let Err(e) = open_file(&mut s, &g) {
                err_out(&command_name(&tool), &e);
                return ExitCode::from(exit_for(e.code));
            }
            match run_tool(&mut s, &tool, &args, g.output.as_deref()) {
                Ok(v) => {
                    out_line(&json_text(&v, g.pretty));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    err_out(&command_name(&tool), &e);
                    ExitCode::from(exit_for(e.code))
                }
            }
        }
        Cmd::Watch { interval, count, seconds } => ExitCode::from(watch(&mut session(&g), interval, count, seconds)),
        Cmd::Batch { src, keep_going } => {
            let read = if src == "-" { load(&src, &mut ctx) } else { crate::fsx::read_text(Path::new(&src)) };
            let text = match read {
                Ok(t) => t,
                Err(e) => return usage_err(&format!("batch: {e}")),
            };
            let _lock = match lock_for(&g, None) {
                Ok(l) => l,
                Err(e) => {
                    err_out("batch", &e);
                    return ExitCode::from(exit_for(e.code));
                }
            };
            let mut s = session(&g);
            if let Err(e) = open_file(&mut s, &g) {
                err_out("batch", &e);
                return ExitCode::from(exit_for(e.code));
            }
            ExitCode::from(batch(&mut s, &text, keep_going, src == "-"))
        }
    }
}

/// `watch`: get_events as JSON lines. Returns the exit code.
pub fn watch(s: &mut Session, interval: Duration, count: Option<usize>, seconds: Option<f64>) -> u8 {
    let t0 = Instant::now();
    let mut n = 0usize;
    loop {
        match s.call_tool("get_events", &json!({})) {
            Ok((v, "app")) => {
                for ev in v["events"].as_array().into_iter().flatten() {
                    if !out_line(&ev.to_string()) {
                        return EXIT_OK;
                    }
                    n += 1;
                    if count.is_some_and(|c| n >= c) {
                        return EXIT_OK;
                    }
                }
            }
            Ok(_) => {
                let why = s.app_problem().map(String::from).unwrap_or_else(|| format!("nothing answers on 127.0.0.1:{} (or the run is headless)", s.port()));
                err_out("watch", &RpcError::new(mcp::E_APP_ONLY, format!("watch needs the BetterSPICE window: {why}.")));
                return EXIT_UNREACHABLE;
            }
            // an app that runs but cannot be reached refuses get_events: for watch that is "the window is unreachable"
            Err(e) => {
                err_out("watch", &e);
                return if e.code == mcp::E_REFUSED { EXIT_UNREACHABLE } else { exit_for(e.code) };
            }
        }
        if seconds.is_some_and(|sec| t0.elapsed().as_secs_f64() >= sec) {
            return EXIT_OK;
        }
        std::thread::sleep(interval);
    }
}

/// One batch line -> (tool, args, output file) or a usage error.
fn batch_line(line: &str, stdin_taken: bool) -> Result<Option<(String, Value, Option<String>, bool)>, String> {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') {
        return Ok(None);
    }
    if t.starts_with('{') {
        let v = parse_json(t)?;
        let name = v.get("tool").or(v.get("command")).and_then(|x| x.as_str()).ok_or("a JSON line needs \"tool\"")?;
        let tool = resolve(name).ok_or_else(|| format!("unknown tool `{name}`"))?;
        let args = v.get("args").or(v.get("arguments")).cloned().unwrap_or(json!({}));
        if !args.is_object() {
            return Err("\"args\" must be an object".into());
        }
        return Ok(Some((tool, args, v.get("output").and_then(|o| o.as_str()).map(String::from), false)));
    }
    let words = split_words(t)?;
    let mut g = Global::default();
    let mut ctx = Ctx { stdin_used: stdin_taken, stdin_text: None };
    match parse(&words, &mut g, &mut ctx)? {
        Cmd::Tool { tool, args } => {
            if g.port.is_some() || g.headless || g.file.is_some() || g.agent.is_some() {
                return Err("--port, --headless, --file and --agent go on the `batch` command itself, not on its lines".into());
            }
            Ok(Some((tool, args, g.output, false)))
        }
        Cmd::Status => Ok(Some(("status".into(), json!({}), g.output, true))),
        _ => Err("a batch line is a tool command or status (no help, tools, watch or batch)".into()),
    }
}

/// `batch`: run each line in one session. Returns the exit code.
pub fn batch(s: &mut Session, text: &str, keep_going: bool, stdin_taken: bool) -> u8 {
    let mut first_fail = EXIT_OK;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let r = match batch_line(line, stdin_taken) {
            Ok(None) => continue,
            Ok(Some((_, _, _, true))) => Ok(s.status()),
            Ok(Some((tool, args, output, false))) => run_tool(s, &tool, &args, output.as_deref()),
            Err(m) => Err(RpcError::new(hub::E_PARAMS, m)),
        };
        let (row, code) = match r {
            Ok(v) => (json!({"line": n, "ok": true, "result": v}), EXIT_OK),
            Err(e) => {
                let c = exit_for(e.code);
                eprintln!("bspice app batch: line {n}: {}", e.message);
                (json!({"line": n, "ok": false, "exit": c, "error": e.to_value()}), c)
            }
        };
        if !out_line(&row.to_string()) {
            return first_fail;
        }
        if code != EXIT_OK {
            if first_fail == EXIT_OK {
                first_fail = code;
            }
            if !keep_going {
                break;
            }
        }
    }
    first_fail
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn p(v: &[&str]) -> Result<(Cmd, Global), String> {
        let mut g = Global::default();
        let mut ctx = Ctx::default();
        parse(&w(v), &mut g, &mut ctx).map(|c| (c, g))
    }

    fn args(v: &[&str]) -> Value {
        match p(v).unwrap_or_else(|e| panic!("{v:?}: {e}")).0 {
            Cmd::Tool { args, .. } => args,
            c => panic!("{v:?}: {c:?}"),
        }
    }

    #[test]
    fn every_tool_has_a_command_and_back() {
        let tools = mcp::tools();
        assert_eq!(commands().len(), tools.len());
        for t in &tools {
            let name = t["name"].as_str().unwrap();
            assert_eq!(resolve(&command_name(name)).as_deref(), Some(name));
            assert_eq!(resolve(name).as_deref(), Some(name));
            let h = command_help(name);
            for k in t["inputSchema"]["properties"].as_object().unwrap().keys() {
                assert!(h.contains(&format!("--{}", flag_name(k))), "{name} help lacks --{}", flag_name(k));
            }
            // each positional is a parameter of the tool
            for p in positionals(name) {
                assert!(t["inputSchema"]["properties"].get(*p).is_some(), "{name}: positional {p} is no parameter");
            }
            assert!(overview().contains(&format!("  {}", command_name(name))), "{name} not in the overview");
        }
    }

    #[test]
    fn no_tool_parameter_is_shadowed_by_a_global_option() {
        for t in mcp::tools() {
            for k in t["inputSchema"]["properties"].as_object().unwrap().keys() {
                assert!(!GLOBAL_NAMES.iter().any(|g| norm(g) == norm(k) || norm(g) == norm(&flag_name(k))), "{}: --{k} is a global option", t["name"]);
            }
        }
        // builtin commands are no tool names
        for b in ["status", "tools", "call", "watch", "batch", "help"] {
            assert!(resolve(b).is_none(), "{b}");
        }
    }

    #[test]
    fn flags_and_words_become_the_tools_arguments() {
        assert_eq!(args(&["add-part", "res", "--at", "3,-4", "--rot", "1", "--p", "r=1k,tol=0.01", "--mirror"]), json!({"type": "res", "at": [3, -4], "rot": 1, "p": {"r": "1k", "tol": 0.01}, "mirror": true}));
        assert_eq!(args(&["add_part", "--type=cap", "--p", "{\"c\": 1e-6}", "--no-mirror"]), json!({"type": "cap", "p": {"c": 1e-6}, "mirror": false}));
        assert_eq!(args(&["add-wire", "--a", "0,0", "--b", "[4, 0]", "--via", "hv", "--avoid=false"]), json!({"a": [0, 0], "b": [4, 0], "via": "hv", "avoid": false}));
        assert_eq!(args(&["set-param", "R1", "r", "4.7k"]), json!({"id": "R1", "key": "r", "value": "4.7k"}));
        assert_eq!(args(&["set-param", "R1", "r", "1000"]), json!({"id": "R1", "key": "r", "value": 1000}));
        // wire ids hold commas: never split
        assert_eq!(args(&["delete", "R1", "w:0,0,4,0"]), json!({"ids": ["R1", "w:0,0,4,0"]}));
        assert_eq!(args(&["move", "--ids", "R1", "--ids", "C1", "--dx", "-2", "--dy", "3"]), json!({"ids": ["R1", "C1"], "dx": -2, "dy": 3}));
        assert_eq!(args(&["view-focus", "--points", "1,2;3,4", "--points", "5,6"]), json!({"points": [[1, 2], [3, 4], [5, 6]]}));
        assert_eq!(args(&["view-set", "--zoom", "1.5", "--center", "10,20"]), json!({"zoom": 1.5, "center": [10, 20]}));
        assert_eq!(args(&["simulate", "tran", "--stop", "10m", "--max-step", "1u"]), json!({"analysis": "tran", "stop": "10m", "maxStep": "1u"}));
        assert_eq!(args(&["run-analysis", "ac", "--f-start", "10", "--fStop", "1meg", "--pts-per-dec", "20"]), json!({"analysis": "ac", "fStart": 10, "fStop": "1meg", "ptsPerDec": 20}));
        assert_eq!(args(&["get-measurements", "V(N@13,36)", "I(R1)"]), json!({"names": ["V(N@13,36)", "I(R1)"]}));
        assert_eq!(args(&["get-waveform", "V(OUT)", "--max-points", "50", "--from", "1m"]), json!({"name": "V(OUT)", "maxPoints": 50, "from": 1e-3}));
        assert_eq!(args(&["apply", "--ops", "[{\"op\":\"del\",\"ids\":[\"R1\"]}]", "--ops", "{\"op\":\"rotate\",\"ids\":[\"C1\"]}"]), json!({"ops": [{"op": "del", "ids": ["R1"]}, {"op": "rotate", "ids": ["C1"]}]}));
        assert_eq!(args(&["open-circuit", "--json", "{\"bsc\":1}", "--new-tab"]), json!({"json": {"bsc": 1}, "newTab": true}));
        assert_eq!(args(&["annotate", "check this", "--at", "1,1"]), json!({"text": "check this", "at": [1, 1]}));
        assert_eq!(args(&["call", "set_mode", "--json", "{\"mode\":\"split\"}"]), json!({"mode": "split"}));
        assert_eq!(args(&["pause"]), json!({}));
        // `--` ends the options: a word that looks like one
        assert_eq!(args(&["annotate", "--at", "0,0", "--", "--not-an-option"]), json!({"at": [0, 0], "text": "--not-an-option"}));
    }

    #[test]
    fn stdin_and_files_feed_objects() {
        let mut g = Global::default();
        let mut ctx = Ctx { stdin_text: Some("\u{feff}[{\"op\":\"del\",\"ids\":[\"R1\"]}]".into()), ..Default::default() };
        let a = parse_tool_args("apply", &w(&["--ops", "-"]), &mut g, &mut ctx).unwrap();
        assert_eq!(a, json!({"ops": [{"op": "del", "ids": ["R1"]}]}));
        let e = parse_tool_args("create_symbol", &w(&["--symbol", "-"]), &mut g, &mut ctx).unwrap_err();
        assert!(e.contains("only once"), "{e}");
        let f = std::env::temp_dir().join(format!("bs-app-args-{}.json", std::process::id()));
        std::fs::write(&f, "{\"id\": \"x\", \"pins\": []}").unwrap();
        let a = parse_tool_args("create_symbol", &w(&["--symbol", &format!("@{}", f.display())]), &mut g, &mut Ctx::default()).unwrap();
        assert_eq!(a["symbol"]["id"], "x");
        let _ = std::fs::remove_file(&f);
        let e = parse_tool_args("create_symbol", &w(&["--symbol", "@no/such/file.json"]), &mut g, &mut Ctx::default()).unwrap_err();
        assert!(e.contains("does not exist"), "{e}");
    }

    #[test]
    fn bad_arguments_name_the_flag_and_the_fix() {
        let e = |v: &[&str]| p(v).unwrap_err();
        assert!(e(&["add-part"]).contains("needs --type (or as the word <type>)"));
        assert!(e(&["add-part", "res", "--att", "1,2"]).contains("unknown option `--att`"));
        assert!(e(&["add-part", "res", "--at", "1"]).contains("--at: `1` is not a grid point"));
        assert!(e(&["add-part", "res", "--rot", "x"]).contains("--rot: `x` is not a whole number"));
        assert!(e(&["add-part", "res", "--at"]).contains("needs a value"));
        assert!(e(&["set-mode", "sideways"]).contains("not one of schematic, analysis, split"));
        assert!(e(&["view-set", "--zoom", "inf"]).contains("not a finite number"));
        assert!(e(&["pause", "now"]).contains("takes no words"));
        assert!(e(&["set-param", "R1", "r", "1", "extra"]).contains("at most 3 word(s)"));
        assert!(e(&["apply", "--ops", "[nope"]).contains("not valid JSON"));
        assert!(e(&["add-part", "res", "--p", "r"]).contains("not key=value"));
        assert!(e(&["add-part", "res", "--no-at"]).contains("only switches"));
        assert!(e(&["nope"]).contains("unknown command `nope`"));
        assert!(e(&["call"]).contains("needs a tool name"));
        assert!(e(&["call", "nope"]).contains("unknown tool"));
        assert!(e(&["call", "pause", "--json", "[1]"]).contains("JSON object"));
        assert!(e(&["--port", "99999", "status"]).contains("not a TCP port"));
        assert!(e(&["--bogus", "status"]).contains("before the command"));
        assert!(e(&["status", "--x"]).contains("unknown option `--x` for `status`"));
        assert!(e(&["watch", "--count", "0"]).contains("not a positive number"));
        assert!(e(&["batch", "a", "b"]).contains("one file"));
    }

    #[test]
    fn global_options_go_anywhere() {
        let (c, g) = p(&["--port", "5000", "get-circuit", "--pretty", "-o", "x.json", "--headless", "--agent", "bot"]).unwrap();
        assert_eq!(c, Cmd::Tool { tool: "get_circuit".into(), args: json!({}) });
        assert_eq!(g, Global { port: Some(5000), headless: true, pretty: true, output: Some("x.json".into()), agent: Some("bot".into()), ..Default::default() });
        let (_, g) = p(&["status", "--file", "a.bsc", "--port=7"]).unwrap();
        assert_eq!((g.file.as_deref(), g.port), (Some("a.bsc"), Some(7)));
        assert_eq!(p(&[]).unwrap().0, Cmd::Overview);
        assert_eq!(p(&["--help"]).unwrap().0, Cmd::Help(String::new()));
        assert_eq!(p(&["add-part", "--help"]).unwrap().0, Cmd::Help("add-part".into()));
        assert_eq!(p(&["help", "watch"]).unwrap().0, Cmd::Help("watch".into()));
        assert_eq!(p(&["watch", "--count", "3", "--interval", "0.5"]).unwrap().0, Cmd::Watch { interval: Duration::from_millis(500), count: Some(3), seconds: None });
        assert_eq!(p(&["batch", "--keep-going"]).unwrap().0, Cmd::Batch { src: "-".into(), keep_going: true });
    }

    #[test]
    fn batch_lines_split_like_a_shell() {
        assert_eq!(split_words(r#"annotate "a \"b\" c" --at 1,2"#).unwrap(), w(&["annotate", "a \"b\" c", "--at", "1,2"]));
        assert_eq!(split_words(r"open-circuit 'C:\x y\a.bsc'").unwrap(), w(&["open-circuit", r"C:\x y\a.bsc"]));
        assert_eq!(split_words(r#"open-circuit C:\x\a.bsc "" end"#).unwrap(), w(&["open-circuit", r"C:\x\a.bsc", "", "end"]));
        assert!(split_words("x 'open").is_err());
        assert_eq!(batch_line("  # note", false).unwrap(), None);
        assert_eq!(batch_line("", false).unwrap(), None);
        let (t, a, _, st) = batch_line(r#"{"tool": "add-part", "args": {"type": "res"}}"#, false).unwrap().unwrap();
        assert_eq!((t.as_str(), a, st), ("add_part", json!({"type": "res"}), false));
        let (t, _, o, _) = batch_line("screenshot -o s.png", false).unwrap().unwrap();
        assert_eq!((t.as_str(), o.as_deref()), ("screenshot", Some("s.png")));
        assert!(batch_line("status", false).unwrap().unwrap().3);
        assert!(batch_line("watch", false).is_err());
        assert!(batch_line("get-circuit --port 5", false).unwrap_err().contains("batch` command itself"));
        assert!(batch_line("apply --ops -", true).unwrap_err().contains("only once"));
    }

    /// D02: one edit lock per circuit file, however the path is written; a second run waits for it, then gets it.
    #[test]
    fn a_file_edit_lock_is_held_until_dropped() {
        let dir = std::env::temp_dir().join(format!("bspice-lock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("c.bsc");
        std::fs::write(&f, "{}").unwrap();
        let a = super::lock_file(f.to_str().unwrap(), Duration::from_secs(1)).unwrap().expect("a lock");
        let other = dir.join(".").join("c.bsc");
        let e = super::lock_file(other.to_str().unwrap(), Duration::from_millis(60)).err().expect("the second run waits");
        assert!(e.message.contains("still editing"), "{}", e.message);
        drop(a);
        assert!(super::lock_file(f.to_str().unwrap(), Duration::from_millis(60)).unwrap().is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn exit_codes_are_distinct() {
        assert_eq!(exit_for(mcp::E_REFUSED), EXIT_REFUSED);
        assert_eq!(exit_for(mcp::E_APP_ONLY), EXIT_UNREACHABLE);
        assert_eq!(exit_for(hub::E_NO_UI), EXIT_UNREACHABLE);
        assert_eq!(exit_for(hub::E_TIMEOUT), EXIT_UNREACHABLE);
        assert_eq!(exit_for(hub::E_PARAMS), EXIT_USAGE);
        assert_eq!(exit_for(-32010), EXIT_TOOL);
        let set: std::collections::HashSet<u8> = [EXIT_OK, EXIT_TOOL, EXIT_USAGE, EXIT_UNREACHABLE, EXIT_REFUSED].into_iter().collect();
        assert_eq!(set.len(), 5);
    }

    #[test]
    fn flag_names_are_kebab_case() {
        assert_eq!(flag_name("maxStep"), "max-step");
        assert_eq!(flag_name("fStart"), "f-start");
        assert_eq!(flag_name("partRef"), "part-ref");
        assert_eq!(flag_name("ids"), "ids");
        assert_eq!(command_name("get_events"), "get-events");
    }
}
