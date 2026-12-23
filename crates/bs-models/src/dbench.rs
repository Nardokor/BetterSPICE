//! Digital benches: logic parts (kind `logic`) and 555-style timers (kind `timer`), so a pass means
//! the part behaves digitally, not only that its operating point exists.
//!
//! **Logic** (`validate_logic`): supply pins (by name: VCC/VDD/DPWR... at 5 V, GND/VSS/VEE/DGND... at
//! 0 V) are tied; two operating points with every other pin pulled to 0 V and to 5 V through 100 kΩ
//! tell driven pins (outputs: same level both times) from inputs (follow the pull). Then a
//! transient drives the inputs through 1 kΩ with a binary count (input i toggles every 2^(i mod 6)
//! states of 1 µs, 64 states) and loads the outputs with 10 kΩ to 5 V (open-collector outputs
//! work). Measured: `levels_ok` (fraction of output samples, taken at the end of each state, below
//! 1.5 V or above 2.4 V), `toggles` (output transitions), `tpd` (median time from the input edges of
//! a state to an output crossing 2.5 V), `n_in` / `n_out`; for the gates named by their part number
//! (74x00/02/04/08/10/11/20/21/27/32/86..., CD4001/4011/4069/4070/4071/4081...) `tt` = 1 when every
//! output equals the gate function of some inputs in every state (0 = truth table not met); for
//! flip-flops with a clock pin `edge` = share of the output transitions in states where the clock rose.
//! Broken: the transient fails, outputs sit between the logic levels (`levels_ok` < 0.5), or a
//! named gate misses its truth table.
//!
//! **Timer** (`validate_timer`): the 555 astable (RA 1 kΩ VCC-DIS, RB 10 kΩ DIS-THR/TRIG, 10 nF,
//! RESET at VCC, CV 10 nF, VCC 5 V, OUT 10 kΩ load), 3 ms; `f` and `duty` from OUT; expected
//! 1.44/((RA+2RB)C) = 6.86 kHz. Broken when it does not oscillate or f is off by more than a factor 2.

use crate::bench::{Ana, Bench, El, Src};
use crate::convert::Converted;
use crate::deck::Deck;
use crate::ng::{Mode, Plot};
use crate::parse::Library;
use crate::validate::{Job, Outcome, Worker};
use std::collections::BTreeMap;

const VCC: f64 = 5.0;

fn norm(p: &str) -> String {
    p.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '-').collect::<String>().to_ascii_lowercase()
}

/// Supply pin by name: Some(5.0) positive, Some(0.0) ground.
pub fn supply_role(pin: &str) -> Option<f64> {
    let n = norm(pin);
    if n == "0" {
        return Some(0.0);
    }
    let n = n.trim_end_matches(|c: char| c.is_ascii_digit());
    match n {
        "vcc" | "vdd" | "v+" | "vplus" | "dpwr" | "pwr" | "vcca" | "vccb" | "vccio" | "vddio" | "vs" | "vp" | "vcc_" | "vddd" | "avdd" | "dvdd" => Some(VCC),
        "gnd" | "vss" | "vee" | "dgnd" | "vgnd" | "agnd" | "pgnd" | "ground" | "v-" | "vminus" | "vn" | "com" | "rtn" | "0" | "gnda" | "gndd" | "vssa" | "vssd" => Some(0.0),
        _ => {
            if n.starts_with("vcc") || n.starts_with("vdd") {
                Some(VCC)
            } else if n.starts_with("gnd") || n.starts_with("vss") {
                Some(0.0)
            } else {
                None
            }
        }
    }
}

fn r(name: &str, a: &str, b: &str, v: f64) -> El {
    El::R { name: name.into(), a: a.into(), b: b.into(), r: v }
}
fn v(name: &str, p: &str, n: &str, src: Src) -> El {
    El::V { name: name.into(), p: p.into(), n: n.into(), src }
}

fn node(i: usize) -> String {
    format!("bsp{i}")
}

