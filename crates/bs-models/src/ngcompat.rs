//! ngspice-compatibility fixes of vendor text that ngspice *runs* but reads differently from LTspice / PSpice, so the
//! raw deck simulates the wrong device without any error (model audit 2026-10-31, agent A). Applied to every extracted
//! deck ([`crate::deck::closure`]), so the raw path, the converter and validation all see the same text. Rule ids
//! are recorded in [`crate::deck::Deck::compat`].
//!
//! - `ideal D Roff`: an LTspice ideal-diode card that sets `Ron` (or `Vfwd` / `Vrev` / `Epsilon`) but not `Roff` (Diotec TVS / zener macros:
//!   `.model DIObl D(Ron=.1m)`). LTspice's off resistance defaults to 1/Gmin; ngspice takes it as Ron, so the
//!   "blocking" diode conducts both ways (P4SMAJ10CA broke down at 0.48 V instead of 11.1 V). `Roff=1e12` is added.
//! - `D (area)`: PSpice area factor in parentheses on a D / Q / J instance (`D1 ANO 1 DMOD (0.24404)`, Vishay / IR
//!   microcap macros); ngspice misreads it (80CPQ020: 1.25 V at 1 mA). Written plainly.
//! - `A unit letter`: a current parameter with the unit letter `A` (`IS=1.94E-04A`). PSpice and LTspice ignore
//!   unit letters; ngspice reads `a` as atto (1e-18). Dropped on current parameters of `.model` cards, except in
//!   HSPICE files (where `a` is atto too).
//! - `source A unit`: a number with the unit letter `A` in a V / I source value (`I1 0 AOUT DC 1Adc`, Vishay NTC
//!   macros). LTspice and PSpice ignore the letter, ngspice reads `1A` as 1e-18 and the macro's 1 A drive vanishes.
//!   The letter is dropped (`DC 1`), except in HSPICE files.
//! - `param A unit` / `expression A unit` (AT1, 21 Nov 2026): the same ampere letters on a `.param`, `.subckt ...
//!   params:` or X-line parameter value (`Itm=17a`, `iClC=10A`, `I=50A`, `Ah=0.6Ah`) and on a number inside a `{...}`
//!   expression or a B source's `V=` / `I=` expression (`max(-5A, min(5A, V(SS)))`, `{CLAMP*1A}`). ngspice reads them
//!   as atto there too (its numparam and B-source parser, every compatibility mode), PSpice 23.1 reads `1A`, `1a`,
//!   `1Amp`, `1Ah` as 1 in every one of these places (and in `.MODEL`, R values and source values).
//!
//! Ampere letters are `A`, `Adc`, `Aac`, `Amp`, `Amps`, `Ah` in any case. One exception keeps ngspice's atto: a lone
//! lower-case `a` right after a plain number (no exponent) on a card that writes no unit letter on any other number,
//! the engineering notation of model generators (`IS=991.093a N=980.509m ... BV=1T`, Vishay VGSOT 2025; `ISE=400.0a`
//! beside `IS=1.750f`, CPH6003A). Read as amperes, VGSOT05 has IS = 991 A (1.4 mV at 1 A forward, 1 uV at 1 mA reverse,
//! the datasheet 1.0-1.2 V and 6-8 V); read as atto it gives 0.942 V and 6.68 V. A card with units on its other
//! numbers (`Vdrm=400v Ih=40ma ... Itm=17a`, ON Semi triacs) writes amperes in lower case: those are dropped.
//! - `Diotec Vz offset`: Diotec zener macros (`params: Vznom=.. Iztest=.. Rzj=..`) set `Bv={Vznom*..}` with
//!   `Rs={Rzj}`, so V(Iztest) = Vznom + Iztest*Rzj in every simulator (MM3Z3V3: 3.73 V instead of 3.3 V at 5 mA,
//!   datasheet 3.1-3.5 V). The breakdown becomes `Bv={(Vznom-Iztest*Rzj)*..}`.
//! - `GND pin`: a subcircuit pin named `GND` is a net of its own, not the circuit ground (BU42xx, NCP1351).
//! - `switch thresholds`: a VSWITCH or ISWITCH card without one of its two thresholds corrupts ngspice's heap and ends the
//!   process (ROHM BD48xx, BD52xx detectors), without both the run stops. The PSpice defaults are written out.
//! - `own VT`: in its LTspice / PSpice compatibility ngspice puts the thermal voltage for every word `vt` of an expression, also
//!   where the model has a parameter of that name (`.param VT = .7` in TI's logic gates, `Vt=` in LTspice relays): a 5 V relay
//!   threshold became 26 mV and SN74AUC1G126 drew 0.79 mA at mid-supply for 0.03 mA. LTspice has no `vt` of its own. The
//!   parameter becomes `vt_own` in the subcircuits that have it.

use crate::deck::Deck;

/// Current parameters of `.model` cards (`ik`: the SPICE2 name of IKF, a BJT alias in ngspice).
const CURRENT_KEYS: &[&str] = &["is", "isr", "ibv", "ibvl", "ikf", "ik", "ikr", "ise", "isc", "iss", "js", "jsw", "itf", "irb"];

/// A subcircuit pin named `GND` is a net of its own. ngspice 47 ties it to the circuit ground (measured, 1 V behind 1 kOhm,
/// 1 kOhm in the part, 1 kOhm from its pin to ground: 0 V on the pin, not 0.333 V): every such pin in native mode, and in
/// `ltpsa` mode, the vendor's own text, when the part hands it to a subcircuit DEFINED INSIDE its own `.subckt` (495 parts
/// of the catalogue have that shape, 486 of them ROHM detectors). A block defined outside is fine there. A model that names
/// node 0 itself still needs its ground pin at 0 V. The pin becomes
/// `gnd_loc` inside its own subcircuit; pins connect by position, so nothing outside changes.
fn separate_gnd_pins(d: &mut Deck) -> bool {
    let mut open: Vec<bool> = vec![];
    let mut any = false;
    for l in d.lines.iter_mut() {
        let w = crate::convert::first_lower(l);
        if w == ".subckt" {
            let own = l.split_whitespace().skip(2).take_while(|t| !t.contains('=') && !t.eq_ignore_ascii_case("params:")).any(|t| t.eq_ignore_ascii_case("gnd"));
            open.push(own);
            any |= own;
        }
        if open.last() == Some(&true) && !w.starts_with('*') && !w.starts_with(".param") && !w.starts_with(".model") {
            *l = rename_gnd_word(l);
        }
        if w == ".ends" {
            open.pop();
        }
    }
    any
}

