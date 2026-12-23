//! The circuit a part has to pass in before it runs live.
//!
//! A sweep between the pins says little about a part that switches or regulates: TPS54540 passed it and ran at less than
//! half its frequency in a converter. A part one of these circuits fits is live only when that circuit passes:
//!
//! | part | circuit | file |
//! |---|---|---|
//! | switching regulator, one output or two of the same kind | buck or boost converter | `switcher.rs` |
//! | half-bridge driver | half bridge | `driver.rs` |
//! | linear regulator, reference with named pins | regulator circuit | `linear.rs` |
//!
//! A block of its own family (`regulators.rs`) is measured on a bench of that kind already and stays live by it, except for a
//! switching regulator. A switching part none of the circuits fits keeps the pin check, and its text says so
//! ([`NOT_IN_A_CONVERTER`]).

use super::{driver, linear, switcher, EquivOut, HOW_MAX};

/// The start of a reason that says the circuit gave no result: too slow, stopped or never settled. A later run with more
/// time can still bring the part in.
pub const NOT_COMPARED: &str = "not compared in a ";

/// What the record of a switching part says when no converter bench fits it.
pub const NOT_IN_A_CONVERTER: &str = "Not compared in a converter.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Circuit {
    Converter,
    Driver,
    Regulator,
}

impl Circuit {
    /// `not compared in a converter`
    pub fn not_compared(self) -> String {
        let name = match self {
            Circuit::Converter => "converter",
            Circuit::Driver => "half bridge",
            Circuit::Regulator => "regulator circuit",
        };
        format!("{NOT_COMPARED}{name}")
    }
}

/// Pins of load switches, e-fuses and hot-swap controllers: input, output and ground of a linear regulator, but the output
/// follows the input.
const SWITCH_PINS: &[&str] = &["TIMER", "OVLO", "OVP", "ILIM", "ILIMIT", "FAULT", "FLT", "FLTB", "NFAULT", "DVDT", "QOD", "ON", "IMON"];

/// The circuit that decides whether a part runs live, none when no circuit fits it.
pub fn circuit_of(kind: &str, mpn: &str, pins: &[String]) -> Option<Circuit> {
    if switcher::plan_of(kind, pins).is_some() {
        return Some(Circuit::Converter);
    }
    if driver::nets_of(pins).is_some() {
        return Some(Circuit::Driver);
    }
    if switches(kind, pins) || pins.iter().any(|p| SWITCH_PINS.contains(&plain(p).as_str())) {
        return None;
    }
    linear::fits(kind, mpn, pins).then_some(Circuit::Regulator)
}

/// The capital letters and digits of a pin name.
fn plain(p: &str) -> String {
    p.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase()
}

/// A switching regulator, controller or power stage by its pins.
fn switches(kind: &str, pins: &[String]) -> bool {
    if kind != "regulator" {
        return false;
    }
    use switcher::Role::*;
    let names: Vec<String> = pins.iter().map(|p| plain(p)).collect();
    let roles: Vec<switcher::Role> = pins.iter().map(|p| switcher::role_of(p)).collect();
    let has = |r: &[switcher::Role]| roles.iter().any(|x| r.contains(x));
    let named = |n: &[&str]| names.iter().any(|x| n.contains(&x.as_str()));
    has(&[Boot, Hg, Lg, Rt, Ron, Csp])
        || has(&[Sw]) && has(&[Fb, Comp])
        || has(&[Fb]) && has(&[Comp]) && !named(&["GATE"])
        || named(&["DR", "DRV", "PGATE", "OSC", "OCT", "CT", "PWM", "SYNCO"])
        // a sequencer of clocked outputs (TPS65193)
        || names.iter().filter(|n| n.starts_with("CKV")).count() > 1
}