/// Supplies + `pull` on every other pin.
fn probe_bench(pins: &[String], pull_to: Option<&str>) -> Bench {
    let mut els = vec![v("VBSCC", "bsvcc", "0", Src::Dc(VCC))];
    for (i, p) in pins.iter().enumerate() {
        match supply_role(p) {
            Some(x) if x > 0.0 => els.push(r(&format!("RS{i}"), &node(i), "bsvcc", 1e-3)),
            Some(_) => els.push(r(&format!("RS{i}"), &node(i), "0", 1e-3)),
            None => els.push(r(&format!("RP{i}"), &node(i), pull_to.unwrap_or("0"), 1e5)),
        }
    }
    els.push(El::Dut { nodes: (0..pins.len()).map(node).collect() });
    Bench { name: if pull_to.is_some() { "probe_hi".into() } else { "probe_lo".into() }, els, ana: Ana::Op, reltol: 1e-3 }
}

const T_STATE: f64 = 1e-6;
const N_BITS: usize = 6;

fn tran_bench(pins: &[String], inputs: &[usize], outputs: &[usize], tr: f64) -> Bench {
    let mut els = vec![v("VBSCC", "bsvcc", "0", Src::Dc(VCC))];
    for (i, p) in pins.iter().enumerate() {
        match supply_role(p) {
            Some(x) if x > 0.0 => els.push(r(&format!("RS{i}"), &node(i), "bsvcc", 1e-3)),
            Some(_) => els.push(r(&format!("RS{i}"), &node(i), "0", 1e-3)),
            None => {}
        }
    }
    for (k, &i) in inputs.iter().enumerate() {
        let b = k % N_BITS;
        let half = T_STATE * (1u64 << b) as f64;
        // bits beyond the sixth input repeat the pattern inverted
        let (v1, v2) = if (k / N_BITS) % 2 == 0 { (0.0, VCC) } else { (VCC, 0.0) };
        els.push(v(&format!("VI{i}"), &format!("bsi{i}"), "0", Src::Pulse { v1, v2, td: half - tr / 2.0, tr, pw: half - tr, per: 2.0 * half }));
        els.push(r(&format!("RI{i}"), &format!("bsi{i}"), &node(i), 1e3));
    }
    for &o in outputs {
        els.push(r(&format!("RO{o}"), &node(o), "bsvcc", 1e4));
    }
    // pins that are neither: weak pull-down so nothing floats
    for (i, p) in pins.iter().enumerate() {
        if supply_role(p).is_none() && !inputs.contains(&i) && !outputs.contains(&i) {
            els.push(r(&format!("RN{i}"), &node(i), "0", 1e6));
        }
    }
    els.push(El::Dut { nodes: (0..pins.len()).map(node).collect() });
    let stop = T_STATE * (1u64 << N_BITS) as f64;
    Bench { name: "digital".into(), els, ana: Ana::Tran { step: 2e-9, stop }, reltol: 1e-3 }
}

/// Gate function of a part number: (inputs per gate, function).
pub fn gate_function(mpn: &str) -> Option<(usize, &'static str)> {
    let u = mpn.to_ascii_uppercase();
    let digits_after = |pfx: &str| -> Option<String> {
        let p = u.find(pfx)?;
        let rest = &u[p + pfx.len()..];
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let rest = rest.strip_prefix("1G").or(rest.strip_prefix("2G")).unwrap_or(rest);
        let d: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if d.is_empty() {
            None
        } else {
            Some(d)
        }
    };
    let ttl = |d: &str| -> Option<(usize, &'static str)> {
        Some(match d {
            "00" | "01" | "03" | "26" | "37" | "38" | "132" => (2, "nand"),
            "02" | "28" | "33" | "36" => (2, "nor"),
            "04" | "05" | "06" | "14" | "16" | "19" | "04U" => (1, "inv"),
            "07" | "17" | "34" | "35" => (1, "buf"),
            "08" | "09" => (2, "and"),
            "10" | "12" => (3, "nand"),
            "11" | "15" => (3, "and"),
            "20" | "22" | "40" => (4, "nand"),
            "21" => (4, "and"),
            "27" => (3, "nor"),
            "30" => (8, "nand"),
            "32" => (2, "or"),
            "86" | "136" | "386" => (2, "xor"),
            "266" | "7266" => (2, "xnor"),
            _ => return None,
        })
    };
    if u.contains("74") || u.contains("54") {
        for pfx in ["74", "54"] {
            if let Some(d) = digits_after(pfx) {
                if let Some(f) = ttl(&d) {
                    return Some(f);
                }
            }
        }
    }
    // 4000 series
    let p = u.find("40").or_else(|| u.find("45"))?;
    let d: String = u[p..].chars().take_while(|c| c.is_ascii_digit()).collect();
    Some(match d.as_str() {
        "4001" => (2, "nor"),
        "4002" => (4, "nor"),
        "4011" | "4093" => (2, "nand"),
        "4012" => (4, "nand"),
        "4023" => (3, "nand"),
        "4025" => (3, "nor"),
        "4030" | "4070" => (2, "xor"),
        "4049" | "4069" | "40106" => (1, "inv"),
        "4050" => (1, "buf"),
        "4071" => (2, "or"),
        "4072" => (4, "or"),
        "4073" => (3, "and"),
        "4075" => (3, "or"),
        "4077" => (2, "xnor"),
        "4081" => (2, "and"),
        "4082" => (4, "and"),
        _ => return None,
    })
}

