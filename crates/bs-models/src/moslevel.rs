//! The level number of a BSIM MOSFET card. Simulators number the BSIM models differently: LEVEL=8 is BSIM3v3 in LTspice, HSPICE's successor cards and
//! plain ngspice, but BSIM4 in PSpice, and ngspice in its PSpice mode follows PSpice. Measured in ngspice 47 with `ngbehavior=ltpsa`, the mode vendor models
//! run in: LEVEL=8 answers to `TOXE` and not to `TOX`, with `VERSION=3.2` on the card too, so a BSIM3v3 card lost its oxide thickness and its doping there
//! (the 0.18 um NMOS of the cd4007 model gave 7.9 mA for 5.6 mA). LEVEL=7 is BSIM3v3 there, but ngspice then loses every
//! parameter written before LEVEL=7 or LEVEL=8: a 90 nm card with its LEVEL near the end had 944 ohm for 378. LEVEL=49 is BSIM3v3 and LEVEL=14 is BSIM4 in every
//! mode, wherever the LEVEL stands.
//!
//! What says which model a card is, in this order: its VERSION (3.x or 4.x), the parameters only one of the two models has, the dialect of its file, and
//! its number last. The two signs disagree on eight of the library's cards of these numbers, all BSIM3v3 as their VERSION says: DRV8304 (`DIOMOD`), ngspice's
//! own example (`ACNQSMOD`) and a BSIM3v3 card with fourteen BSIM4 names beside its `TOX` and `NLX`. Every LEVEL=8 card of the catalogue is BSIM3v3.

use crate::deck::Deck;
use crate::parse::Library;

/// Parameters BSIM3v3 has and BSIM4 has not (`toxm`, `u0`, `vth0`, `k1` are in both).
const BSIM3: &[&str] =
    &["tox", "nch", "nlx", "js", "jsw", "cj", "cjsw", "cjswg", "mj", "mjsw", "mjswg", "pb", "pbsw", "pbswg", "nj", "xti", "ijth", "nqsmod", "elm", "noimod"];

/// Parameters BSIM4 has and BSIM3v3 has not.
const BSIM4: &[&str] = &[
    "toxe", "toxp", "toxref", "dtox", "epsrox", "ndep", "nsd", "lpe0", "lpeb", "dvtp0", "dvtp1", "minv", "voffl", "phin", "eu", "rdswmin", "rdw", "rdwmin", "rsw", "rswmin", "fprout", "pdits",
    "pditsd", "pditsl", "agidl", "bgidl", "cgidl", "egidl", "xrcrg1", "xrcrg2", "rbpb", "rbpd", "rbps", "rgatemod", "rbodymod", "trnqsmod", "acnqsmod", "rdsmod", "igcmod", "igbmod", "fnoimod",
    "tnoimod", "diomod", "permod", "geomod", "jss", "jsd", "cjs", "cjd", "cjsws", "cjswd", "aigbacc", "aigbinv", "aigc", "aigsd", "dmcg", "dwj",
];

/// The level ngspice runs a BSIM card of level 7, 8, 47 or 53 with: 49 for BSIM3v3, 14 for BSIM4. None for another level. 14, 49 and 54 mean one model in
/// every simulator and stay.
pub fn ngspice_level<'a>(level: f64, keys: impl Iterator<Item = &'a str>, version: Option<f64>, dialect: &str) -> Option<u32> {
    let level = level as i64;
    if !matches!(level, 7 | 8 | 47 | 53) {
        return None;
    }
    let bsim4 = match version {
        Some(v) if v >= 3.0 => v >= 4.0,
        _ => match keys.map(|k| BSIM4.contains(&k) as i32 - BSIM3.contains(&k) as i32).sum::<i32>() {
            1.. => true,
            ..=-1 => false,
            0 => level == 8 && dialect == "pspice",
        },
    };
    Some(if bsim4 { 14 } else { 49 })
}

/// Every `.model` card of the deck that ngspice's PSpice mode would run as the other BSIM model gets the number of its own.
pub fn apply(deck: &mut Deck, lib: &Library, root: usize) {
    for (k, l) in deck.lines.iter_mut().enumerate() {
        let file = deck.origin.get(k).copied().flatten().map_or(root, |o| o.0);
        if let Some(t) = renumbered(l, lib.files[file].features.dialect()) {
            *l = t;
            *deck.compat.entry("BSIM level".to_string()).or_insert(0) += 1;
        }
    }
}

fn renumbered(l: &str, dialect: &str) -> Option<String> {
    let low = l.to_ascii_lowercase();
    if !low.trim_start().starts_with(".model") || !(low.contains("nmos") || low.contains("pmos")) {
        return None;
    }
    // `key = value` with any spaces, brackets and commas between the pairs
    let value = |k: usize| -> (usize, usize) {
        let a = k + 1 + low[k + 1..].len() - low[k + 1..].trim_start().len();
        (a, a + low[a..].find([' ', '\t', ',', ')', '(']).unwrap_or(low.len() - a))
    };
    let mut keys: Vec<(&str, (usize, usize))> = vec![];
    for (k, _) in low.match_indices('=') {
        let head = low[..k].trim_end();
        let from = head.rfind([' ', '\t', ',', '(', ')']).map_or(0, |i| i + 1);
        keys.push((&head[from..], value(k)));
    }
    let at = |n: &str| keys.iter().rev().find(|(k, _)| *k == n).map(|(_, v)| *v);
    let num = |(a, b): (usize, usize)| crate::text::spice_num(&low[a..b]);
    let lv = at("level")?;
    let level = num(lv)?;
    if level != 7.0 && level != 8.0 {
        return None;
    }
    // `3.2.4` is 3.2
    let version = at("version").and_then(|(a, b)| version_number(&low[a..b]));
    let n = ngspice_level(level, keys.iter().map(|(k, _)| *k), version, dialect)?;
    Some(format!("{}{n}{}", &l[..lv.0], &l[lv.1..]))
}

