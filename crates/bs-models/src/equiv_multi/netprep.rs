//! Cards the network translator has no part for, written as cards it has. Each rule is an identity of the circuit, so the bench beside the vendor model stays
//! the judge:
//! - `I(E1)`, `I(L2)`, `I(D1)`: a 0 V source in series with that element carries its current; the expression reads the source.
//! - `W a b Vc model` (switch on a current): `H` turns the current into a voltage on a node of its own, `S` with the same thresholds reads it.
//! - `K L1 L2 k`: each winding gets the other's voltage M di/dt in series, from the other's current through a grounded inductor M = k sqrt(L1 L2).
//! - `I a b PULSE(..)`, `SIN`, `PWL`, `EXP`: the same time function as a V source, and a transconductance of 1.
//! - `R a b 1 TC 840U 2.7U`: temperature coefficients without `=`; they do nothing at the 27 C the bench runs at.
//! - `E a b VOL='..'`, `G a b CUR='..'`: HSPICE's names for `VALUE=`.
//! - `POLY(2)(a,b)(c,d)`: the groups come apart. `T .. F= NL=`: TD = NL / F.
//! - Run cards inside a subcircuit (`.backanno`, `.meas`, `.opt`, `.save`): dropped. `.params` is `.param`.

use std::collections::{HashMap, HashSet};

use crate::deck::inst_tokens;

/// The logical lines of a deck with the rules applied, one `.subckt` body at a time.
pub(super) fn apply(lines: Vec<String>) -> Vec<String> {
    let models = switch_models(&lines);
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    // a body with its nested definitions left out: those are bodies of their own
    let mut stack: Vec<Vec<String>> = vec![];
    for l in lines {
        let w = word(&l);
        if w == ".subckt" {
            stack.push(vec![l]);
        } else if w == ".ends" && !stack.is_empty() {
            let mut b = body(stack.pop().unwrap(), &models);
            b.push(l);
            match stack.last_mut() {
                Some(up) => up.extend(b.into_iter().map(|x| format!("\u{1}{x}"))),
                None => out.extend(b),
            }
        } else if let Some(b) = stack.last_mut() {
            b.push(l);
        } else {
            out.push(l);
        }
    }
    out.extend(stack.into_iter().flatten());
    out.into_iter().map(|l| l.trim_start_matches('\u{1}').to_string()).collect()
}

fn word(l: &str) -> String {
    l.split_whitespace().next().unwrap_or("").to_ascii_lowercase()
}

/// The current switch models of the deck: name to its voltage switch card's text after the name.
fn switch_models(lines: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for l in lines.iter().filter(|l| word(l) == ".model") {
        let mut it = l.splitn(3, char::is_whitespace);
        let (Some(_), Some(name), Some(rest)) = (it.next(), it.next(), it.next()) else { continue };
        let rest = rest.trim();
        let low = rest.to_ascii_lowercase();
        let (ty, on, names): (&str, usize, &[(&str, &str)]) = if low.starts_with("iswitch") {
            ("VSWITCH", 7, &[("ion", "von"), ("ioff", "voff")])
        } else if low.starts_with("csw") {
            ("SW", 3, &[("it", "vt"), ("ih", "vh")])
        } else {
            continue;
        };
        let mut body = rename_keys(&rest[on..], names);
        // PSpice's defaults differ between the two switches: ION is 1 mA, VON is 1 V
        if ty == "VSWITCH" && !has_key(&body, "von") {
            body = format!(" (von=1m {})", body.trim().trim_start_matches('(').trim_end_matches(')'));
        }
        out.insert(name.to_ascii_lowercase(), format!("{ty}{}{body}", if body.starts_with([' ', '(']) { "" } else { " " }));
    }
    out
}

fn has_key(s: &str, key: &str) -> bool {
    let low = s.to_ascii_lowercase();
    low.match_indices(key).any(|(i, _)| edge(&low, i, key.len()) && low[i + key.len()..].trim_start().starts_with('='))
}