/// The record of a pin check, with the note when the part switches and no converter bench fits it.
pub fn noted(kind: &str, pins: &[String], mut o: EquivOut) -> EquivOut {
    if o.family == "network" && switches(kind, pins) {
        o.detail = format!("{} {NOT_IN_A_CONVERTER}", o.detail.trim_end());
        let room = HOW_MAX - NOT_IN_A_CONVERTER.len() - 1;
        if o.how.chars().count() > room {
            // whole sentences only: the figures stay in the detail
            let cut: String = o.how.chars().take(room).collect();
            o.how = cut.rfind(". ").map_or(String::new(), |i| cut[..=i].to_string());
        }
        o.how = format!("{} {NOT_IN_A_CONVERTER}", o.how.trim_end()).trim_start().to_string();
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn each_part_has_the_circuit_of_its_kind() {
        for (kind, mpn, p, c) in [
            ("regulator", "TPS54540_TRANS", "BOOT COMP EN GND SW RT VIN FB PWRPD", Some(Circuit::Converter)),
            ("regulator", "LM5010A", "SGND RTN FB SS SW ISEN BST VCC VIN RON_SD", Some(Circuit::Converter)),
            ("regulator", "TPS53014_TRANS", "DRVH DRVL EN PGND SS SW VBST VFB VIN VREG5", Some(Circuit::Converter)),
            ("other", "IR2102", "VCC HIN LIN com VB HO VS LO", Some(Circuit::Driver)),
            ("regulator", "LM5108", "VDD HI LI VSS HB HO HS LO EN NC", Some(Circuit::Driver)),
            ("regulator", "LM2103", "GVDD INH INL- GND BST GH SH GL", Some(Circuit::Driver)),
            ("regulator", "LM7905C", "Input Output Ground", Some(Circuit::Regulator)),
            ("regulator", "LM317", "1 2 3", Some(Circuit::Regulator)),
            ("regulator", "TPS72301", "GND IN EN FB OUT", Some(Circuit::Regulator)),
            // numbered references may be shunts, hot-swap controllers and op-amps do not regulate
            ("reference", "AD581", "1 4 8", None),
            ("regulator", "LM5069-2_TRANS", "VIN UVLO OVLO TIMER GND PWR PGD OUT GATE SENSE", None),
            ("regulator", "LM5050-2", "nFGD GND OFF IN GATE OUT", None),
            ("regulator", "LT1008", "3 2 7 4 6 1 8", None),
            // no bench of ours fits these
            ("regulator", "LM3478_AVG_SEPIC", "COMP AGND PGND SW1 SW2 FB VIN VOUT FA_SD DR ISEN", None),
            ("regulator", "LM3489", "PGATE EN FB PGND ADJ ISEN VIN GND", None),
        ] {
            assert_eq!(circuit_of(kind, mpn, &pins(p)), c, "{mpn}");
        }
    }

    #[test]
    fn a_switching_part_without_a_bench_says_so() {
        let o = |family: &str, how: &str| EquivOut { family: family.into(), how: how.into(), detail: "Measured.".into(), ..Default::default() };
        for p in ["DR FB EN/MODE PGND VG AGND ISEN COMP VCC VIN", "VSNS SW MODE COMP VDDQ GND", "EN_UVLO VIN SS COMP AGND FB CS SW2 HDRV2 BOOT2 LDRV2 PGND VCC LDRV1 BOOT1 HDRV1 SW1", "CS+ CS- SWN COMP FB", "CKVB1 CKV1 STV AGND VON VOFF"] {
            let r = noted("regulator", &pins(p), o("network", "Measured on the vendor model."));
            assert_eq!((r.how.as_str(), r.detail.as_str()), ("Measured on the vendor model. Not compared in a converter.", "Measured. Not compared in a converter."), "{p}");
        }
        for (kind, p) in [("regulator", "nPGD EN GATE TIMER VIN SENSE UVLO OUT OVP GND"), ("regulator", "3 2 7 4 6 1 8"), ("regulator", "V+ SW1 IN1A+ IN1A- out1 SWC GND"), ("opamp", "SW FB COMP")] {
            assert_eq!(noted(kind, &pins(p), o("network", "Measured.")).how, "Measured.", "{p}");
        }
        assert_eq!(noted("regulator", &pins("CS+ CS- SWN COMP FB"), o("hsctl", "Measured.")).how, "Measured.");
        // a full text loses its last sentence, not half of one
        let long = format!("Measured on the vendor model at 5 V. {}. Not modelled: nothing.", "x".repeat(170));
        let r = noted("regulator", &pins("CS+ CS- SWN COMP FB"), o("network", &long));
        assert!(r.how.chars().count() <= HOW_MAX && r.how.ends_with("x. Not compared in a converter."), "{}", r.how);
    }
}