/// The function number of a 74xx / 54xx / 4000-series part number (`SN74LS74A` -> 74, `CD4013B` -> 4013).
fn part_number(mpn: &str) -> Option<String> {
    let u = mpn.to_ascii_uppercase();
    for pfx in ["74", "54"] {
        if let Some(p) = u.find(pfx) {
            let rest = u[p + 2..].trim_start_matches(|c: char| c.is_ascii_alphabetic());
            let rest = rest.strip_prefix("1G").or(rest.strip_prefix("2G")).unwrap_or(rest);
            let d: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !d.is_empty() {
                return Some(d);
            }
        }
    }
    let p = u.find("40").or_else(|| u.find("45"))?;
    let d: String = u[p..].chars().take_while(|c| c.is_ascii_digit()).collect();
    if d.len() >= 4 {
        Some(d)
    } else {
        None
    }
}

fn is_flipflop(mpn: &str) -> bool {
    part_number(mpn).map(|d| matches!(d.as_str(), "73" | "74" | "76" | "78" | "107" | "109" | "112" | "113" | "114" | "174" | "175" | "273" | "374" | "377" | "574" | "4013" | "4027" | "40174" | "40175")).unwrap_or(false)
}

fn eval_gate(f: &str, bits: &[bool]) -> bool {
    match f {
        "and" => bits.iter().all(|b| *b),
        "nand" => !bits.iter().all(|b| *b),
        "or" => bits.iter().any(|b| *b),
        "nor" => !bits.iter().any(|b| *b),
        "xor" => bits.iter().filter(|b| **b).count() % 2 == 1,
        "xnor" => bits.iter().filter(|b| **b).count() % 2 == 0,
        "inv" => !bits[0],
        _ => bits[0],
    }
}

fn combos(n: usize, k: usize) -> Vec<Vec<usize>> {
    let mut out = vec![];
    let mut cur = vec![];
    fn rec(start: usize, n: usize, k: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == k {
            out.push(cur.clone());
            return;
        }
        for i in start..n {
            cur.push(i);
            rec(i + 1, n, k, cur, out);
            cur.pop();
            if out.len() > 5000 {
                return;
            }
        }
    }
    rec(0, n, k, &mut cur, &mut out);
    out
}

fn value_at(p: &Plot, name: &str, t: f64) -> Option<f64> {
    crate::bench::y_at(&p.x, p.get(name)?, t)
}

fn run_in(w: &mut Worker, deck: &Deck, b: &Bench, name: &str, mode: Mode) -> Result<Plot, String> {
    let a = crate::validate::assemble(deck, &format!("bspice model bench {} {}", name, b.name), &b.spice_lines('X', name));
    crate::ng::run(&a.lines, mode, w.timeout).map_err(|f| {
        if f.fatal {
            w.dead = true;
        }
        f.message
    })
}

