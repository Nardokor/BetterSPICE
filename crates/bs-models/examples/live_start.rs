//! Live start check for stored multi-pin records (network and magnetics families).
//!
//! A record counts as live only when its block STARTS in the live engine with the fitted values, with the engine's
//! rescue paths off: `Live::new_with(&c, &SimOptions { rescue: false, ..Default::default() })`, off and on, light
//! and full load.
//!
//! The circuit is the live view's own smoke bench around the stored record: the first connected pin pair is driven
//! from a DC source through 1 kOhm (the second pin grounded); every other pin sits on 1 MOhm to ground (light) or
//! 10 kOhm to ground (full load). `off` is 0 V at the source and `on` is +2 V. All four combinations must start.
//!
//! Usage: `cargo run --release -p bs-models --example live_start -- <records.json> [out.json]`
//! Input: a JSON array of `{ "id", "mpn", "family", "npins", "equiv": { ... } }`.
//! Output: one JSON object with the counts, per-family counts and the failing ids/conditions.

use serde_json::{json, Value};

fn smoke_doc(equiv: &Value, npins: usize, a: usize, b: usize, v: f64, r_other: f64) -> Value {
    let pinout: Vec<String> = (0..npins).map(|k| format!("P{k}:l")).collect();
    let mut parts: Vec<Value> = vec![];
    let mut labels: Vec<Value> = vec![];
    let mut x = 0;
    let mut place = |id: &str, ty: &str, nets: Vec<String>, p: Value, parts: &mut Vec<Value>, labels: &mut Vec<Value>| {
        let mut pins = vec![];
        for n in &nets {
            x += 2;
            let pt = json!([x, 0]);
            if n == "0" {
                parts.push(json!({"id": format!("G{x}"), "type": "gnd", "pins": [pt.clone()]}));
            } else {
                labels.push(json!({"name": n, "at": pt.clone()}));
            }
            pins.push(pt);
        }
        parts.push(json!({"id": id, "type": ty, "pins": pins, "p": p}));
    };
    place("V1", "vdc", vec!["IN".into(), "0".into()], json!({"v": v}), &mut parts, &mut labels);
    place("R1", "res", vec!["IN".into(), "PA".into()], json!({"r": 1000.0}), &mut parts, &mut labels);
    let pin_net = |k: usize| if k == a { "PA".to_string() } else if k == b { "0".to_string() } else { format!("Q{k}") };
    place(
        "U",
        "subckt",
        (0..npins).map(pin_net).collect(),
        json!({"pinout": pinout.join(" "), "model": "EQUIV", "equiv": equiv.clone()}),
        &mut parts,
        &mut labels,
    );
    for k in (0..npins).filter(|&k| k != a && k != b) {
        place(&format!("RL{k}"), "res", vec![format!("Q{k}"), "0".into()], json!({"r": r_other}), &mut parts, &mut labels);
    }
    json!({"bsc": 1, "name": "live start", "parts": parts, "wires": [], "labels": labels, "sim": {"dt": 1e-6, "speed": 1e-3}})
}

/// First pin pair joined by one unit (box pins only; unit pins >= npins are internal nodes).
fn first_pair(equiv: &Value, npins: usize) -> (usize, usize) {
    if let Some(units) = equiv.get("units").and_then(Value::as_array) {
        for u in units {
            if let Some(pins) = u.get("pins").and_then(Value::as_array) {
                let box_pins: Vec<usize> = pins.iter().filter_map(|p| p.as_u64().map(|x| x as usize)).filter(|&p| p < npins).collect();
                if box_pins.len() >= 2 && box_pins[0] != box_pins[1] {
                    return (box_pins[0], box_pins[1]);
                }
            }
        }
    }
    (0, 1.min(npins.saturating_sub(1)))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("usage: live_start <records.json> [out.json]");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("read records")).expect("records JSON");
    let recs = raw.as_array().expect("a JSON array of records");
    let opt = bs_engine::analysis::SimOptions { rescue: false, ..Default::default() };
    let conds: [(&str, f64, f64); 4] = [
        ("off-light", 0.0, 1e6),
        ("off-full", 0.0, 1e4),
        ("on-light", 2.0, 1e6),
        ("on-full", 2.0, 1e4),
    ];
    let (mut total, mut ok_all) = (0usize, 0usize);
    let mut fams: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    let mut per_cond: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut fails: Vec<Value> = vec![];
    for rec in recs {
        let id = rec["id"].as_str().unwrap_or("").to_string();
        let mpn = rec["mpn"].as_str().unwrap_or("").to_string();
        let family = rec["family"].as_str().unwrap_or("").to_string();
        let npins = rec["npins"].as_u64().unwrap_or(0) as usize;
        let equiv = &rec["equiv"];
        total += 1;
        let e = fams.entry(family.clone()).or_default();
        e.0 += 1;
        if npins < 2 || equiv.get("units").and_then(Value::as_array).is_none() {
            fails.push(json!({"id": id, "mpn": mpn, "family": family, "why": "no units / fewer than 2 pins"}));
            continue;
        }
        let (a, b) = first_pair(equiv, npins);
        let mut bad: Vec<String> = vec![];
        for (name, v, r_other) in conds {
            let doc = smoke_doc(equiv, npins, a, b, v, r_other);
            let res = match bs_engine::load(&doc.to_string()) {
                Ok(c) => match bs_engine::Live::new_with(&c, &opt) {
                    Ok(_) => Ok(()),
                    Err(d) => Err(format!("Live::new_with: {}", d.first().map(|d| d.message.chars().take(160).collect::<String>()).unwrap_or_default())),
                },
                Err(d) => Err(format!("load: {}", d.first().map(|d| d.message.chars().take(160).collect::<String>()).unwrap_or_default())),
            };
            if res.is_ok() {
                *per_cond.entry(name).or_default() += 1;
            } else {
                bad.push(format!("{name}: {}", res.err().unwrap_or_default()));
            }
        }
        if bad.is_empty() {
            ok_all += 1;
            fams.get_mut(&family).unwrap().1 += 1;
        } else {
            fails.push(json!({"id": id, "mpn": mpn, "family": family, "pairs": [a, b], "why": bad}));
        }
    }
    let out = json!({
        "records": total,
        "start_all_four": ok_all,
        "failed": total - ok_all,
        "by_family": fams.iter().map(|(k, (n, ok))| (k.clone(), json!({"records": n, "start_all_four": ok}))).collect::<serde_json::Map<String, Value>>(),
        "per_condition_ok": per_cond,
        "fails": fails,
    });
    let text = serde_json::to_string_pretty(&out).unwrap();
    if let Some(p) = args.get(2) {
        std::fs::write(p, &text).expect("write out");
    }
    println!("{}", serde_json::to_string(&json!({"records": total, "start_all_four": ok_all, "failed": total - ok_all})).unwrap());
}
