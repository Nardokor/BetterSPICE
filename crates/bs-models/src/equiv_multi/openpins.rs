//! The pins a fitted amplifier leaves open. The live part of an op-amp or comparator fit has five pins; a vendor model with more has the rest
//! open there. One that the circuit needs (a second amplifier, a feedback, reference, sense or gain resistor pin, a ground of its own) makes the
//! fit no model of the part. One that may stay open (a trim, compensation or shut-down pin) is named in the record.
//!
//! The vendor model decides: on its supplies, as a follower, each open pin is moved by 50 mV around the level it rests at. A pin with which
//! the output or another open pin moves is needed, but for two kinds the fit does without: a trim pin rests at a supply, a compensation
//! pin follows the output. A name decides where nothing moves, and for the pins that may stay open.

use super::PinRig;
use crate::ng::NgFail;
use serde_json::Value;

/// Resistance of an open pin to ground, as in the benches of the fits, and of the source that moves one (ohms).
const OPEN_R: f64 = 1e6;
const MOVE_R: f64 = 1e4;
/// Half the move of a pin (V), and the part of it at the output that counts.
const STEP: f64 = 0.05;
const MOVES: f64 = 0.2;
/// The load of a pin that rests at a supply, to the other one (ohms).
const LOAD_R: f64 = 1e5;
/// A pin this near a supply rests at it (V).
const NEAR: f64 = 1.0;

/// How the reason of a refused fit starts.
pub const REFUSED: &str = "the fit leaves pin";

/// What an open pin's name says of it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Says {
    /// trim, null, balance, compensation, strobe, latch, no connection
    Spare,
    /// shut-down, disable, standby, mute
    Shutdown,
    Needed,
    /// an input of a second amplifier, when that has an open output too (`IN1`, `IN2` of the NJU7031 are its offset trim)
    SecondInput,
    SecondOutput,
    Nothing,
}

/// What an open pin does in the vendor model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Nothing,
    /// the output or another open pin moves with it, or it is an output of its own
    Moves,
    /// the output moves with it, and it rests at a supply (trim) or follows the output (compensation)
    Adjusts,
}

/// The pins of a fit: the role of each connected one (`inp`, `inn`, `out`, `vp`, `vn`) and the open ones.
#[derive(Clone, Debug, PartialEq)]
pub struct Fitted {
    pub comparator: bool,
    pub roles: Vec<&'static str>,
    pub open: Vec<usize>,
}

/// The verdict on the open pins of a fit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    /// the first pin the part needs, and why
    pub needed: Option<String>,
    /// the pins that may stay open, for the record
    pub idle: Vec<String>,
    pub shutdown: Vec<String>,
}

impl Verdict {
    /// The sentence of the record on the pins without effect. Empty without one.
    pub fn text(&self) -> String {
        let list = |v: &[String]| if v.len() == 1 { format!("Pin {} has", v[0]) } else { format!("Pins {} have", v.join(", ")) };
        match (self.idle.as_slice(), self.shutdown.as_slice()) {
            ([], []) => String::new(),
            ([], [_]) => " Shut-down pin has no effect in the live view.".into(),
            (a, b) => format!(" {} no effect in the live view.", list(&[a, b].concat())),
        }
    }
}

/// The pins of an op-amp or comparator record. None for a record of another kind.
pub fn fitted(equiv: Option<&Value>, params: Option<&Value>, npins: usize) -> Option<Fitted> {
    const ORDER: [&str; 5] = ["inp", "inn", "out", "vp", "vn"];
    let ints = |v: &Value| -> Vec<usize> { v.as_array().map(|a| a.iter().map(|x| x.as_u64().map_or(usize::MAX, |x| x as usize)).collect()).unwrap_or_default() };
    let amp = |t: Option<&Value>| t.and_then(|t| t.as_str()).is_some_and(|t| matches!(t, "opamp" | "comparator"));
    let mut roles = vec!["x"; npins];
    let mut used = vec![false; npins];
    let mut set = |map: &[usize], used: &mut Vec<bool>| {
        for (k, r) in map.iter().zip(ORDER).filter(|(k, _)| **k < npins) {
            if roles[*k] == "x" {
                roles[*k] = r;
            }
            used[*k] = true;
        }
    };
    if let Some(p) = params.filter(|p| amp(p.get("type"))) {
        set(&p.get("pinmap").map(ints).filter(|m| !m.is_empty()).unwrap_or_else(|| (0..npins.min(5)).collect()), &mut used);
    } else {
        let e = equiv?;
        if let Some(units) = e.get("units").and_then(|u| u.as_array()) {
            for u in units.iter().filter(|u| amp(u.get("type"))) {
                set(&ints(&u["pins"]), &mut used);
            }
            for k in units.iter().flat_map(|u| ints(&u["pins"])).filter(|k| *k < npins) {
                used[k] = true;
            }
        } else if amp(e.get("type")) {
            let map = ["pinmap", "pins"].iter().find_map(|k| e.get(*k)).map(ints).filter(|m| !m.is_empty());
            set(&map.unwrap_or_else(|| (0..npins.min(5)).collect()), &mut used);
        } else {
            return None;
        }
    }
    let open = (0..npins).filter(|&k| !used[k]).collect();
    let is = |v: &Value| v.get("type").and_then(|t| t.as_str()) == Some("comparator") || v.get("units").and_then(|u| u.as_array()).is_some_and(|u| u.iter().any(|u| u["type"] == "comparator"));
    let comparator = params.or(equiv).is_some_and(is);
    Some(Fitted { comparator, roles, open })
}