/// Whether `low[i..i + n]` is a word of its own.
fn edge(low: &str, i: usize, n: usize) -> bool {
    let c = |x: Option<&u8>| x.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
    let b = low.as_bytes();
    !(i > 0 && c(b.get(i - 1))) && !c(b.get(i + n))
}

fn rename_keys(s: &str, names: &[(&str, &str)]) -> String {
    let mut out = s.to_string();
    for (from, to) in names {
        let low = out.to_ascii_lowercase();
        if let Some((i, _)) = low.match_indices(from).find(|(i, _)| edge(&low, *i, from.len()) && low[i + from.len()..].trim_start().starts_with('=')) {
            out.replace_range(i..i + from.len(), to);
        }
    }
    out
}

/// The elements whose current an expression of `body` reads, as `i(name)`.
fn read_currents(body: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for l in body.iter().filter(|l| matches!(word(l).as_bytes().first(), Some(b'b' | b'e' | b'g'))) {
        let low = l.to_ascii_lowercase();
        for (i, _) in low.match_indices('i') {
            let rest = low[i + 1..].trim_start();
            if edge(&low, i, 1) && rest.starts_with('(') {
                if let Some(e) = rest.find(')') {
                    out.insert(rest[1..e].trim().to_string());
                }
            }
        }
    }
    out
}

/// One subcircuit body; its first line is the `.subckt` card.
fn body(b: Vec<String>, models: &HashMap<String, String>) -> Vec<String> {
    let read = read_currents(&b);
    let card = |l: &str| -> Option<Vec<String>> { (l.starts_with(|c: char| c.is_ascii_alphabetic())).then(|| inst_tokens(l)) };
    let elements: HashMap<String, Vec<String>> = b.iter().skip(1).filter_map(|l| card(l)).filter(|t| t.len() > 3).map(|t| (t[0].to_ascii_lowercase(), t)).collect();
    // the elements that get a 0 V source: not V sources, nor current sources with an expression (the translator writes those out)
    let sensed: HashSet<&String> = read
        .iter()
        .filter(|n| {
            elements.get(*n).is_some_and(|t| match n.as_bytes()[0] {
                b'e' | b'l' | b'r' | b'c' | b'd' | b'h' | b'f' | b'i' => true,
                b'b' => t[3].to_ascii_lowercase().starts_with('v'),
                b'g' => !t[3].to_ascii_lowercase().starts_with("value") && !t[3].starts_with('{'),
                _ => false,
            })
        })
        .collect();
    let (coupled, extra) = couplings(&b, &elements);
    let mut used: Vec<String> = vec![];
    let mut out: Vec<String> = Vec::with_capacity(b.len() + 8);
    for (k, l) in b.into_iter().enumerate() {
        if k == 0 || l.starts_with('\u{1}') {
            out.push(l);
            continue;
        }
        let w = word(&l);
        if let Some(d) = w.strip_prefix('.') {
            match d {
                "backanno" | "meas" | "measure" | "opt" | "save" | "probe" | "print" | "plot" | "tran" | "ac" | "dc" | "op" | "step" | "noise" => {}
                "params" => out.push(format!(".param{}", &l[l.find(char::is_whitespace).unwrap_or(l.len())..])),
                _ => out.push(l),
            }
            continue;
        }
        let Some(mut t) = card(&l).filter(|t| t.len() > 3) else {
            if w.starts_with('k') && coupled.1.contains(&w) {
                continue;
            }
            out.push(l);
            continue;
        };
        if w.starts_with('k') && coupled.1.contains(&w) {
            continue;
        }
        let mut changed = false;
        match w.as_bytes()[0] {
            b'r' => {
                if let Some(i) = t.iter().skip(3).position(|x| x.eq_ignore_ascii_case("tc")).map(|i| i + 3).filter(|i| *i > 3 && t[i + 1..].iter().all(|x| crate::text::spice_num(x).is_some())) {
                    t.truncate(i);
                    changed = true;
                }
            }
            b'i' => {
                let cards = current_source(&t);
                if let Some((v, g)) = cards {
                    out.push(v);
                    t = inst_tokens(&g);
                    changed = true;
                }
            }
            b'e' | b'g' => {
                let low = t[3].to_ascii_lowercase();
                if let Some(e) = low.strip_prefix("vol=").or_else(|| low.strip_prefix("cur=")).map(|e| t[3][t[3].len() - e.len()..].to_string()) {
                    let mut e = vec![e];
                    e.extend(t.drain(4..));
                    let e = e.join(" ");
                    t[3] = format!("VALUE={{{}}}", e.trim().trim_matches(['\'', '"']));
                    changed = true;
                } else if low.starts_with("poly") && low.contains(")(") {
                    t = inst_tokens(&t.join(" ").replace(")(", ") ("));
                    changed = true;
                }
            }
            b't' => {
                if let Some(x) = line_delay(&t) {
                    t = x;
                    changed = true;
                }
            }
            b'w' => {
                let model = t.get(4).map(|m| m.to_ascii_lowercase()).unwrap_or_default();
                if models.contains_key(&model) {
                    let c = format!("{w}_ctl");
                    out.push(format!("H{c} {c} 0 {} 1", t[3]));
                    t = vec![format!("S{w}"), t[1].clone(), t[2].clone(), c, "0".into(), format!("{model}_volt")];
                    used.push(model);
                    changed = true;
                }
            }
            _ => {}
        }
        if let Some(n) = coupled.0.get(&w) {
            // the winding ends at the sources of its mutual voltages
            t[2] = n.clone();
            changed = true;
        }
        let name = w.clone();
        if sensed.contains(&name) || coupled.0.contains_key(&name) {
            out.push(format!("Vsns_{name} {} sns_{name} 0", t[1]));
            t[1] = format!("sns_{name}");
            changed = true;
        }
        let mut l = if changed { t.join(" ") } else { l };
        if !sensed.is_empty() && matches!(w.as_bytes()[0], b'b' | b'e' | b'g') {
            l = read_sources(&l, &sensed);
        }
        out.push(l);
    }
    out.extend(extra);
    used.sort_unstable();
    used.dedup();
    for m in used {
        out.push(format!(".model {m}_volt {}", models[&m]));
    }
    out
}