/// The word `gnd` of a card as `gnd_loc`, but not the name of a `GND=...` parameter.
pub(crate) fn rename_gnd_word(l: &str) -> String {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '#';
    let c: Vec<char> = l.chars().collect();
    let mut out = String::with_capacity(l.len() + 8);
    let mut i = 0;
    while i < c.len() {
        let hit = i + 3 <= c.len()
            && c[i..i + 3].iter().collect::<String>().eq_ignore_ascii_case("gnd")
            && (i == 0 || !(is_word(c[i - 1]) || c[i - 1] == '.'))
            && (i + 3 == c.len() || !is_word(c[i + 3]))
            && c[i + 3..].iter().find(|x| !x.is_whitespace()) != Some(&'=');
        if hit {
            out.push_str("gnd_loc");
            i += 3;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// The parameter `vt` of a model as `vt_own`, in the subcircuits that declare it and those defined inside them, or everywhere when
/// the deck declares it outside a subcircuit. An undeclared `vt` stays the simulator's thermal voltage, a node `vt` keeps its name.
fn own_thermal_voltage(d: &mut Deck) -> bool {
    let word = |l: &str| first_vt(l, 0).is_some();
    if !d.lines.iter().any(|l| word(l)) {
        return false;
    }
    // subcircuits whose header has the parameter (an X line sets it), and the line ranges it is known in
    let mut header: std::collections::HashSet<String> = Default::default();
    let mut known = vec![false; d.lines.len()];
    let mut open: Vec<(usize, bool)> = vec![];
    let mut everywhere = false;
    for (k, l) in d.lines.iter().enumerate() {
        match crate::convert::first_lower(l).as_str() {
            ".subckt" => {
                let own = vt_words(l).into_iter().any(|i| is_key(l, i));
                if own {
                    header.extend(l.split_whitespace().nth(1).map(str::to_ascii_lowercase));
                }
                open.push((k, own));
            }
            ".ends" => {
                if let Some((from, true)) = open.pop() {
                    known[from..=k].fill(true);
                }
            }
            ".param" if vt_words(l).into_iter().any(|i| is_key(l, i)) => match open.last_mut() {
                Some(o) => o.1 = true,
                None => everywhere = true,
            },
            _ => {}
        }
    }
    for (from, own) in open {
        if own {
            known[from..].fill(true);
        }
    }
    let mut any = false;
    for (k, l) in d.lines.iter_mut().enumerate() {
        let here = everywhere || known[k];
        let first = crate::convert::first_lower(l);
        let hit: Vec<usize> = match first.as_str() {
            w if w.starts_with('*') => vec![],
            ".param" | ".func" if here => vt_words(l),
            ".subckt" => vt_words(l).into_iter().filter(|&i| is_key(l, i) || (here && in_braces(l, i))).collect(),
            w if w.starts_with('x') => {
                let sets = crate::deck::x_subckt_name(l).is_some_and(|n| header.contains(&n.to_ascii_lowercase()));
                vt_words(l).into_iter().filter(|&i| if in_braces(l, i) { here } else { sets && is_key(l, i) }).collect()
            }
            w if w.starts_with('b') && here => {
                let eq = l.find('=').unwrap_or(l.len());
                vt_words(l).into_iter().filter(|&i| i > eq && !is_key(l, i)).collect()
            }
            _ if here => vt_words(l).into_iter().filter(|&i| in_braces(l, i)).collect(),
            _ => vec![],
        };
        for i in hit.into_iter().rev() {
            l.replace_range(i..i + 2, "vt_own");
            any = true;
        }
    }
    any
}

/// The next word `vt` of `l` from byte `from`, any case.
fn first_vt(l: &str, from: usize) -> Option<usize> {
    let b = l.as_bytes();
    let part = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'#' | b'.' | b':');
    (from..b.len().saturating_sub(1)).find(|&i| b[i..i + 2].eq_ignore_ascii_case(b"vt") && (i == 0 || !part(b[i - 1])) && !b.get(i + 2).is_some_and(|c| part(*c)))
}

/// Every word `vt` of a card that is no node in a `V(...)` or `I(...)` and no function call.
fn vt_words(l: &str) -> Vec<usize> {
    let probes = probe_spans(l);
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = first_vt(l, from) {
        from = i + 2;
        if l.as_bytes().get(i + 2) != Some(&b'(') && !probes.iter().any(|p| (p.0..p.1).contains(&i)) {
            out.push(i);
        }
    }
    out
}

/// The word at `i` is the name in a `name=value` (not a comparison `==`).
fn is_key(l: &str, i: usize) -> bool {
    let rest = l[i + 2..].trim_start();
    rest.starts_with('=') && !rest.starts_with("==") && !in_braces(l, i)
}

/// Byte `i` lies in a `{...}` or `'...'` expression.
fn in_braces(l: &str, i: usize) -> bool {
    let before = &l[..i];
    before.matches('{').count() > before.matches('}').count() || before.matches('\'').count() % 2 == 1
}

/// Apply every rule to `deck` (dialect of the root file: "pspice", "ltspice", "hspice" or "generic").
pub fn apply(deck: &mut Deck, dialect: &str) {
    if separate_gnd_pins(deck) {
        *deck.compat.entry("GND pin".to_string()).or_insert(0) += 1;
    }
    if own_thermal_voltage(deck) {
        *deck.compat.entry("own VT".to_string()).or_insert(0) += 1;
    }
    let mut in_diotec = false;
    for i in 0..deck.lines.len() {
        let low = deck.lines[i].trim_start().to_ascii_lowercase();
        if low.starts_with(".subckt") {
            in_diotec = has_key(&low, "vznom") && has_key(&low, "iztest") && has_key(&low, "rzj") && diotec_offset_small(&low);
            if dialect != "hspice" {
                if let Some((l, hit)) = amp_in_values(&deck.lines[i]) {
                    deck.lines[i] = l;
                    for h in hit {
                        *deck.compat.entry(h.to_string()).or_insert(0) += 1;
                    }
                }
            }
            for (f, what) in [(hspice_x as fn(&str) -> Option<String>, "HSPICE X mega"), (numparam_mil, "numparam mil")] {
                if what == "HSPICE X mega" && dialect != "hspice" {
                    continue;
                }
                if let Some(l) = f(&deck.lines[i]) {
                    deck.lines[i] = l;
                    *deck.compat.entry(what.to_string()).or_insert(0) += 1;
                }
            }
            continue;
        }
        if low.starts_with(".ends") {
            in_diotec = false;
            continue;
        }
        let mut line = deck.lines[i].clone();
        let mut hit: Vec<&'static str> = vec![];
        if low.starts_with(".model") {
            if let Some(l) = ideal_roff(&line) {
                line = l;
                hit.push("ideal D Roff");
            }
            if dialect != "hspice" {
                if let Some(l) = switch_thresholds(&line) {
                    line = l;
                    hit.push("switch thresholds");
                }
                if let Some(l) = amp_unit(&line) {
                    line = l;
                    hit.push("A unit letter");
                }
            }
            if in_diotec {
                if let Some(l) = diotec_vz(&line) {
                    line = l;
                    hit.push("Diotec Vz offset");
                }
            }
        } else if dialect != "hspice" && matches!(low.as_bytes().first(), Some(b'v' | b'i')) && source_amp_unit(&line).is_some() {
            line = source_amp_unit(&line).unwrap();
            hit.push("source A unit");
        } else if let Some(l) = table_value(&line) {
            line = l;
            hit.push("TABLE smoothing");
        } else if let Some(l) = paren_area(&line) {
            line = l;
            hit.push("D (area)");
        }
        if dialect != "hspice" {
            if let Some((l, h)) = amp_in_values(&line) {
                line = l;
                hit.extend(h);
            }
        }
        if dialect == "hspice" {
            if let Some(l) = hspice_x(&line) {
                line = l;
                hit.push("HSPICE X mega");
            }
        }
        if let Some(l) = numparam_mil(&line) {
            line = l;
            hit.push("numparam mil");
        }
        if !hit.is_empty() {
            deck.lines[i] = line;
            for h in hit {
                *deck.compat.entry(h.to_string()).or_insert(0) += 1;
            }
        }
    }
}

/// `key` appears as a parameter name (`key=` / `key =`) in a lower-case card.
fn has_key(low: &str, key: &str) -> bool {
    key_pos(low, key).is_some()
}

/// Byte offset of `key` used as `key=` (preceded by a non-identifier character).
fn key_pos(low: &str, key: &str) -> Option<usize> {
    let b = low.as_bytes();
    let mut from = 0;
    while let Some(off) = low[from..].find(key) {
        let s = from + off;
        let e = s + key.len();
        let before_ok = s == 0 || !(b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_');
        let mut j = e;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        if before_ok && j < b.len() && b[j] == b'=' {
            return Some(s);
        }
        from = e;
    }
    None
}

/// PSpice `E/G name n+ n- TABLE {expr} [=] (x1,y1) (x2,y2) ...` -> `E/G name n+ n- VALUE={pwl(min(max(expr, x1), xn),
/// x1,y1, ...)}`. ngspice turns a native TABLE into a B source whose `pwl()` corners are rounded over about 10 % of the
/// adjacent segment, ends included, so an input near a breakpoint reads wrong: `{V(a)*2}` over (0,0) (10,10) at
/// V(a) = 10 mV gives 0.26 instead of 0.02 (CNY17 CTR 33,900 % instead of 59 %), and three points (0,0) (5,5) (10,10)
/// give 0.135. A clamped `pwl()` in a VALUE expression is exact in ngspice (and the converter keeps it). The LTspice
/// 4-node form (`E1 out 0 in 0 table(0 0 10 10)`) is read exactly and is left alone; tables with expression points
/// become a chain of ternaries ([`crate::expr::table_expr`]).
fn table_value(line: &str) -> Option<String> {
    let t = line.trim_start();
    let c0 = t.chars().next()?.to_ascii_lowercase();
    if c0 != 'e' && c0 != 'g' {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if ["value", "laplace", "poly", "freq", "chebyshev"].iter().any(|k| has_word(&low, k)) || !has_word(&low, "table") {
        return None;
    }
    let tc = crate::convert::table_parts(t).ok()?;
    // a point without its closing bracket: only the converter closes it, because it can say so
    if tc.four_node || tc.head.len() != 3 || tc.pts.len() < 4 || tc.closed_points > 0 {
        return None;
    }
    // more than two points: only a straight line (collinear points). A curved table (`(-100,-1f) (0,0) (1m,1u)
    // (2m,1m)`, the diode-like tables of Microchip macros) approximates a smooth curve, and ngspice's rounding of its
    // corners is what lets those macros converge; written exactly they fail their benches (MCP6471: swing bench)
    if tc.pts.len() > 4 && !collinear(&tc.pts) {
        return None;
    }
    Some(format!("{} {} {} VALUE={{{}}}", tc.head[0], tc.head[1], tc.head[2], crate::expr::table_expr(tc.expr.trim(), &tc.pts)))
}

/// All points numeric and on one straight line.
fn collinear(pts: &[String]) -> bool {
    let v: Vec<f64> = pts.iter().filter_map(|p| crate::text::spice_num(p.trim_matches(|c| c == '(' || c == ')'))).collect();
    if v.len() != pts.len() || v.len() < 6 {
        return false;
    }
    let (x0, y0, x1, y1) = (v[0], v[1], v[v.len() - 2], v[v.len() - 1]);
    if x1 == x0 {
        return false;
    }
    let slope = (y1 - y0) / (x1 - x0);
    let scale = y0.abs().max(y1.abs()).max(1e-30);
    v.chunks(2).all(|p| (y0 + slope * (p[0] - x0) - p[1]).abs() <= 1e-6 * scale)
}

/// `word` appears as a whole word in a lower-case card.
fn has_word(low: &str, word: &str) -> bool {
    let b = low.as_bytes();
    let mut from = 0;
    while let Some(off) = low[from..].find(word) {
        let s = from + off;
        let e = s + word.len();
        let before = s == 0 || !(b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_');
        let after = e >= b.len() || !(b[e].is_ascii_alphanumeric() || b[e] == b'_');
        if before && after {
            return true;
        }
        from = e;
    }
    false
}

/// `.model X D(... Ron=.. ...)` (or any other ideal-diode key: `Vfwd`, `Vrev`, `Epsilon`, `Revepsilon`) without `Roff`:
/// add `Roff=1e12`. ADI / Maxim op-amp models clamp their input stage with `D(Vfwd=1k Vrev=0 Revepsilon=0.1)` (no `Ron`);
/// ngspice takes the missing off resistance as Ron, the clamp conducts both ways and the follower sits at mid-supply.
fn ideal_roff(line: &str) -> Option<String> {
    let low = line.to_ascii_lowercase();
    let toks: Vec<&str> = low.split(|c: char| c.is_whitespace() || c == '(').filter(|t| !t.is_empty()).collect();
    let ideal = ["ron", "vfwd", "vrev", "epsilon", "revepsilon"].iter().any(|k| has_key(&low, k));
    if toks.get(2).copied() != Some("d") || !ideal || has_key(&low, "roff") {
        return None;
    }
    Some(match line.rfind(')') {
        Some(p) => format!("{} Roff=1e12{}", line[..p].trim_end(), &line[p..]),
        None => format!("{} Roff=1e12", line.trim_end()),
    })
}

/// A `VSWITCH` / `ISWITCH` card with the thresholds it leaves out, at the PSpice defaults (`Von=1 Voff=0`, `Ion=1m Ioff=0`).
/// ngspice 47 (measured, ltpsa): with one of the two missing the run ends the process (heap, 0xc0000374), with both missing
/// it stops with an error.
fn switch_thresholds(line: &str) -> Option<String> {
    let low = line.to_ascii_lowercase();
    let ty = low.split(|c: char| c.is_whitespace() || c == '(').filter(|t| !t.is_empty()).nth(2)?;
    let keys = match ty {
        "vswitch" => [("von", "1"), ("voff", "0")],
        "iswitch" => [("ion", "1e-3"), ("ioff", "0")],
        _ => return None,
    };
    let add: String = keys.iter().filter(|(k, _)| !has_key(&low, k)).map(|(k, v)| format!(" {k}={v}")).collect();
    if add.is_empty() {
        return None;
    }
    Some(match line.rfind(')') {
        Some(p) => format!("{}{add}{}", line[..p].trim_end(), &line[p..]),
        None => format!("{}{add}", line.trim_end()),
    })
}

/// `KEY=<number>A` on a current parameter (no scale letter before the A): drop the A.
/// `I1 0 n DC 1Adc` -> `I1 0 n DC 1`: the ampere letters right after the digits of a source value token are dropped.
/// Only tokens that are a plain number plus those letters are touched.
fn source_amp_unit(line: &str) -> Option<String> {
    let units = card_units(line);
    let mut changed = false;
    let mut out = String::with_capacity(line.len());
    let mut idx = 0;
    for tok in line.split_inclusive(char::is_whitespace) {
        let word = tok.trim_end();
        let tail = &tok[word.len()..];
        idx += 1;
        let (key, val) = match word.find('=') {
            Some(p) => (&word[..=p], &word[p + 1..]),
            None => ("", word),
        };
        let fixed = if idx > 3 { amp_suffix(val, units) } else { None };
        match fixed {
            Some(n) => {
                changed = true;
                out.push_str(key);
                out.push_str(&n);
            }
            None => out.push_str(word),
        }
        out.push_str(tail);
    }
    changed.then_some(out)
}

/// `1A`, `0.5Adc`, `-2.5e-3Amp`: the number without the ampere letters; None for anything else (`1mA`, `1Ameg`, `a1`,
/// and an engineering-notation atto, see [`keeps_atto`]).
fn amp_suffix(v: &str, units: bool) -> Option<String> {
    let (n, letters, exp) = num_then_letters(v)?;
    (n + letters.len() == v.len() && is_amp(letters) && !keeps_atto(letters, exp, units)).then(|| v[..n].to_string())
}

/// A number at the start of `s` and the run of ASCII letters right after it: (length of the number, the letters, the
/// number has an exponent). The exponent counts only when digits follow the `e` (`2e` is 2 and the letter `e`).
fn num_then_letters(s: &str) -> Option<(usize, &str, bool)> {
    let b = s.as_bytes();
    let mut j = 0;
    if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
        j += 1;
    }
    let ds = j;
    while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
        j += 1;
    }
    if !b[ds..j].iter().any(|c| c.is_ascii_digit()) || b[ds..j].iter().filter(|&&c| c == b'.').count() > 1 {
        return None;
    }
    let mut exp = false;
    if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
        let mut k = j + 1;
        if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
            k += 1;
        }
        let e0 = k;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        if k > e0 {
            j = k;
            exp = true;
        }
    }
    let l0 = j;
    while j < b.len() && b[j].is_ascii_alphabetic() {
        j += 1;
    }
    Some((l0, &s[l0..j], exp))
}

/// The ampere unit after a number: `A`, `Adc`, `Aac`, `Amp`, `Amps`, `Ah` (any case).
fn is_amp(letters: &str) -> bool {
    matches!(letters.to_ascii_lowercase().as_str(), "a" | "adc" | "aac" | "amp" | "amps" | "ah")
}

/// A lone lower-case `a` after a plain number (no exponent) on a card without unit letters is the engineering notation
/// of a model generator, meant as atto (`IS=991.093a N=980.509m`): kept for ngspice to read as 1e-18.
fn keeps_atto(letters: &str, exp: bool, card_units: bool) -> bool {
    letters == "a" && !exp && !card_units
}

/// Does the card write a unit letter on any of its numbers (`400v`, `40ma`, `35V`, `8.0NF`, `1.43PA`), letters that are
/// not only a scale factor (`m`, `meg`, `a`, ...)? The card's first word (its name) is skipped.
fn card_units(line: &str) -> bool {
    const SCALES: &[&str] = &["t", "g", "k", "m", "u", "n", "p", "f", "a", "meg", "mil"];
    let t = line.trim_start();
    let body = &t[t.find(char::is_whitespace).unwrap_or(t.len())..];
    number_tokens(body).iter().any(|&(s, n, l)| {
        let letters = body[s + n..s + n + l].to_ascii_lowercase();
        !letters.is_empty() && !SCALES.contains(&letters.as_str())
    })
}

/// Standalone numbers in `s` (not part of a name such as `R1A` or `N_3`): (start, number length, letters length) for
/// each number followed by letters only, up to a character that cannot be part of a name.
fn number_tokens(s: &str) -> Vec<(usize, usize, usize)> {
    let b = s.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'$' || c == b'#';
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let starts = (b[i].is_ascii_digit() || (b[i] == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit())) && (i == 0 || !ident(b[i - 1]));
        if !starts {
            i += 1;
            continue;
        }
        let Some((n, letters, _)) = num_then_letters(&s[i..]) else {
            i += 1;
            continue;
        };
        let e = i + n + letters.len();
        if e < b.len() && (b[e].is_ascii_digit() || b[e] == b'_' || b[e] == b'.') {
            // `1a2`, `4k7`, `2.3.4`: not a number with letters; skip the whole word
            i = e + 1;
            while i < b.len() && ident(b[i]) {
                i += 1;
            }
            continue;
        }
        out.push((i, n, letters.len()));
        i = e.max(i + 1);
    }
    out
}