fn says(label: &str) -> Says {
    let k: String = label.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let has = |v: &[&str]| v.iter().any(|x| k.contains(x));
    let is = |v: &[&str]| v.contains(&k.as_str());
    if k.is_empty() || k.chars().all(|c| c.is_ascii_digit()) {
        return Says::Nothing;
    }
    if has(&["shdn", "shutdown", "powerdown", "disable", "enable", "standby", "sleep", "mute"]) || k.starts_with("pd") || is(&["sd", "en", "ena", "ven", "dis", "disa", "stb", "stby", "ce", "onoff"]) {
        return Says::Shutdown;
    }
    if has(&["null", "trim", "trm", "balance", "strob", "noconnect", "latch", "hyst"]) || is(&["nc", "bal", "bal1", "bal2", "strb", "le", "lehy", "comp"]) || k.starts_with("comp") || k.ends_with("comp") || k.starts_with("vos") {
        return Says::Spare;
    }
    // a second channel: `+IN2`, `IN2-`, `IN-2`, `OUTB`, `2OUT`
    let core = k.strip_prefix('v').unwrap_or(&k);
    let other = |c: char| matches!(c, '2'..='4' | 'b'..='d');
    let channel = |p: [&str; 2]| p.iter().find_map(|p| core.strip_prefix(p)).is_some_and(|r| r.trim_start_matches(['p', 'n', 'm']).chars().next().is_some_and(other));
    let second = |p: [&str; 2]| channel(p) || core.strip_prefix(other).is_some_and(|r| r.starts_with(p[1]));
    if second(["output", "out"]) || k == "vo2" {
        return Says::SecondOutput;
    }
    if second(["input", "in"]) {
        return Says::SecondInput;
    }
    let supply = |p: &str| k.strip_prefix(p).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()) || matches!(r, "i" | "o" | "a" | "d"));
    if has(&["ref", "feedback", "sense", "ground", "emit", "gainset"])
        || is(&["v", "com", "sns", "gnd", "agnd", "dgnd", "vocm", "vfg", "set", "iset", "rset"])
        || k.starts_with("rg")
        || k.starts_with("fb")
        || ["vcc", "vdd", "vee", "vss"].iter().any(|p| supply(p))
    {
        return Says::Needed;
    }
    Says::Nothing
}

/// What each open pin does. None when the vendor model does not work as `f` says on any supply.
pub fn moved(rig: &mut PinRig, f: &Fitted, supplies: &[(f64, f64)]) -> Result<Option<Vec<Does>>, NgFail> {
    let n = f.roles.len();
    let at = |r: &str| f.roles.iter().position(|x| *x == r);
    let (Some(ip), Some(im), Some(out)) = (at("inp"), at("inn"), at("out")) else { return Ok(None) };
    let saved = std::mem::replace(&mut rig.nodes, (0..n).map(|k| format!("p{k}")).collect());
    let mut found = Ok(None);
    // with every open pin open, then with one of them tied: a model that works only so was measured so by the fit (the emitter of an LM311)
    let mut benches: Vec<((f64, f64), Option<(usize, f64)>)> = supplies.iter().map(|s| (*s, None)).collect();
    for s in supplies.iter().take(2) {
        benches.extend(f.open.iter().map(|&k| (*s, Some((k, 0.0)))));
        benches.extend(f.open.iter().map(|&k| (*s, Some((k, s.0)))));
    }
    for (supply, tie) in benches {
        match on_supply(rig, f, (ip, im, out), supply, tie) {
            Ok(None) => {}
            r => {
                found = r;
                break;
            }
        }
    }
    rig.nodes = saved;
    found
}