/// `i(E1)` as `i(Vsns_E1)` for the elements in `sensed`.
fn read_sources(l: &str, sensed: &HashSet<&String>) -> String {
    let low = l.to_ascii_lowercase();
    let mut out = l.to_string();
    let hits: Vec<(usize, usize, String)> = low
        .match_indices('i')
        .filter_map(|(i, _)| {
            let open = i + 1 + low[i + 1..].len() - low[i + 1..].trim_start().len();
            let e = low[open..].strip_prefix('(')?.find(')')?;
            let name = low[open + 1..open + 1 + e].trim().to_string();
            (edge(&low, i, 1) && sensed.contains(&name)).then_some((open + 1, open + 1 + e, name))
        })
        .collect();
    for (a, b, n) in hits.into_iter().rev() {
        out.replace_range(a..b, &format!("Vsns_{n}"));
    }
    out
}

/// A current source with a time function: (its V source, the transconductance). `AC 0` and `DC` go where they do nothing.
fn current_source(t: &[String]) -> Option<(String, String)> {
    let mut rest: Vec<String> = t[3..].to_vec();
    let fun = |x: &String| ["pulse", "sin", "sine", "pwl", "exp"].contains(&x.to_ascii_lowercase().split('(').next().unwrap_or(""));
    if !rest.iter().any(fun) {
        // `DC 8e-005 AC 0 0`: the AC part is not a bias
        let k = rest.iter().position(|x| x.eq_ignore_ascii_case("ac"))?;
        rest.truncate(k);
        let v = rest.join(" ");
        return (!rest.is_empty()).then(|| (format!("Viac_{0} iac_{0} 0 {v}", t[0]), format!("{} {} {} iac_{} 0 1", gname(&t[0]), t[1], t[2], t[0])));
    }
    let rest: Vec<String> = rest.into_iter().map(|x| if x.len() >= 4 && x[..4].eq_ignore_ascii_case("sine") { format!("sin{}", &x[4..]) } else { x }).collect();
    Some((format!("Vfun_{0} fun_{0} 0 {1}", t[0], rest.join(" ")), format!("{} {} {} fun_{} 0 1", gname(&t[0]), t[1], t[2], t[0])))
}