/// `.model` cards: the ampere letters on a current parameter's value (`IS=3.01789428908089E-04A`, `IK=9.78A`).
fn amp_unit(line: &str) -> Option<String> {
    let units = card_units(line);
    let low = line.to_ascii_lowercase();
    let b = low.as_bytes();
    let mut cut: Vec<(usize, usize)> = vec![];
    for key in CURRENT_KEYS {
        let mut from = 0;
        while let Some(off) = low[from..].find(key) {
            let s = from + off;
            from = s + key.len();
            if s > 0 && (b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_') {
                continue;
            }
            let mut j = s + key.len();
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            if j >= b.len() || b[j] != b'=' {
                continue;
            }
            j += 1;
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            let Some((n, letters, exp)) = num_then_letters(&line[j..]) else { continue };
            let e = j + n + letters.len();
            let ends = e >= b.len() || !(b[e].is_ascii_alphanumeric() || b[e] == b'_' || b[e] == b'.');
            if n > 0 && ends && is_amp(letters) && !keeps_atto(letters, exp, units) {
                cut.push((j + n, e));
            }
        }
    }
    cut_ranges(line, cut)
}

/// `line` without the byte ranges `cut` (None when there are none).
fn cut_ranges(line: &str, mut cut: Vec<(usize, usize)>) -> Option<String> {
    if cut.is_empty() {
        return None;
    }
    cut.sort_unstable();
    cut.dedup();
    let mut out = line.to_string();
    for &(a, b) in cut.iter().rev() {
        out.replace_range(a..b, "");
    }
    Some(out)
}

