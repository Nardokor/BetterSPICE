//! `bspice models caps --merge` and `--undo`: the measured capacitances into the `model-params` records of a copy of the
//! catalogue, and out again.

use crate::fit_error::FitError;
use super::*;

/// The end of the JSON object that opens at `t[at]`, one past its closing brace.
fn object_end(t: &str, at: usize) -> Option<usize> {
    let (mut depth, mut text, mut skip) = (0usize, false, false);
    for (k, c) in t.bytes().enumerate().skip(at) {
        match c {
            _ if skip => skip = false,
            b'\\' if text => skip = true,
            b'"' => text = !text,
            _ if text => {}
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Every record of a compact `model-params` file through `f`, which returns the new text of a record it changes. All other
/// bytes stay: a file read and written as JSON comes back with the last digit of some numbers changed.
fn edit_records(t: &str, mut f: impl FnMut(&str, &str) -> Option<String>) -> Option<String> {
    let mut i = t.find("\"models\":{")? + 10;
    let mut out = t[..i].to_string();
    while t[i..].starts_with('"') {
        let q = i + 1 + t[i + 1..].find('"')?;
        if !t[q..].starts_with("\":{") {
            return None;
        }
        let end = object_end(t, q + 2)?;
        let rec = &t[q + 2..end];
        out.push_str(&t[i..q + 2]);
        out.push_str(&f(&t[i + 1..q], rec).unwrap_or_else(|| rec.to_string()));
        i = end;
        if t[i..].starts_with(',') {
            out.push(',');
            i += 1;
        }
    }
    out.push_str(&t[i..]);
    t[i..].starts_with('}').then_some(out)
}

/// The place of the closing brace of the record's `params`.
fn params_end(rec: &str) -> Option<usize> {
    object_end(rec, rec.find("\"params\":{")? + 9).map(|e| e - 1)
}

/// The record with the capacitances of one measured part, or with the reason it has none. Only new keys go in, behind the
/// record's own: a record that already holds one of them is refused. `caps.added` names them for [`take_back`].
fn add_to(rec: &str, out: &Value) -> Result<String, FitError> {
    let v: Value = serde_json::from_str(rec).map_err(|e| format!("it is not JSON: {e}"))?;
    if v.get("caps").is_some() {
        return Err("it already has a capacitance entry".into());
    }
    let mut caps = out["equiv"]["caps"].as_object().cloned().unwrap_or_default();
    let add = out["equiv"]["add"].as_object().cloned().unwrap_or_default();
    let mut new = rec.to_string();
    if add.is_empty() {
        // the simulator's own message stays in the run: it can name files of this machine
        let why = match (out["equiv"]["why"].as_str(), out["reason"].as_str().unwrap_or("")) {
            (Some(w), _) => w,
            (None, r) if r.contains("did not finish") || r.starts_with("hang") || r.contains("no answer in") => "not measured: the vendor model took too long",
            _ => "not measured: the vendor model did not run on the bench",
        };
        caps.insert("why".into(), json!(why));
    } else {
        let p = v["params"].as_object().filter(|p| !p.is_empty()).ok_or("it has no parameters")?;
        if let Some(k) = add.keys().find(|k| p.contains_key(*k)) {
            return Err(format!("it already sets {k}").into());
        }
        caps.insert("added".into(), json!(add.keys().collect::<Vec<_>>()));
        let text = Value::Object(add).to_string();
        new.insert_str(params_end(rec).ok_or("its parameters cannot be read")?, &format!(",{}", &text[1..text.len() - 1]));
    }
    new.insert_str(new.len() - 1, &format!(",\"caps\":{}", Value::Object(caps)));
    Ok(new)
}

/// Undo [`add_to`]: the record as it was before, none when it has no capacitance entry.
fn take_back(rec: &str) -> Option<String> {
    let v: Value = serde_json::from_str(rec).ok()?;
    let caps = v.get("caps")?;
    let mut new = rec.to_string();
    let at = new.rfind(",\"caps\":{")?;
    new.replace_range(at..object_end(&new, at + 8)?, "");
    if let Some(first) = caps["added"][0].as_str() {
        let end = params_end(&new)?;
        let start = new.find("\"params\":{")?;
        let from = start + new[start..end].find(&format!(",\"{first}\":"))?;
        new.replace_range(from..end, "");
    }
    Some(new)
}

/// `--merge <run>` puts the results of a run into the `model-params` of `dir`, `--undo` takes them out again. Every other
/// byte of a file stays, and the file is replaced once the new one is written.
pub(super) fn edit_store(dir: &std::path::Path, run: Option<&std::path::Path>) -> Result<String, FitError> {
    let mut got: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(r) = run {
        let f = r.join("records.jsonl");
        let t = std::fs::read_to_string(&f).map_err(|e| format!("cannot read {}: {e}", f.display()))?;
        for v in t.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if let Some(id) = v["id"].as_str().map(String::from) {
                got.insert(id, v);
            }
        }
    }
    let (mut added, mut reasons, mut undone, mut kept) = (0, 0, 0, vec![]);
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir.join("model-params")).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    for f in files {
        let t = std::fs::read_to_string(&f).map_err(|e| format!("cannot read {}: {e}", f.display()))?;
        let mut changed = false;
        let new = edit_records(&t, |id, rec| {
            let r = if run.is_none() {
                let r = take_back(rec);
                undone += usize::from(r.is_some());
                r
            } else {
                match add_to(rec, &got.remove(id)?) {
                    Ok(r) => {
                        if r.contains(",\"added\":[") || r.contains("{\"added\":[") {
                            added += 1;
                        } else {
                            reasons += 1;
                        }
                        Some(r)
                    }
                    Err(m) => {
                        kept.push(format!("{id}: {m}"));
                        None
                    }
                }
            };
            changed |= r.is_some();
            r
        })
        .ok_or_else(|| format!("{} is not a compact model-params file", f.display()))?;
        if changed {
            let tmp = f.with_extension("json.tmp");
            std::fs::write(&tmp, new).and_then(|_| std::fs::rename(&tmp, &f)).map_err(|e| format!("cannot write {}: {e}", f.display()))?;
        }
    }
    if run.is_none() {
        return Ok(format!("{undone} records as before"));
    }
    kept.extend(got.keys().map(|id| format!("{id}: not in model-params")));
    kept.iter().for_each(|k| println!("left alone {k}"));
    Ok(format!("{added} records with capacitances, {reasons} with a reason, {} left alone", kept.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The merge adds keys, never changes one, and `--undo` gives the file back byte for byte.
    #[test]
    fn a_merge_only_adds_and_undo_restores_the_file() {
        let dir = std::env::temp_dir().join(format!("bs-caps-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("model-params"));
        let _ = std::fs::create_dir_all(dir.join("run"));
        let f = dir.join("model-params").join("nmos.json");
        let before = r#"{"about":"x","kind":"nmos","models":{"a":{"class":"approx","fit_err":{"rds_on":0.00617796,"vth_250u":0.0174075},"params":{"bodyDiode":1.0,"kp":0.165307,"lambda":0.01,"vto":2.99022},"pinmap":[0,1,2],"type":"nmos","variant":"power"},"b":{"class":"approx","params":{"kp":1.71275e-6,"vto":5.74781},"type":"nmos"},"c":{"class":"exact","note":"a \"}\" in text","params":{"cgs":1e-9,"is":9.999999999999999e-31,"js":1.005e-20},"type":"nmos"}}}"#;
        std::fs::write(&f, before).unwrap();
        std::fs::write(dir.join("run").join("records.jsonl"), "{\"id\":\"a\",\"equiv\":{\"add\":{\"cgs\":1.2e-9},\"caps\":{\"qg\":0.02}}}\n{\"id\":\"b\",\"reason\":\"timeout: did not finish within 10 s\"}\n{\"id\":\"c\",\"equiv\":{\"add\":{\"cgs\":2e-9}}}\n").unwrap();
        let said = edit_store(&dir, Some(&dir.join("run"))).unwrap();
        let merged = std::fs::read_to_string(&f).unwrap();
        let v: Value = serde_json::from_str(&merged).unwrap();
        let again = edit_store(&dir, Some(&dir.join("run"))).unwrap();
        edit_store(&dir, None).unwrap();
        let after = std::fs::read_to_string(&f).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(said, "1 records with capacitances, 1 with a reason, 1 left alone");
        assert_eq!(again, "0 records with capacitances, 0 with a reason, 3 left alone");
        assert_eq!(v["models"]["a"]["params"], json!({ "bodyDiode": 1.0, "cgs": 1.2e-9, "kp": 0.165307, "lambda": 0.01, "vto": 2.99022 }));
        assert_eq!(v["models"]["a"]["fit_err"], json!({ "rds_on": 0.00617796, "vth_250u": 0.0174075 }));
        assert_eq!(v["models"]["b"]["caps"], json!({ "why": "not measured: the vendor model took too long" }));
        assert_eq!(v["models"]["c"]["params"], json!({ "cgs": 1e-9, "is": v["models"]["c"]["params"]["is"], "js": v["models"]["c"]["params"]["js"] }));
        assert!(merged.contains(r#""params":{"cgs":1e-9,"is":9.999999999999999e-31,"js":1.005e-20}"#), "{merged}");
        assert_eq!(after, before);
    }
}