/// Logic part bench (module docs). Falls back to the generic operating point when the part has no pins.
#[allow(clippy::too_many_arguments)]
pub fn validate_logic(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, name: &str, pins: &[String], missing: Option<(String, usize, usize)>) -> Outcome {
    let probes = vec![probe_bench(pins, None)];
    let mut o = w.run_status(job, lib, deck, conv, &probes, 'X', name, missing.clone());
    let plots = w.take_plots();
    if o.status != "works" && o.status != "converted" {
        if o.status == "broken" && !w.dead {
            // the 100 kΩ pull-down probe does not converge: the generic operating point decides,
            // without a functional claim
            let g = crate::ic::generic_bench(pins.len());
            let mut o2 = w.run_status(job, lib, deck, conv, &g, 'X', name, missing);
            let _ = w.take_plots();
            if o2.status == "works" || o2.status == "converted" {
                o2.reason = format!("Generic operating point only: the digital bench's pull-down probe fails ({}).", crate::parse::shorten(&o.reason, 200));
                return o2;
            }
        }
        return o;
    }
    let Some(mut plots) = plots else { return o };
    // outputs: pins driven by digital devices (from the U / A device structure), else pins that
    // resist one of the two pulls (high while pulled down, low while pulled up), else by name
    let structural = crate::digital::output_pins(deck, name).filter(|s| !s.is_empty());
    if structural.is_none() {
        let (mode, use_deck) = if o.status == "converted" { (Mode::Native, &conv.deck) } else { (Mode::Ltpsa, deck) };
        match run_in(w, use_deck, &probe_bench(pins, Some("bsvcc")), name, mode) {
            Ok(p) => plots.push(p),
            Err(_) => plots.push(Plot::default()),
        }
    }
    let mut inputs = vec![];
    let mut outputs = vec![];
    for (i, p) in pins.iter().enumerate() {
        if supply_role(p).is_some() {
            continue;
        }
        let is_out = match &structural {
            Some(s) => s.contains(&p.to_ascii_lowercase()),
            None => {
                let n = format!("v({})", node(i));
                let a = plots[0].get(&n).and_then(|x| x.first()).copied().unwrap_or(0.0);
                let b = plots.get(1).and_then(|p| p.get(&n)).and_then(|x| x.first()).copied().unwrap_or(VCC);
                a > 2.4 || b < 1.5
            }
        };
        if is_out {
            outputs.push(i);
        } else {
            inputs.push(i);
        }
    }
    if outputs.is_empty() {
        let out_name = |p: &str| {
            let n = norm(p);
            let n = n.trim_matches(|c: char| c.is_ascii_digit() || c == '_');
            matches!(n, "y" | "yn" | "ybar" | "q" | "qn" | "qb" | "qbar" | "nq" | "o" | "on" | "obar" | "out" | "outn" | "outbar" | "z" | "zn")
        };
        let (o2, i2): (Vec<usize>, Vec<usize>) = inputs.iter().partition(|&&i| out_name(&pins[i]));
        outputs = o2;
        inputs = i2;
    }
    o.m.insert("n_in".into(), inputs.len() as f64);
    o.m.insert("n_out".into(), outputs.len() as f64);
    // roles are certain when the outputs come from the U / A device structure; otherwise (transistor-level
    // or behavioural models, numbered pins) the functional result is reported but does not set the status
    let confident = structural.is_some();
    let (mode, use_deck) = if o.status == "converted" { (Mode::Native, &conv.deck) } else { (Mode::Ltpsa, deck) };
    let saved = w.timeout;
    w.timeout = w.timeout.max(std::time::Duration::from_secs(40));
    let mut res = Err(String::new());
    // 2 ns input edges, then 20 ns (switch / behavioural models that stall on fast edges)
    for tr in [2e-9, 20e-9] {
        let tb = tran_bench(pins, &inputs, &outputs, tr);
        res = run_in(w, use_deck, &tb, name, mode);
        if res.is_err() && mode == Mode::Ltpsa && conv.unsupported().is_none() && !w.dead {
            // the raw text runs the operating point but not the transient: try the converted deck
            if let Ok(p) = run_in(w, &conv.deck, &tb, name, Mode::Native) {
                o.status = "converted".into();
                o.rules = conv.rules.keys().cloned().collect();
                res = Ok(p);
            }
        }
        if res.is_ok() || w.dead {
            break;
        }
    }
    w.timeout = saved;
    let p = match res {
        Ok(p) => p,
        Err(e) => {
            if confident && !e.contains("did not finish") {
                o.status = "broken".into();
                o.reason = format!("Operating point runs, but the digital transient bench fails: {e}");
                o.m.clear();
            } else {
                o.reason = format!("Digital bench (pin roles from probing, not used for the status): the transient fails: {}", crate::parse::shorten(&e, 300));
            }
            return o;
        }
    };
    if outputs.is_empty() {
        o.reason = format!("Digital bench: no driven output pin found (pins {}). The transient runs.", pins.join(" "));
        return o;
    }
    // samples at the end of each state
    let n_states = 1usize << N_BITS;
    let mut samples: Vec<Vec<Option<bool>>> = vec![vec![]; outputs.len()];
    let mut in_bits: Vec<Vec<bool>> = vec![vec![]; inputs.len()];
    let mut valid = 0usize;
    let mut total = 0usize;
    for s in 0..n_states {
        let t = (s as f64 + 0.9) * T_STATE;
        for (j, &oi) in outputs.iter().enumerate() {
            let x = value_at(&p, &format!("v({})", node(oi)), t);
            let b = x.map(|x| if x < 1.5 { Some(false) } else if x > 2.4 { Some(true) } else { None }).unwrap_or(None);
            total += 1;
            if b.is_some() {
                valid += 1;
            }
            samples[j].push(b);
        }
        for (j, &ii) in inputs.iter().enumerate() {
            let x = value_at(&p, &format!("v({})", node(ii)), t).unwrap_or(0.0);
            in_bits[j].push(x > VCC / 2.0);
        }
    }
    let levels_ok = valid as f64 / total.max(1) as f64;
    o.m.insert("levels_ok".into(), levels_ok);
    // transitions and propagation delays
    let mut toggles = 0usize;
    let mut tpds: Vec<f64> = vec![];
    for &oi in &outputs {
        let Some(y) = p.get(&format!("v({})", node(oi))) else { continue };
        for k in 1..y.len().min(p.x.len()) {
            let (a, b) = (y[k - 1] - VCC / 2.0, y[k] - VCC / 2.0);
            if a * b < 0.0 {
                toggles += 1;
                let t = p.x[k - 1] + (p.x[k] - p.x[k - 1]) * (a.abs() / (a.abs() + b.abs()));
                let st = (t / T_STATE).floor() * T_STATE;
                if t - st < 0.8 * T_STATE && st > 0.0 {
                    tpds.push(t - st);
                }
            }
        }
    }
    o.m.insert("toggles".into(), toggles as f64);
    if !tpds.is_empty() {
        tpds.sort_by(f64::total_cmp);
        o.m.insert("tpd".into(), tpds[tpds.len() / 2]);
    }
    let mut notes = vec![format!("{} inputs, {} outputs", inputs.len(), outputs.len()), format!("{:.0} % of output samples at logic levels", levels_ok * 100.0), format!("{toggles} output transitions")];
    if let Some(t) = o.m.get("tpd") {
        notes.push(format!("tpd {:.1} ns", t * 1e9));
    }
    if levels_ok < 0.5 {
        if confident {
            o.status = "broken".into();
            o.reason = format!("Digital bench: the outputs sit between the logic levels ({}).", notes.join(", "));
        } else {
            o.reason = format!("Digital bench (pin roles from probing, not used for the status): outputs between the logic levels ({}).", notes.join(", "));
        }
        return o;
    }
    // truth table of named gates
    if let Some((k, f)) = gate_function(&job.mpn) {
        if k <= inputs.len() {
            let cs = combos(inputs.len(), k);
            let mut all = true;
            for s in &samples {
                let ok = cs.iter().any(|c| {
                    let mut bad = 0;
                    for st in 0..n_states {
                        let bits: Vec<bool> = c.iter().map(|&j| in_bits[j][st]).collect();
                        if s[st] != Some(eval_gate(f, &bits)) {
                            bad += 1;
                        }
                    }
                    bad * 20 <= n_states
                });
                if !ok {
                    all = false;
                }
            }
            o.m.insert("tt".into(), if all { 1.0 } else { 0.0 });
            if all {
                notes.push(format!("truth table {}{} met", f.to_ascii_uppercase(), if k > 1 { k.to_string() } else { String::new() }));
            } else if toggles > 0 && confident {
                o.status = "broken".into();
                o.reason = format!("Digital bench: the outputs do not follow the {}{} truth table ({}).", f.to_ascii_uppercase(), if k > 1 { k.to_string() } else { String::new() }, notes.join(", "));
                return o;
            } else if toggles > 0 {
                notes.push(format!("{} truth table not met with the probed pin roles (not used for the status)", f.to_ascii_uppercase()));
            } else {
                notes.push(format!("{} truth table not checked (no output responds)", f.to_ascii_uppercase()));
            }
        }
    }
    // flip-flops: share of output transitions in states where a clock pin rose
    if is_flipflop(&job.mpn) {
        let clk = inputs.iter().position(|&i| {
            let n = norm(&pins[i]);
            let n = n.trim_start_matches(|c: char| c.is_ascii_digit());
            matches!(n, "clk" | "cp" | "ck" | "c" | "clock" | "cl" | "clkbar" | "cpbar" | "clk_i" | "clki")
        });
        if let Some(cj) = clk {
            let (mut rose, mut any) = (0usize, 0usize);
            for s in &samples {
                for st in 1..n_states {
                    if s[st].is_some() && s[st - 1].is_some() && s[st] != s[st - 1] {
                        any += 1;
                        if in_bits[cj][st] && !in_bits[cj][st - 1] {
                            rose += 1;
                        }
                    }
                }
            }
            if any > 0 {
                let e = rose as f64 / any as f64;
                o.m.insert("edge".into(), e);
                notes.push(format!("{:.0} % of output changes on a rising {} edge", e * 100.0, pins[inputs[cj]]));
            }
        }
    }
    if toggles == 0 {
        notes.push("no output responded to the input pattern".into());
    }
    o.reason = format!("Digital bench{}: {}.", if confident { "" } else { " (pin roles from probing)" }, notes.join(", "));
    o
}