/// The ampere letters on the numbers of `{...}` expressions (any card) and of a B source's unbraced `V=` / `I=`
/// expression (`expression A unit`), and on the parameter values of `.param`, `.subckt` and X cards (`param A unit`).
/// Node names inside `V(...)` / `I(...)` are never touched. Returns the new card and the rules that changed it.
fn amp_in_values(line: &str) -> Option<(String, Vec<&'static str>)> {
    let units = card_units(line);
    let t0 = line.len() - line.trim_start().len();
    let low = line.to_ascii_lowercase();
    let first = low[t0..].split_whitespace().next().unwrap_or("");
    // PSpice digital primitives (`U1LOG LOGICEXP ... LOGIC: abar = {~1A}`, `CHANGED(1A,0)`): their braces hold node
    // names, not numbers
    if first.starts_with('u') {
        return None;
    }
    let b = line.as_bytes();
    // expression regions: inside the outermost braces; the text outside them
    let mut regions: Vec<(usize, usize, &'static str)> = vec![];
    let mut outside: Vec<(usize, usize)> = vec![];
    let (mut depth, mut open, mut seg) = (0usize, 0usize, 0usize);
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'{' => {
                if depth == 0 {
                    open = i + 1;
                    outside.push((seg, i));
                }
                depth += 1;
            }
            b'}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    regions.push((open, i, "expression A unit"));
                    seg = i + 1;
                }
            }
            _ => {}
        }
    }
    if depth == 0 {
        outside.push((seg, b.len()));
    }
    if first.starts_with('b') {
        // `B1 n1 n2 V=expr` / `I=expr` without braces: from the `=` to the end of the card
        for &(s, e) in &outside {
            let part = &low[s..e];
            let at = [" v=", " i=", " v =", " i ="].iter().filter_map(|k| part.find(k).map(|p| p + k.len())).min();
            if let Some(p) = at {
                regions.push((s + p, e, "expression A unit"));
                break;
            }
        }
    }
    if first == ".param" || first == ".params" || first == ".subckt" || first.starts_with('x') {
        for &(s, e) in &outside {
            let pb = &b[s..e];
            let mut k = 0;
            while let Some(off) = line[s + k..e].find('=') {
                let eq = k + off;
                let mut v = eq + 1;
                while v < pb.len() && pb[v] == b' ' {
                    v += 1;
                }
                let mut ve = v;
                while ve < pb.len() && !pb[ve].is_ascii_whitespace() {
                    ve += 1;
                }
                if ve > v {
                    regions.push((s + v, s + ve, "param A unit"));
                }
                k = ve.max(eq + 1);
            }
        }
    }
    let mut cut: Vec<(usize, usize)> = vec![];
    let mut rules: Vec<&'static str> = vec![];
    for (s, e, rule) in regions {
        let text = &line[s..e];
        let probes = probe_spans(text);
        for (ts, n, l) in number_tokens(text) {
            if l == 0 || probes.iter().any(|&(a, z)| ts > a && ts < z) {
                continue;
            }
            let letters = &text[ts + n..ts + n + l];
            let exp = text[ts..ts + n].bytes().any(|c| c == b'e' || c == b'E');
            if is_amp(letters) && !keeps_atto(letters, exp, units) {
                cut.push((s + ts + n, s + ts + n + l));
                if !rules.contains(&rule) {
                    rules.push(rule);
                }
            }
        }
    }
    cut_ranges(line, cut).map(|l| (l, rules))
}

