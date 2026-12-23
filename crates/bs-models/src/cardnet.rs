//! A `.model D` card that no live diode takes, an LTspice ideal diode, as a network of one element: the card gets a two-pin
//! subcircuit around it and goes the way of every vendor network, translation, bench and limits included.

use crate::deck::Deck;

/// The card's deck with `.subckt <name>_net a k` around one diode of it, and the subcircuit's name. None for a card with nodes of
/// its own to connect (anything but a diode).
pub fn diode_deck(deck: &Deck, model: &str) -> Option<(Deck, String)> {
    let is_card = |l: &&String| {
        let mut w = l.split_whitespace();
        w.next().is_some_and(|c| c.eq_ignore_ascii_case(".model"))
            && w.next().is_some_and(|n| n.eq_ignore_ascii_case(model))
            && w.next().is_some_and(|t| t.split('(').next().is_some_and(|t| t.eq_ignore_ascii_case("d")))
    };
    deck.lines.iter().find(is_card)?;
    let name = format!("{}_net", model.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>());
    let mut d = deck.clone();
    for l in [format!(".subckt {name} a k"), format!("D1 a k {model}"), ".ends".to_string()] {
        d.push(l, None);
    }
    Some((d, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diode_card_gets_a_two_pin_subcircuit_and_a_transistor_card_does_not() {
        let mut d = Deck::default();
        d.push(".model u36:d D(Ron=0.1 Roff=1G Vfwd=0.7)", None);
        d.push(".model Q1 NPN(BF=100)", None);
        let (n, name) = diode_deck(&d, "u36:d").unwrap();
        assert_eq!(name, "u36_d_net");
        assert_eq!(&n.lines[2..], [".subckt u36_d_net a k", "D1 a k u36:d", ".ends"]);
        assert!(diode_deck(&d, "Q1").is_none());
    }
}