/// [`moved`] on one supply, with an open pin on a level of its own (`tie`). None: the model does not work there.
fn on_supply(rig: &mut PinRig, f: &Fitted, (ip, im, out): (usize, usize, usize), (vp, vn): (f64, f64), tie: Option<(usize, f64)>) -> Result<Option<Vec<Does>>, NgFail> {
    let mid = 0.5 * (vp + vn);
    // the bench with its input at `vin` and the open pins on `open`: a resistor to ground as in the fits, or a level through MOVE_R
    let bench = |vin: f64, at_mid: bool| {
        let mut src = vec![format!("vmid m 0 dc {mid:e}"), format!("vin xi 0 dc {vin:e}"), format!("rin xi p{ip} 1k")];
        for (k, r) in f.roles.iter().enumerate() {
            if let Some(v) = [("vp", vp), ("vn", vn)].iter().find(|x| x.0 == *r) {
                src.push(format!("vs{k} p{k} 0 dc {:e}", v.1));
            }
        }
        if f.comparator {
            // its output free to switch, with the pull-up of an open collector
            src.extend([format!("rn m p{im} 1k"), format!("vpull vpull 0 dc {vp:e}"), format!("rl p{out} vpull 10k")]);
        } else {
            src.extend([format!("rn p{out} p{im} 1k"), format!("rl p{out} m 10k")]);
        }
        src.extend(f.open.iter().map(|k| if let Some((_, v)) = tie.filter(|t| t.0 == *k) { format!("vtie p{k} 0 dc {v:e}") } else if at_mid { format!("ro{k} p{k} m {MOVE_R:e}") } else { format!("ro{k} p{k} 0 {OPEN_R:e}") }));
        src
    };
    let v = |p: &crate::ng::Plot, k: usize| p.get(&format!("v(p{k})")).cloned();
    // a bench without a solution says nothing; one that stopped ngspice ends the reading
    let mut run = |src: &[String], ana: &str| match rig.run("open pins", src, ana) {
        Ok(p) => Ok(Some(p)),
        Err(e) if e.fatal || rig.dead => Err(e),
        Err(_) => Ok(None),
    };
    let sweep = |src: &str, v0: f64| format!(".dc {src} {:e} {:e} {STEP:e}", v0 - STEP, v0 + 1.01 * STEP);
    // the change of a pin's level for the change of the swept source
    let gain = |p: &crate::ng::Plot, j: usize| v(p, j).map_or(0.0, |x| x.iter().fold(f64::MIN, |m, v| m.max(*v)) - x.iter().fold(f64::MAX, |m, v| m.min(*v))) / (2.0 * STEP);
    let first = |p: &crate::ng::Plot, k: usize| v(p, k).and_then(|x| x.first().copied());
    let mut does = vec![Does::Nothing; f.roles.len()];
    let mut levels: Vec<Vec<f64>> = vec![];
    let mut ground: Vec<usize> = vec![];
    // what the part takes from its positive supply
    let current = |p: &crate::ng::Plot| (0..f.roles.len()).filter(|&k| f.roles[k] == "vp").filter_map(|k| p.get(&format!("i(vs{k})")).and_then(|x| x.first().copied())).sum::<f64>();
    for vin in if f.comparator { vec![mid + 0.1, mid - 0.1] } else { vec![mid] } {
        let src = bench(vin, false);
        let Some(rest) = run(&src, ".op")? else { return Ok(None) };
        let Some(o) = first(&rest, out) else { return Ok(None) };
        if !f.comparator && (o - mid).abs() > 0.1 * (vp - vn) {
            return Ok(None);
        }
        let Some(level) = f.open.iter().map(|&k| first(&rest, k)).collect::<Option<Vec<f64>>>() else { return Ok(None) };
        for (&k, &v0) in f.open.iter().zip(&level) {
            if tie.is_some_and(|t| t.0 == k) {
                // the output goes along with the ground of its own, and not with a shut-down pin
                if run(&src, &sweep("vtie", v0))?.is_some_and(|p| gain(&p, out) > MOVES) {
                    does[k] = Does::Moves;
                    ground.push(k);
                }
                continue;
            }
            let mut s = src.clone();
            s.extend([format!("vmove mv 0 dc {v0:e}"), format!("rmove mv p{k} {MOVE_R:e}")]);
            if run(&s, &sweep("vmove", v0))?.is_some_and(|p| gain(&p, out) > MOVES) && does[k] == Does::Nothing {
                does[k] = Does::Moves;
            }
            // a pin that rests at a supply, with a load to the other one: a trim pin stays about where it was, a floating ground goes along and
            // takes the output or the supply current with it
            let Some(other) = [(vp, vn), (vn, vp)].iter().find(|x| (v0 - x.0).abs() < NEAR).map(|x| x.1) else { continue };
            let mut s = src.clone();
            s.extend([format!("vload ld 0 dc {other:e}"), format!("rload ld p{k} {LOAD_R:e}")]);
            let Some(p) = run(&s, ".op")? else { continue };
            let went = first(&p, k).map_or(0.0, |v| (v - v0).abs());
            let taken = first(&p, out).map_or(0.0, |v| (v - o).abs()) > 0.5 * went || (current(&p) - current(&rest)).abs() > 0.5 * current(&rest).abs();
            if went > NEAR && taken {
                does[k] = Does::Moves;
                ground.push(k);
            } else if does[k] == Does::Moves && !ground.contains(&k) {
                does[k] = Does::Adjusts;
            }
        }
        levels.push([vec![o], level].concat());
    }
    if let [a, b] = levels.as_slice() {
        // the comparator switches between the two inputs; an open pin that switches with it is an output of its own
        if (a[0] - b[0]).abs() < 0.1 * (vp - vn) {
            return Ok(None);
        }
        for (i, &k) in f.open.iter().enumerate() {
            if (a[i + 1] - b[i + 1]).abs() > 1.0 {
                does[k] = Does::Moves;
            }
        }
        return Ok(Some(does));
    }
    if does.contains(&Does::Moves) {
        let p = run(&bench(mid, false), &sweep("vin", mid))?;
        for &k in &f.open {
            if does[k] == Does::Moves && !ground.contains(&k) && p.as_ref().is_some_and(|p| gain(p, k) > 0.5) {
                does[k] = Does::Adjusts;
            }
        }
    }
    // a second amplifier among the open pins: an input moves its output and not the first one's
    if f.open.len() >= 3 {
        for &k in f.open.iter().filter(|&&k| tie.is_none_or(|t| t.0 != k)) {
            let mut s = bench(mid, true);
            s.extend([format!("vmove mv 0 dc {mid:e}"), format!("rmove mv p{k} 100")]);
            let Some(p) = run(&s, &sweep("vmove", mid))? else { continue };
            for &j in f.open.iter().filter(|&&j| j != k && gain(&p, j) > 5.0 && gain(&p, out) < MOVES) {
                (does[k], does[j]) = (Does::Moves, Does::Moves);
            }
        }
    }
    Ok(Some(does))
}