/// Byte spans `(open paren, close paren)` of `V(...)` / `I(...)` probe arguments (also `Vd(`, `Ix(` and other short
/// forms) in an expression: what is inside names nodes and devices.
fn probe_spans(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let mut out = vec![];
    for (i, &c) in b.iter().enumerate() {
        if c != b'(' {
            continue;
        }
        let mut w = i;
        while w > 0 && (b[w - 1].is_ascii_alphanumeric() || b[w - 1] == b'_') {
            w -= 1;
        }
        let name = s[w..i].to_ascii_lowercase();
        let probe = !name.is_empty() && name.len() <= 3 && (name.starts_with('v') || name.starts_with('i')) && name.bytes().skip(1).all(|c| c.is_ascii_alphabetic()) && name != "if";
        if !probe {
            continue;
        }
        let mut d = 0;
        let mut j = i;
        while j < b.len() {
            match b[j] {
                b'(' => d += 1,
                b')' => {
                    d -= 1;
                    if d == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        out.push((i, j));
    }
    out
}

/// A `.model` parameter value as the deck gives it to ngspice (the `A unit letter` rule on one value): the value
/// without its ampere letters for a current parameter of a non-HSPICE file, None when it stays as written. `card_units`:
/// [`values_have_units`] of the card's values. For readers of the raw card (the live view's parameter mapping) so
/// they read the number ngspice runs.
pub fn model_value(dialect: &str, key: &str, value: &str, card_units: bool) -> Option<String> {
    if dialect == "hspice" {
        return hspice_x(value.trim());
    }
    if !CURRENT_KEYS.contains(&key.to_ascii_lowercase().as_str()) {
        return None;
    }
    let (n, letters, exp) = num_then_letters(value.trim())?;
    (n > 0 && n + letters.len() == value.trim().len() && is_amp(letters) && !keeps_atto(letters, exp, card_units)).then(|| value.trim()[..n].to_string())
}

/// Number tokens of a line with the letters after them: (start, end of the number, end of the letters). A number starts a
/// token (not after a letter, digit, `_` or `.`); comment lines give none.
fn suffixed_numbers(line: &str) -> Vec<(usize, usize, usize)> {
    let b = line.as_bytes();
    if line.trim_start().starts_with('*') {
        return vec![];
    }
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let start_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.');
        if start_ok && (c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()))) {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    while j < b.len() && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    i = j;
                }
            }
            let ne = i;
            while i < b.len() && b[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i == b.len() || !(b[i].is_ascii_digit() || b[i] == b'_') {
                out.push((st, ne, i));
            }
            continue;
        }
        i += 1;
    }
    out
}

/// HSPICE's `X` scale (mega) as `meg`, which ngspice reads (ngspice and PSpice take `1X` as 1): `2.5x` -> `2.5meg`.
pub fn hspice_x(line: &str) -> Option<String> {
    let mut out = String::with_capacity(line.len() + 8);
    let mut last = 0;
    for (st, ne, le) in suffixed_numbers(line) {
        if le == ne + 1 && line[ne..le].eq_ignore_ascii_case("x") {
            out.push_str(&line[last..ne]);
            out.push_str("meg");
            last = le;
        }
        let _ = st;
    }
    (last > 0).then(|| out + &line[last..])
}

/// `mil` after a number inside `.param` values and `{}` expressions written out as its value: ngspice's numparam reads
/// `10mil` as 10e-3 there (every compatibility mode, AT1's table), where its own manual, PSpice and LTspice read 25.4e-6
/// (and ngspice itself does in `.model` and element values). `.param w=10mil` -> `.param w=2.54e-4`.
pub fn numparam_mil(line: &str) -> Option<String> {
    let low = line.to_ascii_lowercase();
    let lt = low.trim_start();
    // the spans numparam evaluates: a .param line from its first `=`, a `params:` list, `{...}` groups
    let mut spans: Vec<(usize, usize)> = vec![];
    if lt.starts_with(".param") {
        let off = low.len() - lt.len();
        spans.push((off, low.len()));
    } else {
        if let Some(k) = low.find("params:") {
            spans.push((k, low.len()));
        }
        let mut d = 0;
        let mut st = 0;
        for (k, c) in low.char_indices() {
            match c {
                '{' => {
                    if d == 0 {
                        st = k;
                    }
                    d += 1;
                }
                '}' if d > 0 => {
                    d -= 1;
                    if d == 0 {
                        spans.push((st, k + 1));
                    }
                }
                _ => {}
            }
        }
    }
    if spans.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut last = 0;
    for (st, ne, le) in suffixed_numbers(line) {
        if !spans.iter().any(|&(a, b)| st >= a && le <= b) || !low[ne..le].starts_with("mil") {
            continue;
        }
        let Ok(x) = line[st..ne].parse::<f64>() else { continue };
        out.push_str(&line[last..st]);
        out.push_str(&format!("{:e}", x * 25.4e-6));
        last = le;
    }
    (last > 0).then(|| out + &line[last..])
}

/// Does any of these values carry a unit letter (`35V`, `40ma`), letters that are not only a scale factor?
pub fn values_have_units<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    const SCALES: &[&str] = &["t", "g", "k", "m", "u", "n", "p", "f", "a", "meg", "mil"];
    values.into_iter().any(|v| {
        let v = v.trim();
        num_then_letters(v).is_some_and(|(n, l, _)| n > 0 && n + l.len() == v.len() && !l.is_empty() && !SCALES.contains(&l.to_ascii_lowercase().as_str()))
    })
}

/// `D1 A K MODEL (0.24404)` -> `D1 A K MODEL 0.24404` (D, Q, J instances).
fn paren_area(line: &str) -> Option<String> {
    let t = line.trim_end();
    let first = t.trim_start().chars().next()?.to_ascii_lowercase();
    // name, nodes (D/J: 2-3, Q: 3-4) and the model come first: the area is the last token, at index 4 or later
    if !matches!(first, 'd' | 'q' | 'j') || t.split_whitespace().count() < 5 {
        return None;
    }
    let last = t.split_whitespace().last()?;
    let inner = last.strip_prefix('(')?.strip_suffix(')')?.trim();
    if inner.is_empty() || crate::text::spice_num(inner).is_none() {
        return None;
    }
    Some(format!("{}{}", &t[..t.len() - last.len()], inner))
}

