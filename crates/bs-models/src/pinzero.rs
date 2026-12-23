//! A subcircuit pin named `0` (74LV04, INV4093, the Qucs-S ideal filters) is a net of its own. SPICE ties the name to the circuit ground, so the part's ground
//! pin on any other net shorted that net to ground, and two such parts on different grounds shorted them together. The pin becomes `gnd_pin0` inside its own
//! subcircuit; pins connect by position, so nothing outside changes, and with the pin on ground the part is the same.

use crate::deck::Deck;

const NAME: &str = "gnd_pin0";

/// Rename the `0` pins of every subcircuit of `deck`.
pub fn apply(deck: &mut Deck) {
    let mut open: Vec<bool> = vec![];
    let mut n = 0;
    for l in deck.lines.iter_mut() {
        let w = crate::convert::first_lower(l);
        if w == ".subckt" {
            let mut done = false;
            let head = by_token(l, |k, t| {
                done |= t.contains('=') || t.eq_ignore_ascii_case("params:");
                k >= 2 && !done && t == "0"
            });
            open.push(head.is_some());
            if let Some(h) = head {
                *l = h;
                n += 1;
            }
        } else if w == ".ends" {
            open.pop();
        } else if open.last() == Some(&true) {
            if let Some(t) = card(l) {
                *l = t;
            }
        }
    }
    if n > 0 {
        deck.compat.insert("pin named 0".to_string(), n);
    }
}

/// `l` with the tokens `pick` chooses (index, text) replaced; blanks and bracket groups stay as they are.
fn by_token(l: &str, mut pick: impl FnMut(usize, &str) -> bool) -> Option<String> {
    let mut out = String::with_capacity(l.len() + 16);
    let mut hit = false;
    let mut k = 0;
    let mut rest = l;
    while !rest.is_empty() {
        let sep = |c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',');
        let a = rest.find(|c| !sep(c)).unwrap_or(rest.len());
        out.push_str(&rest[..a]);
        rest = &rest[a..];
        let b = rest.find(sep).unwrap_or(rest.len());
        if b == 0 {
            break;
        }
        if pick(k, &rest[..b]) {
            out.push_str(NAME);
            hit = true;
        } else {
            out.push_str(&rest[..b]);
        }
        k += 1;
        rest = &rest[b..];
    }
    hit.then_some(out)
}

/// One element card: the `0` of its node positions and of the `V(...)` in its expressions.
fn card(l: &str) -> Option<String> {
    let toks: Vec<String> = l.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',')).filter(|t| !t.is_empty()).map(|t| t.to_ascii_lowercase()).collect();
    let c = toks.first()?.chars().next()?;
    // `E1 a b c d gain`: two control nodes; anything else at that place is a keyword or an expression
    let plain = |t: Option<&String>| t.is_some_and(|t| !t.contains(['=', '{']) && !matches!(t.as_str(), "value" | "poly" | "table" | "laplace" | "freq"));
    // (first, last) token of the node positions
    let nodes: Vec<(usize, usize)> = match c {
        'r' | 'c' | 'l' | 'v' | 'i' | 'd' | 'b' | 'f' | 'h' | 'w' => vec![(1, 2)],
        'q' | 'j' | 'z' => vec![(1, 3)],
        'm' | 's' | 't' | 'o' => vec![(1, 4)],
        'e' | 'g' => {
            if toks.get(3).map(String::as_str) == Some("poly") {
                let n = toks.get(4).and_then(|t| t.parse::<usize>().ok()).unwrap_or(1);
                vec![(1, 2), (5, 4 + 2 * n)]
            } else if plain(toks.get(3)) {
                vec![(1, 4)]
            } else {
                vec![(1, 2)]
            }
        }
        'x' => {
            let end = toks.iter().position(|t| t.contains('=') || t == "params:").unwrap_or(toks.len());
            vec![(1, end.saturating_sub(2))]
        }
        _ => return None,
    };
    let moved = by_token(l, |k, t| t == "0" && nodes.iter().any(|&(a, b)| k >= a && k <= b));
    let l2 = moved.as_deref().unwrap_or(l);
    let volts = volts(l2);
    volts.or(moved)
}

/// The `0` arguments of every `V(a)` / `V(a,b)`.
fn volts(l: &str) -> Option<String> {
    let b = l.as_bytes();
    let mut out = String::with_capacity(l.len() + 16);
    let mut hit = false;
    let mut i = 0;
    let mut from = 0;
    while i < b.len() {
        let word = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || matches!(b[i - 1], b'_' | b'.'));
        if word && b[i].eq_ignore_ascii_case(&b'v') && b.get(i + 1) == Some(&b'(') {
            if let Some(e) = l[i + 2..].find(')') {
                let args = &l[i + 2..i + 2 + e];
                if !args.contains('(') && args.split(',').any(|a| a.trim() == "0") {
                    out.push_str(&l[from..i + 2]);
                    out.push_str(&args.split(',').map(|a| if a.trim() == "0" { NAME } else { a }).collect::<Vec<_>>().join(","));
                    from = i + 2 + e;
                    hit = true;
                }
                i += 2 + e;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&l[from..]);
    hit.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_named_0_is_renamed_where_it_is_a_node_only() {
        let mut d = Deck::default();
        for l in [
            ".SUBCKT LV 2 3 1 0 PARAMS: T=0",
            "X1 2 3 1 0 INV2",
            "R1 1 0 0",
            "V1 5 0 0 AC 0",
            "E1 6 0 5 0 0",
            "E2 7 0 VALUE={V(5,0)*0+V(0,2)-V(0)}",
            "E3 8 0 POLY(2) (5,0) (6,0) 0 1 0",
            "Q1 1 2 0 QX 0",
            ".ends",
            ".subckt INV2 2 3 80 90",
            "R1 80 0 1k",
            ".ends",
        ] {
            d.push(l, None);
        }
        apply(&mut d);
        assert_eq!(
            d.lines,
            [
                ".SUBCKT LV 2 3 1 gnd_pin0 PARAMS: T=0",
                "X1 2 3 1 gnd_pin0 INV2",
                "R1 1 gnd_pin0 0",
                "V1 5 gnd_pin0 0 AC 0",
                "E1 6 gnd_pin0 5 gnd_pin0 0",
                "E2 7 gnd_pin0 VALUE={V(5,gnd_pin0)*0+V(gnd_pin0,2)-V(gnd_pin0)}",
                "E3 8 gnd_pin0 POLY(2) (5,gnd_pin0) (6,gnd_pin0) 0 1 0",
                "Q1 1 2 gnd_pin0 QX 0",
                ".ends",
                ".subckt INV2 2 3 80 90",
                "R1 80 0 1k",
                ".ends",
            ]
        );
        assert_eq!(d.compat.get("pin named 0"), Some(&1));
    }
}