/// The verdict on the open pins, by what each does in the vendor model and, where that was not read (`does`: None), by its name.
pub fn judge(does: Option<&[Does]>, f: &Fitted, pins: &[String], labels: &[String]) -> Verdict {
    let mut out = Verdict::default();
    let label_of = |k: usize| labels.get(k).map_or("", |l| l.as_str());
    let second = f.open.iter().any(|&k| says(label_of(k)) == Says::SecondOutput);
    for &k in &f.open {
        let label = label_of(k);
        let name = if label.is_empty() { pins[k].clone() } else { label.to_string() };
        let says = match says(label) {
            Says::SecondOutput => Says::Needed,
            Says::SecondInput if second => Says::Needed,
            Says::SecondInput => Says::Nothing,
            s => s,
        };
        let why = match (says, does.map(|v| v[k])) {
            (Says::Shutdown, _) => {
                out.shutdown.push(name);
                continue;
            }
            (Says::Needed, Some(Does::Moves | Does::Adjusts)) | (Says::Nothing, Some(Does::Moves)) => "the vendor model's outputs move with it",
            (Says::Needed, Some(Does::Nothing)) => "by its name, nothing moves with it in the vendor model",
            (Says::Needed, None) => "by its name, the vendor model was not read on it",
            _ => {
                out.idle.push(name);
                continue;
            }
        };
        out.needed.get_or_insert(format!("{REFUSED} {name} open, which the part needs: {why}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One amplifier with the inputs `p` and `n` and the output `o`.
    fn amp(p: &str, n: &str, o: &str, i: usize) -> String {
        format!("G{i} 0 x{i} {p} {n} 1m\nR{i} x{i} 0 1meg\nC{i} x{i} 0 10p\nB{i} y{i} 0 V=min(max(V(x{i}),V(VEE)+0.1),V(VCC)-0.1)\nRO{i} y{i} {o} 50\nRI{i} {p} {n} 10meg\n")
    }

    fn verdict(pins: &[&str], map: [usize; 5], body: &str) -> Verdict {
        let pins: Vec<String> = pins.iter().map(|s| s.to_string()).collect();
        let text = format!(".subckt A {}\nRQ VCC VEE 10k\n{body}.ends\n", pins.join(" "));
        let d = super::super::network::tests::deck(&text);
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "A".into(), nodes: vec!["0".into(); pins.len()], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        let f = fitted(None, Some(&json!({ "type": "opamp", "pinmap": map })), pins.len()).unwrap();
        let does = moved(&mut rig, &f, &[(5.0, -5.0)]).unwrap_or_else(|e| panic!("{}", e.message));
        assert!(does.is_some(), "the model does not work on the bench");
        judge(does.as_deref(), &f, &pins, &crate::ic::pin_labels(&[], &pins))
    }

    #[test]
    fn a_pin_the_circuit_needs_is_told_from_one_that_may_stay_open() {
        bs_ngspice::require_ngspice!();
        // a dual op-amp whose second half is open: its output moves with its inputs, whatever the pins are called
        for two in [["OUT2", "IN2-", "IN2+"], ["q1", "q2", "q3"]] {
            let v = verdict(&["OUT", "INN", "INP", "VEE", two[2], two[1], two[0], "VCC"], [2, 1, 0, 7, 3], &[amp("INP", "INN", "OUT", 1), amp(two[2], two[1], two[0], 2)].concat());
            assert!(v.needed.as_ref().is_some_and(|w| w.contains("outputs move with it")), "{v:?}");
        }
        // a feedback pin: the output follows the inputs' difference against it
        for fb in ["FB", "q1"] {
            let v = verdict(&["INP", "INN", "OUT", "VCC", "VEE", fb], [0, 1, 2, 3, 4], &format!("E1 a 0 INP INN 1\nE2 b a {fb} 0 -1\nRF {fb} 0 1meg\n{}", amp("b", "0", "OUT", 1)));
            assert!(v.needed.as_ref().is_some_and(|w| w.contains(&format!("pin {fb} open")) && w.contains("move")), "{v:?}");
        }
        // an offset null pin: 1 kohm to the negative supply, a few millivolts of offset for its 50 mV
        let null = |name: &str| verdict(&["INP", "INN", "OUT", "VCC", "VEE", name], [0, 1, 2, 3, 4], &format!("RN {name} VEE 1k\nGN 0 x1 {name} VEE 1u\n{}", amp("INP", "INN", "OUT", 1)));
        let v = null("NULL1");
        assert_eq!((v.needed.clone(), v.text().as_str()), (None, " Pin NULL1 has no effect in the live view."), "{v:?}");
        assert_eq!(null("q5").needed, None);
        // a compensation pin: the gain node, which follows the output
        let v = verdict(&["INP", "INN", "OUT", "VCC", "VEE", "q8"], [0, 1, 2, 3, 4], "G1 0 x INP INN 20u\nRX x 0 1e9\nRC x q8 1\nE1 y 0 x 0 1\nRO y OUT 50\nRI INP INN 10meg\n");
        assert_eq!((v.needed.clone(), v.idle.len()), (None, 1), "{v:?}");
        // two trim pins with the names of inputs, and no second output (NJU7031)
        let v = verdict(&["INP", "INN", "OUT", "VCC", "VEE", "IN1", "IN2"], [0, 1, 2, 3, 4], &format!("RN IN1 VEE 1k\nRM IN2 VEE 1k\nGN 0 x1 IN1 IN2 1u\n{}", amp("INP", "INN", "OUT", 1)));
        assert_eq!((v.needed.clone(), v.idle.len()), (None, 2), "{v:?}");
        // a shut-down pin the amplifier works with when it is open
        let v = verdict(&["INP", "INN", "OUT", "VCC", "VEE", "SHDN"], [0, 1, 2, 3, 4], &format!("RS SHDN VEE 10meg\n{}", amp("INP", "INN", "OUT", 1)));
        assert_eq!((v.needed.clone(), v.text().as_str()), (None, " Shut-down pin has no effect in the live view."), "{v:?}");
        // a ground of its own nothing moves with: its name decides, and the reason says so
        let v = verdict(&["INP", "INN", "OUT", "VCC", "VEE", "GND"], [0, 1, 2, 3, 4], &format!("RG GND 0 1meg\n{}", amp("INP", "INN", "OUT", 1)));
        assert!(v.needed.as_ref().is_some_and(|w| w.contains("by its name, nothing moves")), "{v:?}");
    }

    #[test]
    fn a_second_output_and_a_floating_ground_of_a_comparator_are_needed() {
        bs_ngspice::require_ngspice!();
        // the complementary output
        assert_eq!(comparator("B2 b 0 V=V(1,2)>0?-4:4\nR2 b 6 100\nB1 a 0 V=V(1,2)>0?4:-4"), Does::Moves);
        // the ground of the output, which the model's current pulls down to the negative supply when it is open
        assert_eq!(comparator("R2 6 5 50k\nB1 a 0 V=V(1,2)>0?4:V(6)"), Does::Moves);
        // the emitter of an open collector output: open, the output does not switch at all
        assert_eq!(comparator("R2 6 0 1e12\nS1 a 6 1 2 SW\n.model SW SW(RON=10 ROFF=1e9 VT=0 VH=0.001)"), Does::Moves);
        // a balance pin at the negative supply
        assert_eq!(comparator("R2 6 5 1k\nB1 a 0 V=V(1,2)+V(6,5)*0.01>0?4:-4"), Does::Nothing);
    }

    /// What pin 6 of a comparator with this body does.
    fn comparator(body: &str) -> Does {
        let pins: Vec<String> = ["1", "2", "3", "4", "5", "6"].iter().map(|s| s.to_string()).collect();
        let d = super::super::network::tests::deck(&format!(".subckt A 1 2 3 4 5 6\nRQ 4 5 10k\n{body}\nR1 a 3 100\nRI 1 2 1meg\n.ends\n"));
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "A".into(), nodes: vec!["0".into(); 6], timeout: std::time::Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        let f = fitted(None, Some(&json!({ "type": "comparator", "pinmap": [0, 1, 2, 3, 4] })), 6).unwrap();
        let does = moved(&mut rig, &f, &[(5.0, -5.0)]).unwrap_or_else(|e| panic!("{}", e.message)).unwrap();
        assert_eq!(judge(Some(&does), &f, &pins, &vec![String::new(); 6]).needed.is_some(), does[5] == Does::Moves);
        does[5]
    }

    #[test]
    fn the_open_pins_of_a_record() {
        // both channels of a dual, and one
        let two = json!({ "type": "multi", "units": [{ "type": "opamp", "pins": [2, 1, 0, 7, 3] }, { "type": "opamp", "pins": [4, 5, 6, 7, 3] }] });
        assert!(fitted(Some(&two), None, 8).unwrap().open.is_empty());
        let one = json!({ "type": "opamp", "pinmap": [2, 1, 0, 7, 3] });
        let f = fitted(None, Some(&one), 8).unwrap();
        assert_eq!((f.open.clone(), f.roles[7], f.roles[0]), (vec![4, 5, 6], "vp", "out"));
        assert!(fitted(Some(&json!({ "type": "res" })), None, 6).is_none());
    }

    #[test]
    fn what_a_pin_name_says() {
        let of = |want: Says, labels: &[&str]| labels.iter().for_each(|l| assert_eq!(says(l), want, "{l}"));
        of(Says::SecondInput, &["+IN2", "IN-2", "/input2_-_", "2IN+", "INB"]);
        of(Says::SecondOutput, &["/output2", "OUTB", "2OUT", "VO2"]);
        of(Says::Needed, &[ "REF", "RG", "RG+", "SENSE", "FB", "GND", "VCC2", "VCCO", "V+", "SET", "FB_1", "EMIT_OUT"]);
        of(Says::Spare, &["TRM8", "COMP", "NC", "NULL", "LEHY", "STROB", "VOS1"]);
        of(Says::Shutdown, &["DisA", "PDBAR", "PD_NOT", "STBY", "SHDN", "MUTE", "SD"]);
        of(Says::Nothing, &["8", "VH", ""]);
        assert_eq!(Verdict { idle: vec!["1".into(), "5".into()], ..Default::default() }.text(), " Pins 1, 5 have no effect in the live view.");
    }
}