/// 555 role of a pin by name.
fn timer_role(pin: &str) -> Option<&'static str> {
    let n = norm(pin);
    let n = n.trim_start_matches(|c: char| c.is_ascii_digit()).trim_end_matches(|c: char| c.is_ascii_digit());
    Some(match n {
        "gnd" | "vss" | "ground" | "vee" => "gnd",
        "vcc" | "vdd" | "v+" | "vplus" | "vs" => "vcc",
        "trig" | "tr" | "trigger" | "trg" | "trigb" | "trign" => "trig",
        "out" | "q" | "output" | "o" => "out",
        "reset" | "res" | "rst" | "r" | "resetb" | "rstb" | "reset_n" => "reset",
        "cont" | "cv" | "ctrl" | "con" | "control" | "ctl" | "vc" | "volt" => "cv",
        "thres" | "thr" | "th" | "threshold" | "thresh" | "thre" => "thr",
        "disch" | "dis" | "discharge" | "dsch" | "disc" => "dis",
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn validate_timer(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, name: &str, pins: &[String], missing: Option<(String, usize, usize)>) -> Option<Outcome> {
    let mut role: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (i, p) in pins.iter().enumerate() {
        if let Some(r) = timer_role(p) {
            role.entry(r).or_insert(i);
        }
    }
    let n = |r: &str| role.get(r).map(|&i| node(i));
    let (gnd, vcc, trig, out, thr, dis) = (n("gnd")?, n("vcc")?, n("trig")?, n("out")?, n("thr")?, n("dis")?);
    let mut els = vec![v("VBSCC", "bsvcc", "0", Src::Dc(VCC))];
    els.push(r("RBSG", &gnd, "0", 1e-3));
    els.push(r("RBSV", &vcc, "bsvcc", 1e-3));
    els.push(r("RBSA", "bsvcc", &dis, 1e3));
    els.push(r("RBSB", &dis, &thr, 1e4));
    if trig != thr {
        els.push(r("RBST", &trig, &thr, 1e-3));
    }
    els.push(El::C { name: "CBST".into(), a: thr, b: "0".into(), c: 10e-9 });
    if let Some(rs) = n("reset") {
        els.push(r("RBSR", &rs, "bsvcc", 1e-3));
    }
    if let Some(cv) = n("cv") {
        els.push(El::C { name: "CBSCV".into(), a: cv, b: "0".into(), c: 10e-9 });
    }
    els.push(r("RBSO", &out, "0", 1e4));
    let used: Vec<usize> = role.values().copied().collect();
    for i in 0..pins.len() {
        if !used.contains(&i) {
            els.push(r(&format!("RBSN{i}"), &node(i), "0", 1e6));
        }
    }
    els.push(El::Dut { nodes: (0..pins.len()).map(node).collect() });
    let b = Bench { name: "astable".into(), els, ana: Ana::TranUic { step: 1e-7, stop: 3e-3 }, reltol: 1e-3 };
    let saved = w.timeout;
    w.timeout = w.timeout.max(std::time::Duration::from_secs(40));
    let mut o = w.run_status(job, lib, deck, conv, std::slice::from_ref(&b), 'X', name, missing);
    w.timeout = saved;
    let plots = w.take_plots();
    if o.status != "works" && o.status != "converted" {
        return Some(o);
    }
    let Some(p) = plots.and_then(|v| v.into_iter().next()) else { return Some(o) };
    let out = format!("v({out})");
    let Some(y) = p.get(&out) else { return Some(o) };
    // rising crossings of VCC/2 after the first period (start-up)
    let mut rises = vec![];
    let mut falls = vec![];
    for k in 1..y.len().min(p.x.len()) {
        let (a, bb) = (y[k - 1] - VCC / 2.0, y[k] - VCC / 2.0);
        if a * bb < 0.0 && p.x[k] > 0.5e-3 {
            let t = p.x[k - 1] + (p.x[k] - p.x[k - 1]) * (a.abs() / (a.abs() + bb.abs()));
            if bb > 0.0 {
                rises.push(t);
            } else {
                falls.push(t);
            }
        }
    }
    let f_exp = 1.44 / ((1e3 + 2.0 * 1e4) * 10e-9);
    if rises.len() < 3 {
        o.status = "broken".into();
        o.reason = format!("555 astable bench (RA 1 kΩ, RB 10 kΩ, 10 nF, 5 V): OUT does not oscillate ({} rising edges after 0.5 ms, expected {:.2} kHz).", rises.len(), f_exp / 1e3);
        return Some(o);
    }
    // the last periods only: a CMOS 555 (TLC555) charges its 10 nF control-voltage capacitor through the 3 x 100 kΩ divider, so the
    // thresholds drift for the first ~1.5 ms and the edges after 0.5 ms read 6.95 kHz / 38 % duty where the settled part runs
    // 6.68 kHz / 51.5 % (data sheet: 52 %); the average over all edges is the start-up transient, not the part
    let rises: Vec<f64> = rises[rises.len().saturating_sub(4)..].to_vec();
    let per = (rises[rises.len() - 1] - rises[0]) / (rises.len() - 1) as f64;
    let f = 1.0 / per;
    o.m.insert("f".into(), f);
    o.m.insert("f_expected".into(), f_exp);
    if let Some(&r0) = rises.first() {
        if let Some(&f0) = falls.iter().find(|&&t| t > r0) {
            o.m.insert("duty".into(), (f0 - r0) / per);
        }
    }
    if !(0.5..=2.0).contains(&(f / f_exp)) {
        o.status = "broken".into();
        o.reason = format!("555 astable bench: oscillates at {:.2} kHz, expected {:.2} kHz.", f / 1e3, f_exp / 1e3);
        return Some(o);
    }
    o.reason = format!("555 astable bench: {:.2} kHz (expected {:.2} kHz), duty {:.0} %.", f / 1e3, f_exp / 1e3, o.m.get("duty").copied().unwrap_or(0.0) * 100.0);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_functions_by_part_number() {
        assert_eq!(gate_function("74HC00"), Some((2, "nand")));
        assert_eq!(gate_function("SN74LS86"), Some((2, "xor")));
        assert_eq!(gate_function("74LVC1G32"), Some((2, "or")));
        assert_eq!(gate_function("CD4081B"), Some((2, "and")));
        assert_eq!(gate_function("HEF4069UB"), Some((1, "inv")));
        assert_eq!(gate_function("74HC164"), None);
        assert_eq!(supply_role("VCC"), Some(5.0));
        assert_eq!(supply_role("DGND"), Some(0.0));
        assert_eq!(supply_role("A"), None);
        assert_eq!(timer_role("THRES"), Some("thr"));
        assert_eq!(combos(4, 2).len(), 6);
    }
}