/// `3.2.4` and `{3.2}` are 3.2.
pub fn version_number(v: &str) -> Option<f64> {
    let v = v.trim_matches(['{', '}', '"', '\'', ' ']);
    let end = v.match_indices('.').nth(1).map_or(v.len(), |(k, _)| k);
    v[..end].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_8_card_gets_the_number_of_its_model() {
        for (card, dialect, want) in [
            // the card's own VERSION and parameters, whatever the dialect: MCH3383 and FDMS86101 of a PSpice library, a 0.18 um LTspice card
            (".MODEL MX NMOS (LEVEL = 8 VERSION=3.2.4 TOX=4.1E-9 NCH=2.3E17)", "ltspice", Some(49)),
            (".MODEL MX PMOS (LEVEL = 8 VERSION=3.2 TOX=4.1E-9 NLX=1E-7 TOXM=4E-9)", "pspice", Some(49)),
            (".model b NMOS(LEVEL=8 TOXE=2n NDEP=1e18)", "generic", Some(14)),
            // DRV8304: one BSIM4 name among BSIM3v3's
            (".model m NMOS(LEVEL=7 VERSION=3.24 TOX=1.2E-8 NCH=1E17 DIOMOD=1)", "pspice", Some(49)),
            (".model m NMOS(LEVEL=7 TOXE=2n NDEP=1e18)", "generic", Some(14)),
            // VERSION, also against the names: a BSIM3v3 card with BSIM4's switches and noise names beside it
            (".model n NMOS LEVEL=8 VERSION=3.3 TOX=3e-9 NLX=1.7e-7 MINV=0.05 PERMOD=1 ACNQSMOD=0 TRNQSMOD=0 RGATEMOD=0", "generic", Some(49)),
            (".model p PMOS(vth0=-0.5 version={3.1},level=8)", "pspice", Some(49)),
            (".model b NMOS(LEVEL=8 VERSION=4.1 VTH0=0.4)", "ltspice", Some(14)),
            // the dialect
            (".model p PMOS(vth0=-0.5,level=8)", "ltspice", Some(49)),
            (".model p PMOS(vth0=-0.5,level=8)", "generic", Some(49)),
            (".model p PMOS(vth0=-0.5,level=8)", "pspice", Some(14)),
            // LEVEL=7 at its place in the card
            (".model n90 nmos vth0 = 0.26 nch = 9.7e+17 elm = 5 level = 7 tox = 2.5e-09", "pspice", Some(49)),
            (".model a NMOS(LEVEL=7 VTH0=1)", "pspice", Some(49)),
            // the numbers with one meaning, and other models
            (".model a NMOS(LEVEL=49 VTH0=1)", "pspice", None),
            (".model a NMOS(LEVEL=14 TOX=2n)", "generic", None),
            (".model a NMOS(LEVEL=3 VTO=1)", "generic", None),
            (".model q NPN(level=8)", "generic", None),
        ] {
            let got = renumbered(card, dialect);
            let level = got.as_deref().map(|t| t.to_ascii_lowercase().replace(' ', "").split("level=").nth(1).unwrap().chars().take_while(|c| c.is_ascii_digit()).collect::<String>());
            assert_eq!(level, want.map(|w: u32| w.to_string()), "{card} {dialect}");
        }
        assert_eq!(renumbered(".model p PMOS(vth0=-0.5,level=8)", "generic").as_deref(), Some(".model p PMOS(vth0=-0.5,level=49)"));
    }

    /// The renumbered card answers to its oxide thickness in the mode vendor models run in.
    #[test]
    fn a_bsim3_card_keeps_its_oxide_in_ngspice() {
        bs_ngspice::require_ngspice!();
        let card = |tox: &str| renumbered(&format!(".model m{tox} nmos(level=8 version=3.2 vth0=0.5 tox={tox})"), "generic").unwrap();
        let mut lines: Vec<String> = vec!["* oxide".into(), "vg g 0 2".into(), "vx x 0 0".into()];
        for tox in ["4n", "15n"] {
            lines.extend([card(tox), format!("vd{tox} d{tox} 0 1"), format!("m{tox} d{tox} g 0 0 m{tox} l=1u w=10u")]);
        }
        lines.extend([".dc vx 0 1 1".to_string(), ".end".into()]);
        let p = crate::ng::run(&lines, crate::ng::Mode::Ltpsa, std::time::Duration::from_secs(20)).expect("runs");
        let i = |t: &str| -p.get(&format!("i(vd{t})")).unwrap()[0];
        // BSIM3v3 in the PSpice-free modes: 1.564 mA and 0.428 mA
        assert!((i("4n") - 1.564e-3).abs() < 2e-6 && (i("15n") - 4.282e-4).abs() < 1e-6, "{} {}", i("4n"), i("15n"));
    }
}