/// Diotec `Bv={Vznom*...}` (with `Rs={Rzj}` on the same card) -> `Bv={(Vznom-Iztest*Rzj)*...}`.
/// The Diotec header's Iztest*Rzj is a small correction of Vznom. Some vendor files carry a unit slip (`ZMY200B`:
/// `Iztest=2.5` amperes with `Rzj=150`, so Vznom - Iztest*Rzj = -175 V): those are left as written.
fn diotec_offset_small(low: &str) -> bool {
    let val = |k: &str| -> Option<f64> {
        let p = key_pos(low, k)?;
        let rest = low[p + k.len()..].trim_start().trim_start_matches('=').trim_start();
        crate::text::spice_num(rest.split_whitespace().next()?)
    };
    match (val("vznom"), val("iztest"), val("rzj")) {
        (Some(v), Some(i), Some(r)) => v > 0.0 && i * r < 0.25 * v,
        _ => false,
    }
}

fn diotec_vz(line: &str) -> Option<String> {
    let low = line.to_ascii_lowercase().replace(' ', "");
    if !low.contains("rs={rzj}") {
        return None;
    }
    let l2 = line.to_ascii_lowercase();
    let p = l2.find("bv={vznom*").or_else(|| l2.find("bv = {vznom*"))?;
    let brace = p + l2[p..].find('{')?;
    let star = brace + l2[brace..].find('*')?;
    Some(format!("{}{{(Vznom-Iztest*Rzj){}", &line[..brace], &line[star..]))
}

#[cfg(test)]
mod tests_v4 {
    use super::*;