fn gname(i: &str) -> String {
    format!("Gsrc_{i}")
}

/// A line given by its frequency: `F=` and `NL=` (0.25 without it) as `TD=`; `IC=` goes.
fn line_delay(t: &[String]) -> Option<Vec<String>> {
    let kv = |k: &str| t.iter().skip(5).find_map(|x| x.split_once('=').filter(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim_matches(['{', '}']).to_string()));
    let f = kv("f")?;
    let mut out: Vec<String> = t[..5].to_vec();
    out.push(format!("Z0={}", kv("z0").or_else(|| kv("zo")).map(|z| format!("{{{z}}}"))?));
    out.push(format!("TD={{({})/({f})}}", kv("nl").unwrap_or("0.25".into())));
    Some(out)
}

type Coupled = (HashMap<String, String>, HashSet<String>);

/// The windings that K cards couple (name to the node their mutual voltages start at), the K cards written out, and the new cards.
fn couplings(b: &[String], el: &HashMap<String, Vec<String>>) -> (Coupled, Vec<String>) {
    let mut end: HashMap<String, String> = HashMap::new();
    let mut last: HashMap<String, String> = HashMap::new();
    let mut done = HashSet::new();
    let mut extra: Vec<String> = vec![];
    for l in b.iter().skip(1).filter(|l| l.starts_with(['k', 'K'])) {
        let t = inst_tokens(l);
        let name = t[0].to_ascii_lowercase();
        // K L1 L2 [L3 ..] k; a core model after the coefficient is another device
        let ls: Vec<String> = t[1..].iter().map(|x| x.to_ascii_lowercase()).take_while(|x| x.starts_with('l') && el.contains_key(x)).collect();
        let value = |x: &String| -> Option<String> {
            let c = &el[x];
            (c.len() == 4 && !c[3].contains('=')).then(|| c[3].trim_matches(['{', '}']).to_string())
        };
        if ls.len() < 2 || t.len() != ls.len() + 2 || ls.iter().any(|x| value(x).is_none()) {
            continue;
        }
        let k = t[t.len() - 1].trim_matches(['{', '}']).to_string();
        for i in 0..ls.len() {
            for j in i + 1..ls.len() {
                let m = format!("{{({k})*sqrt(({})*({}))}}", value(&ls[i]).unwrap(), value(&ls[j]).unwrap());
                for (x, y) in [(&ls[i], &ls[j]), (&ls[j], &ls[i])] {
                    let n = format!("mut_{name}_{x}_{y}");
                    end.entry(x.clone()).or_insert_with(|| n.clone());
                    // the chain of this winding: its last node so far goes on to this source
                    if let Some(p) = last.insert(x.clone(), n.clone()) {
                        extra.push(format!("E{p} {p} {n} v{p} 0 1"));
                    }
                    extra.push(format!("Fv{n} 0 v{n} Vsns_{y} 1"));
                    extra.push(format!("Lv{n} v{n} 0 {m}"));
                }
            }
        }
        done.insert(name);
    }
    let mut tails: Vec<(String, String)> = last.into_iter().collect();
    tails.sort_unstable();
    for (x, p) in tails {
        extra.push(format!("E{p} {p} {} v{p} 0 1", el[&x][2]));
    }
    ((end, done), extra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &str) -> Vec<String> {
        apply(t.lines().map(str::to_string).collect())
    }

    #[test]
    fn the_current_of_any_element_is_read_from_a_0_v_source_in_series() {
        let o = run(".subckt a 1 2\nE1 1 2 3 0 2\nG2 1 2 value={i(E1)*I( e1 )+i(V3)}\nV3 3 0 1\n.ends");
        assert_eq!(o, [".subckt a 1 2", "Vsns_e1 1 sns_e1 0", "E1 sns_e1 2 3 0 2", "G2 1 2 value={i(Vsns_e1)*I(Vsns_e1)+i(V3)}", "V3 3 0 1", ".ends"]);
        // nothing to do: the lines stay as they are, an inner definition too
        let same = ".subckt a 1 2\nG1 1 2 value={V(1)*2}\n.subckt b 1\nR1 1 0 1k\n.ends\nE2 1 0 value={i(G1)}\n.ends\n.model q npn";
        assert_eq!(run(same).join("\n"), same);
    }

    #[test]
    fn a_current_switch_is_a_voltage_switch_on_the_sources_current() {
        let o = run(".subckt a 1 2\nW1 1 2 Vs SSR\nVs 1 0 0\n.model SSR CSW(Ron=18 It=0.5m Ih=0.1m)\n.ends");
        assert!(o.contains(&"Hw1_ctl w1_ctl 0 Vs 1".to_string()) && o.contains(&"Sw1 1 2 w1_ctl 0 ssr_volt".to_string()), "{o:?}");
        assert!(o.contains(&".model ssr_volt SW(Ron=18 vt=0.5m vh=0.1m)".to_string()), "{o:?}");
        assert!(run(".subckt a 1 2\nW1 1 2 Vs m\n.model m ISWITCH (RON=1 IOFF=0)\n.ends").iter().any(|l| l.contains("VSWITCH (von=1m RON=1 voff=0)")));
    }

    #[test]
    fn two_coupled_inductors_get_each_others_voltage() {
        let o = run(".subckt t 1 2 3 4 params: k=0.9\nL1 1 2 1m\nL2 3 4 {4*lp}\nK1 L1 L2 {k}\n.ends");
        for l in ["Vsns_l1 1 sns_l1 0", "L1 sns_l1 mut_k1_l1_l2 1m", "Emut_k1_l1_l2 mut_k1_l1_l2 2 vmut_k1_l1_l2 0 1", "Fvmut_k1_l1_l2 0 vmut_k1_l1_l2 Vsns_l2 1", "Lvmut_k1_l1_l2 vmut_k1_l1_l2 0 {(k)*sqrt((1m)*(4*lp))}"] {
            assert!(o.contains(&l.to_string()), "{l}: {o:?}");
        }
        assert!(!o.iter().any(|l| l.starts_with("K1")));
        // three windings on one card: every pair
        assert_eq!(run(".subckt t 1 2\nL1 1 0 1\nL2 2 0 1\nL3 3 0 1\nK1 L1 L2 L3 1\n.ends").iter().filter(|l| l.starts_with("Fv")).count(), 6);
    }

    #[test]
    fn sources_lines_and_run_cards_read() {
        let o = run(".subckt a 1 2\nI1 1 2 PULSE(0 1 0 1n 1n 1u 2u)\nI2 1 2 dc 8e-5 ac 0 0\nR1 1 2 1 TC 840U 2.7U\nE1 1 0 VOL='2*V(1,2)'\nG5 1 2 POLY(2)(1,2)(2,1) 1 2 3\nT3 1 0 2 0 Z0=35 F={F} NL=0.25 IC=0, 0, 0, 0\n.backanno\n.params x=1\n.ends");
        assert_eq!(
            o,
            [
                ".subckt a 1 2",
                "Vfun_I1 fun_I1 0 PULSE(0 1 0 1n 1n 1u 2u)",
                "Gsrc_I1 1 2 fun_I1 0 1",
                "Viac_I2 iac_I2 0 dc 8e-5",
                "Gsrc_I2 1 2 iac_I2 0 1",
                "R1 1 2 1",
                "E1 1 0 VALUE={2*V(1,2)}",
                "G5 1 2 POLY(2) (1,2) (2,1) 1 2 3",
                "T3 1 0 2 0 Z0={35} TD={(0.25)/(F)}",
                ".param x=1",
                ".ends"
            ]
        );
    }
}