    /// AT1's leftovers. `x`: ngspice (every mode) and PSpice 23.1 read `1X` as 1, HSPICE as 1e6; `mil`: ngspice's numparam
    /// reads it as milli in `.param` / `{}` where everything else (ngspice's own `.model` and element values, PSpice,
    /// LTspice, its manual) reads 25.4e-6; TBV1 / TBV2 = `1a` on the VGSOT cards: atto on every path (the card is
    /// model-generator engineering notation; 1 / degC would make BV 3 x larger at 27 C).
    #[test]
    fn x_mil_and_engineering_atto_read_as_the_simulators_do() {
        assert_eq!(crate::text::spice_num("2.3451x"), Some(2.3451));
        assert_eq!(crate::text::spice_num("146.7X"), Some(146.7));
        assert_eq!(crate::text::spice_num("10mil"), Some(10.0 * 25.4e-6));
        assert_eq!(hspice_x("R1 a b 2.5x"), Some("R1 a b 2.5meg".into()));
        assert_eq!(hspice_x("R1 x b 2.5"), None, "a node named x stays");
        assert_eq!(model_value("hspice", "rs", "3x", false), Some("3meg".into()));
        assert_eq!(model_value("pspice", "rs", "3x", false), None);
        assert_eq!(numparam_mil(".param w=10mil l={2*5mil}"), Some(".param w=2.54e-4 l={2*1.27e-4}".into()));
        let r = numparam_mil("R1 a b {w*3mil}").unwrap();
        let x: f64 = r.trim_start_matches("R1 a b {w*").trim_end_matches('}').parse().unwrap();
        assert!((x - 7.62e-5).abs() < 1e-18, "{r}");
        assert_eq!(numparam_mil("R1 a b 10mil"), None, "an element value: ngspice reads mil right there");
        assert_eq!(numparam_mil(".subckt t a b params: w=4mil"), Some(".subckt t a b params: w=1.016e-4".into()));
        // VGSOT05's card: no unit letter on any value, so 1a stays atto for ngspice and the live mapping alike
        let card = ["991.093a", "980.509m", "98.9938m", "1T", "1a", "1a"];
        assert!(!values_have_units(card));
        assert_eq!(model_value("pspice", "tbv1", "1a", false), None);
        assert_eq!(crate::text::spice_num("1a"), Some(1e-18));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(text: &str) -> Deck {
        let mut d = Deck::default();
        for l in text.lines() {
            d.push(l, None);
        }
        d
    }

    /// The words around it stay: a node `VT`, a switch card's own `Vt=`, a subcircuit that has no such parameter.
    #[test]
    fn a_models_own_vt_is_not_the_thermal_voltage() {
        let text = ".subckt relay a b c params: Vt=5 Ron=1\nS1 a b c 0 sw\n.model sw SW(Vt={Vt/2} Ron={Ron})\nB1 c 0 V=V(vt)*vt+I(Vt)\nX2 a b in params: k={vt}\n.ends\n\
                    .subckt top VT o\nX1 VT o c relay Vt={2*3}\nE1 o 0 VALUE={exp(V(VT)/VT)}\n.ends\n\
                    .subckt gate i o\n.PARAM VT = .7 VTN={VT+1}\nEV o 0 VALUE = { VT }\n.ends";
        let mut d = deck(text);
        apply(&mut d, "ltspice");
        assert_eq!(d.compat.get("own VT"), Some(&1));
        let want = [
            ".subckt relay a b c params: vt_own=5 Ron=1", "S1 a b c 0 sw", ".model sw SW(Vt={vt_own/2} Ron={Ron})", "B1 c 0 V=V(vt)*vt_own+I(Vt)", "X2 a b in params: k={vt_own}", ".ends",
            ".subckt top VT o", "X1 VT o c relay vt_own={2*3}", "E1 o 0 VALUE={exp(V(VT)/VT)}", ".ends",
            ".subckt gate i o", ".PARAM vt_own = .7 VTN={vt_own+1}", "EV o 0 VALUE = { vt_own }", ".ends",
        ];
        assert_eq!(d.lines, want);
        // in ngspice's compatibility modes the source of the last one is 0.7 V, not 26 mV
        bs_ngspice::require_ngspice!();
        for own in [false, true] {
            let mut d = deck(".subckt gate o\n.PARAM VT = .7\nEV o 0 VALUE = { VT }\n.ends");
            if own {
                apply(&mut d, "pspice");
            }
            let mut l = vec!["* vt".to_string()];
            l.extend(d.lines);
            l.extend(["x1 a gate", "r1 a 0 1k", ".op"].map(String::from));
            let p = crate::ng::run(&l, crate::ng::Mode::Ltpsa, std::time::Duration::from_secs(20)).unwrap_or_else(|e| panic!("{}", e.message));
            let v = p.get("v(a)").unwrap()[0];
            assert!((v - if own { 0.7 } else { 0.025865 }).abs() < 1e-5, "{own}: {v}");
        }
    }

    #[test]
    fn a_switch_card_gets_the_thresholds_it_leaves_out() {
        assert_eq!(switch_thresholds(".model S VSWITCH roff=1000meg ron=1 von=0.001").as_deref(), Some(".model S VSWITCH roff=1000meg ron=1 von=0.001 voff=0"));
        assert_eq!(switch_thresholds(".MODEL S VSWITCH(Roff=1meg Ron=1 Voff=0.2)").as_deref(), Some(".MODEL S VSWITCH(Roff=1meg Ron=1 Voff=0.2 von=1)"));
        assert_eq!(switch_thresholds(".model W ISWITCH(Ron=1)").as_deref(), Some(".model W ISWITCH(Ron=1 ion=1e-3 ioff=0)"));
        assert_eq!(switch_thresholds(".model S VSWITCH(Ron=1 Von=1 Voff=0)"), None);
        assert_eq!(switch_thresholds(".model S SW(Ron=1 Vt=1)"), None);
    }

    #[test]
    fn pspice_table_becomes_clamped_pwl() {
        let mut d = deck(concat!(
            "Gpcg C B TABLE {6m*V(T)*REL_CTR/400} (0,0) (10,10)\n",
            "E2 o 0 TABLE {V(a)} = ((0,0) (5,5) (10,10))\n",
            "E3 o 0 a 0 table(0 0 10 10)\n",
            "E4 o 0 VALUE={V(a)}\n",
            "G5 0 o TABLE {V(x)} (0,0) ({vmax},1)\n",
            "GD16 16 1 TABLE { V(16,1) } ((-100,-100E-15)(0,0)(1m,1u)(2m,1m))"
        ));
        apply(&mut d, "pspice");
        assert_eq!(d.lines[0], "Gpcg C B VALUE={pwl(min(max(6m*V(T)*REL_CTR/400, 0), 10), 0, 0, 10, 10)}");
        assert_eq!(d.lines[1], "E2 o 0 VALUE={pwl(min(max(V(a), 0), 10), 0, 0, 5, 5, 10, 10)}");
        assert_eq!(d.lines[2], "E3 o 0 a 0 table(0 0 10 10)", "the 4-node LTspice form is read exactly: unchanged");
        assert_eq!(d.lines[3], "E4 o 0 VALUE={V(a)}");
        assert!(d.lines[4].starts_with("G5 0 o VALUE={") && d.lines[4].contains("?"), "expression points: ternary chain: {}", d.lines[4]);
        assert!(d.lines[5].contains("TABLE"), "a curved table keeps ngspice's rounding: {}", d.lines[5]);
        assert_eq!(d.compat.get("TABLE smoothing"), Some(&3));
    }

    #[test]
    fn ideal_diode_gets_roff() {
        let mut d = deck(".model DIObl D(Ron=.1m)\n.model DI2 D(Ron=1 Roff=1meg Vfwd=0.6)\n.model DN D(IS=1n)");
        apply(&mut d, "ltspice");
        assert_eq!(d.lines[0], ".model DIObl D(Ron=.1m Roff=1e12)");
        assert_eq!(d.lines[1], ".model DI2 D(Ron=1 Roff=1meg Vfwd=0.6)");
        assert_eq!(d.lines[2], ".model DN D(IS=1n)");
        assert_eq!(d.compat.get("ideal D Roff"), Some(&1));
        // ADI / Maxim input-stage clamp: no Ron, forward threshold 1 kV, conducts when reverse biased
        let mut d = deck(".MODEL DI D(Vfwd=1k Vrev=0 Revepsilon=0.1 Noiseless)
.model DOK D(IS=1n BV=5)");
        apply(&mut d, "ltspice");
        assert_eq!(d.lines[0], ".MODEL DI D(Vfwd=1k Vrev=0 Revepsilon=0.1 Noiseless Roff=1e12)");
        assert_eq!(d.lines[1], ".model DOK D(IS=1n BV=5)");
        let mut d = deck(".model SPM d Vfwd=4.9 Ron=5.5 Epsilon=1.05");
        apply(&mut d, "ltspice");
        assert_eq!(d.lines[0], ".model SPM d Vfwd=4.9 Ron=5.5 Epsilon=1.05 Roff=1e12");
    }

    #[test]
    fn area_in_parentheses_is_written_plainly() {
        let mut d = deck("D1 ANO 1 DMOD (0.24404)\nQ1 c b e s QM (2)\nD2 a k DM 0.5\nR1 a b (1k)");
        apply(&mut d, "pspice");
        assert_eq!(d.lines[0], "D1 ANO 1 DMOD 0.24404");
        assert_eq!(d.lines[1], "Q1 c b e s QM 2");
        assert_eq!(d.lines[2], "D2 a k DM 0.5");
        assert_eq!(d.lines[3], "R1 a b (1k)");
    }

    #[test]
    fn amp_unit_letter_is_not_atto() {
        let mut d = deck(".MODEL DMOD D(IS=1.94526715293228E-04A,N=1.08,BV=24V, IBV=0.1805A,RS=0.0003 ISR=10fA)");
        apply(&mut d, "pspice");
        assert_eq!(d.lines[0], ".MODEL DMOD D(IS=1.94526715293228E-04,N=1.08,BV=24V, IBV=0.1805,RS=0.0003 ISR=10fA)");
        let mut h = deck(".model DH D(IS=5a)");
        apply(&mut h, "hspice");
        assert_eq!(h.lines[0], ".model DH D(IS=5a)");
        let mut d = deck(".model DX D(IS=1e-14 AREA=2)");
        apply(&mut d, "pspice");
        assert_eq!(d.lines[0], ".model DX D(IS=1e-14 AREA=2)");
    }

    /// AT1: every place PSpice reads `A` as the ampere unit (PSpice 23.1 runs: `1A`, `1a`, `1Amp`, `1Ah` read as 1 in
    /// `.MODEL`, `.PARAM`, `{}` and source values) and ngspice-47 reads atto, in the catalog's own texts.
    #[test]
    fn amp_letters_in_params_and_expressions() {
        let mut d = deck(concat!(
            ".SUBCKT MAC12HCD MT2 gate MT1 PARAMS: Vdrm=400v Idrm=1u Ih=40ma dVdt=1000e6 Igt=18ma Vgt=0.85v Vtm=1.3v Itm=17a Ton=1.5u\n",
            ".subckt MOV-07D A B  V1ma_nom=470V V1ma_max=517V iClC=10A Vclamp_max=775V C=105p\n",
            "X_TAG2       N_3 BOUNDS PARAMS: VCMAX=1V ICMAX=1A VCMIN=-1V ICMIN=1A\n",
            ".subckt 16340 Aneg Apos COC Ah=0.6Ah Rs=540m V0=4.2\n",
            "G_SS_short         SS 0 VALUE { if (V(EN_OUTS) > 1.0,V(SS)/1G, max(-5A,  min(5A,V(SS))))    }\n",
            "GDC_I1         VN IN VALUE {(1+TANH(2.2/0.4V*(V(VN,IN)-5.6V)))/2*{CLAMP*1A}}\n",
            "E1 o 0 VALUE={V(1A)*2A + I(V1a)}\n",
            "B1 0 CoC I=Ah*CF(I(Bemf)/Ah)\n",
            "B2 a b I=1A*V(x)\n",
            ".param Imax=1.5A Lab=12mA\n",
            "U1LOG LOGICEXP(3,4) DPWR DGND 1A 1B 1GB 1Y0_O D0_GATE IO_AS00 MNTYMXDLY={MNTYMXDLY} LOGIC: abar = {~1A} 1Y1_O = {~(1A & bbar)}\n",
            ".SUBCKT DI065 D G S PARAMS: rev=20250612ART\n",
            ".MODEL SDT13305 NPN( BF=27.56 C2=10.9 NE=1.346 IK=9.78A IS=1.43PA BR=7.15 IKR=3.52A VA=28V VB=127V)\n",
            "I_I2         N15076 0 DC 0Adc AC 0Aac\n",
        ));
        apply(&mut d, "pspice");
        assert_eq!(d.lines[0], ".SUBCKT MAC12HCD MT2 gate MT1 PARAMS: Vdrm=400v Idrm=1u Ih=40ma dVdt=1000e6 Igt=18ma Vgt=0.85v Vtm=1.3v Itm=17 Ton=1.5u", "units on the card: 17a is 17 A");
        assert_eq!(d.lines[1], ".subckt MOV-07D A B  V1ma_nom=470V V1ma_max=517V iClC=10 Vclamp_max=775V C=105p");
        assert_eq!(d.lines[2], "X_TAG2       N_3 BOUNDS PARAMS: VCMAX=1V ICMAX=1 VCMIN=-1V ICMIN=1");
        assert_eq!(d.lines[3], ".subckt 16340 Aneg Apos COC Ah=0.6 Rs=540m V0=4.2", "the key `Ah` stays, the value's Ah goes");
        assert_eq!(d.lines[4], "G_SS_short         SS 0 VALUE { if (V(EN_OUTS) > 1.0,V(SS)/1G, max(-5,  min(5,V(SS))))    }");
        assert_eq!(d.lines[5], "GDC_I1         VN IN VALUE {(1+TANH(2.2/0.4V*(V(VN,IN)-5.6V)))/2*{CLAMP*1}}");
        assert_eq!(d.lines[6], "E1 o 0 VALUE={V(1A)*2 + I(V1a)}", "node names inside V() / I() stay");
        assert_eq!(d.lines[7], "B1 0 CoC I=Ah*CF(I(Bemf)/Ah)");
        assert_eq!(d.lines[8], "B2 a b I=1*V(x)");
        assert_eq!(d.lines[9], ".param Imax=1.5 Lab=12mA");
        assert_eq!(d.lines[10], "U1LOG LOGICEXP(3,4) DPWR DGND 1A 1B 1GB 1Y0_O D0_GATE IO_AS00 MNTYMXDLY={MNTYMXDLY} LOGIC: abar = {~1A} 1Y1_O = {~(1A & bbar)}", "digital node names");
        assert_eq!(d.lines[11], ".SUBCKT DI065 D G S PARAMS: rev=20250612ART", "not ampere letters");
        assert_eq!(d.lines[12], ".MODEL SDT13305 NPN( BF=27.56 C2=10.9 NE=1.346 IK=9.78 IS=1.43PA BR=7.15 IKR=3.52 VA=28V VB=127V)", "IK is IKF");
        assert_eq!(d.lines[13], "I_I2         N15076 0 DC 0 AC 0");
        assert_eq!(d.compat.get("param A unit"), Some(&5));
        assert_eq!(d.compat.get("expression A unit"), Some(&4));
        // HSPICE: `a` is atto there as in ngspice
        let mut h = deck(".param ii=1a\nG1 a b VALUE={2*1A}\n.subckt X1 a b I=50A");
        apply(&mut h, "hspice");
        assert_eq!(h.lines, vec![".param ii=1a", "G1 a b VALUE={2*1A}", ".subckt X1 a b I=50A"]);
    }

    /// Engineering notation from a model generator: a lone lower-case `a` after a plain number on a card that writes no
    /// unit letters is atto, as ngspice reads it. VGSOT05 (Vishay, Oct 2025) read as amperes has IS = 991 A: 1.4 mV at 1 A
    /// forward and 1 uV at 1 mA reverse in ngspice, against the datasheet's 1.0-1.2 V and 6-8 V; as atto 0.942 V and 6.68 V.
    #[test]
    fn engineering_atto_is_kept() {
        let card = ".model DF D IS=991.093a N=980.509m ISR=0 NR=1 IKF=98.9938m RS=1m BV=6.67797 NBV=285.066m IBVL=1.2596u NBVL=10.578 TBV1=1a TBV2=1a EG=1.11 XTI=3 CJ0=0";
        let mut d = deck(&format!("{card}\n.model q npn IS=1.750f BF=114 IKF=1. ISE=400.0a NE=1.75 IKR=50m ISC=70f\n.model DU D(IS=5a BV=5V)\n.model DE D(IS=5e-3a)"));
        apply(&mut d, "pspice");
        assert_eq!(d.lines[0], card);
        assert_eq!(d.lines[1], ".model q npn IS=1.750f BF=114 IKF=1. ISE=400.0a NE=1.75 IKR=50m ISC=70f");
        assert_eq!(d.lines[2], ".model DU D(IS=5 BV=5V)", "a card with units (5V) writes amperes");
        assert_eq!(d.lines[3], ".model DE D(IS=5e-3)", "an exponent and a letter: the unit");
        // the raw-card reader of the live view gets the same numbers
        assert_eq!(model_value("pspice", "IS", "991.093a", false), None);
        assert_eq!(model_value("pspice", "IS", "991.093a", true).as_deref(), Some("991.093"));
        assert_eq!(model_value("pspice", "IK", "9.78A", true).as_deref(), Some("9.78"));
        assert_eq!(model_value("pspice", "IS", "3.01789428908089E-04A", false).as_deref(), Some("3.01789428908089E-04"));
        assert_eq!(model_value("pspice", "BV", "35V", true), None);
        assert_eq!(model_value("hspice", "IS", "5A", true), None);
        assert!(values_have_units(["1.43PA", "27.56"]) && values_have_units(["35V"]) && !values_have_units(["980.509m", "991.093a", "1T", "0"]));
    }

    #[test]
    fn amp_unit_letter_in_a_source_value() {
        let mut d = deck("I_I1         0 AOUT DC 1Adc\nI2 0 n 2.5A\nI3 0 n 1mA\nV1 a 0 DC=3Adc AC 1\nR_R1 0 AOUT 1A\nIbias a b PULSE(0 1A 0 1n)");
        apply(&mut d, "ltspice");
        assert_eq!(d.lines[0], "I_I1         0 AOUT DC 1");
        assert_eq!(d.lines[1], "I2 0 n 2.5");
        assert_eq!(d.lines[2], "I3 0 n 1mA");
        assert_eq!(d.lines[3], "V1 a 0 DC=3 AC 1");
        assert_eq!(d.lines[4], "R_R1 0 AOUT 1A", "only V / I cards");
        assert_eq!(d.lines[5], "Ibias a b PULSE(0 1 0 1n)");
        assert_eq!(d.compat.get("source A unit"), Some(&4));
        let mut h = deck("I1 0 n DC 1A");
        apply(&mut h, "hspice");
        assert_eq!(h.lines[0], "I1 0 n DC 1A");
    }

    #[test]
    fn diotec_zener_breakdown_lands_on_vznom() {
        let text = ".subckt MM3Z3V3  A  K  params: Vznom=3.3 Iztest=5m Vr=1 Ir=20u Rzj=85 Izmax=86m Cjo=270p\n\
                    Dbr  INT  K  Zbr\n\
                    .model  Zbr  D(Is={Ir/10} N=2.0 Rs={Rzj} Bv={Vznom*(1+(temp-25)*0.001)} Ibv={Iztest})\n\
                    .ends\n\
                    .model Other D(Rs={Rzj} Bv={Vznom*2})";
        let mut d = deck(text);
        apply(&mut d, "ltspice");
        assert_eq!(d.lines[2], ".model  Zbr  D(Is={Ir/10} N=2.0 Rs={Rzj} Bv={(Vznom-Iztest*Rzj)*(1+(temp-25)*0.001)} Ibv={Iztest})");
        assert_eq!(d.lines[4], ".model Other D(Rs={Rzj} Bv={Vznom*2})", "outside a Diotec subcircuit: unchanged");
        assert_eq!(d.compat.get("Diotec Vz offset"), Some(&1));
        // a unit slip in the vendor header (ZMY200B: Iztest=2.5 A, Rzj=150): Vznom - Iztest*Rzj would be -175 V
        let slip = ".subckt ZMY200B  A  K  params: Vznom=200 Iztest=2.5 Vr=160 Ir=1u Rzj=150 Izmax=6m Cjo=54p
                    .model  Zbr  D(Is={Ir/10} N=2.0 Rs={Rzj} Bv={Vznom*(1+(temp-25)*0.001)} Ibv={Iztest})
.ends";
        let mut d = deck(slip);
        apply(&mut d, "ltspice");
        assert!(d.lines[1].contains("Bv={Vznom*"), "left as written: {}", d.lines[1]);
    }
}
