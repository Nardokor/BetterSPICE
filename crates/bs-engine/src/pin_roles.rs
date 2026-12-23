//! Pin roles for the floating-input check (checks.rs `check_floating_inputs`, W_FLOATING_INPUT).
//!
//! An input here is a high-impedance pin whose level the part reads and that nothing inside the model sets: the model
//! draws no DC current from it, or only a leak (gmin, 1 nS, 1 GOhm). A pin the model gives a pull-up or pull-down, or a
//! documented level when open (jkff / tff set and rst, amux EN, the controller ICs' IN / EN / DIM pins), is not one.
//! Open-drain outputs pull low only, so they do not set the level of their net.
//! docs/DEVICES.md and docs/DEVICES_EXT.md list what every pin does; the device code is the reference.

use crate::circuit::Part;

/// What the floating-input check needs to know about a part's pins (indices into `Part::pins`).
#[derive(Clone, Debug, Default)]
pub struct Roles {
    /// Inputs that must not float.
    pub inputs: Vec<usize>,
    /// Outputs that only pull low (open drain or open collector): they set no level without a pull-up.
    pub od: Vec<usize>,
    /// The input is a transistor gate (MOSFET, IGBT, JFET): the warning names "gate".
    pub gate: bool,
}

/// The pin names of a part, as diagnostics name them.
pub fn names(p: &Part) -> Vec<String> {
    match p.kind.as_str() {
        "mcu" | "display" => crate::devices::ext::models_b::names_of(p),
        _ => crate::params::pin_names_of(p).unwrap_or_default(),
    }
}

/// The roles of a part's pins.
pub fn roles(p: &Part) -> Roles {
    let n = p.pins.len().min(p.nets.len());
    let nm = names(p);
    let by = |list: &[&str]| -> Vec<usize> { (0..n).filter(|&k| nm.get(k).is_some_and(|x| list.contains(&x.as_str()))).collect() };
    let starts = |pre: &str| -> Vec<usize> { (0..n).filter(|&k| nm.get(k).is_some_and(|x| x.starts_with(pre))).collect() };
    let v = p.variant.as_deref().unwrap_or("");
    let on = |key: &str, d: f64| p.num(key, d) >= 0.5;
    let mut r = Roles::default();
    match p.kind.as_str() {
        // insulated gate (MOSFET, IGBT) or a reverse-biased junction (JFET): leakage only
        "nmos" | "pmos" | "igbt" | "njf" | "pjf" if n > 1 => {
            r.inputs = vec![1];
            r.gate = true;
        }
        // inputs draw no current (a bias current only when ib is given); en of the shutdown op-amp is a gate only
        "opamp" => r.inputs = by(&["in+", "in-", "en"]),
        "comparator" => {
            r.inputs = by(&["in+", "in-"]);
            if p.num("opendrain", 0.0) != 0.0 {
                r.od = by(&["out"]);
            }
        }
        // control and sense pins of voltage-controlled sources and switches draw nothing
        "vswitch" | "vcvs" | "vccs" => r.inputs = (2..n).collect(),
        "vref" if v == "shunt" => r.inputs = by(&["ref"]),
        "timer555" => {
            r.inputs = by(&["trig", "reset", "thr"]);
            r.od = by(&["dis"]);
        }
        "not" | "and" | "or" | "nand" | "nor" | "xor" => r.inputs = (0..n.saturating_sub(1)).collect(),
        // jkff and tff set / rst read low when open (devices/logic.rs): not here
        "dff" | "counter4" | "jkff" | "tff" | "dlatch" | "srlatch" => r.inputs = by(&["d", "clk", "j", "k", "t", "en", "s", "r"]),
        "pwmgen" | "vco" => r.inputs = by(&["ctrl"]),
        "dnet" => r.inputs = crate::devices::dnet::input_pins(p),
        // behavioural blocks: a 1 GOhm leak per input
        "fsm" => r.inputs = starts("in"),
        "adc" => r.inputs = by(&["ain"]),
        "dac" => r.inputs = starts("d"),
        "sh" => r.inputs = by(&["in", "ctrl"]),
        "pfd" => r.inputs = by(&["ref", "fb"]),
        "pid" => r.inputs = by(&["in", "sp"]),
        "divider" | "filter" | "lut" | "uvlo" | "deadtime" => r.inputs = by(&["in"]),
        "softstart" => r.inputs = by(&["en"]),
        "ocp" => r.inputs = by(&["cs"]),
        "supervisor" if on("open_drain", 0.0) => r.od = by(&["OUT"]),
        // a 1 nS leak only
        "uc384x" => r.inputs = by(&["FB", "CS"]),
        "gate" | "logic" => {
            if let Some((ins, outs)) = crate::devices::ext::digital::io_pins(p) {
                r.inputs = ins;
                if on("od", 0.0) {
                    r.od = outs;
                }
            }
        }
        // the A / B ports of the level shifters are bidirectional (drivers); TXS ports have 10 kOhm pull-ups
        "lvlshift" => r.inputs = by(&["DIR", "OE"]),
        "rs485" => r.inputs = by(&["nRE", "DE", "DI"]),
        "can" => r.inputs = by(&["TXD", "S", "D", "RS"]),
        // R1IN / R2IN have 5 kOhm to GND
        "rs232" => r.inputs = by(&["T1IN", "T2IN"]),
        "isolator" => {
            r.inputs = starts("IN");
            r.inputs.extend(by(&["EN2"]));
        }
        "chip" => match v {
            "eeprom" => {
                r.inputs = by(&["A0", "A1", "A2", "SCL", "WP", "SDA"]);
                r.od = by(&["SDA"]);
            }
            "spi_flash" => r.inputs = by(&["nCS", "CLK", "DI"]),
            "rtc" => {
                r.inputs = by(&["SCL", "SDA"]);
                r.od = by(&["SDA"]);
            }
            "i2c_dev" => {
                r.inputs = by(&["SCL", "SDA", "ADDR"]);
                r.od = by(&["SDA", "INT"]);
            }
            "spi_dev" => {
                r.inputs = by(&["SCK", "MOSI", "CS"]);
                r.od = by(&["INT"]);
            }
            // generic and usb_uart: no logic input without a pull
            _ => {}
        },
        "csa" => r.inputs = by(&["IN+", "IN-", "REF", "REF1", "REF2"]),
        "mcu" => {
            let code = p.str("code").unwrap_or("");
            if !code.trim().is_empty() && crate::devices::ext::mcu_lang::detect(code, p.str("lang")) == crate::devices::ext::mcu_lang::Lang::Mcu {
                let (ins, od) = crate::devices::ext::mcu_run::pin_roles(p, &nm);
                r.inputs = ins.into_iter().filter(|&k| k < n).collect();
                r.od = od.into_iter().filter(|&k| k < n).collect();
            }
        }
        // EN is optional (open reads enabled)
        "amux" => r.inputs = by(&["S0", "S1", "S2", "S3", "IN", "IN1", "IN2", "C0", "C1", "C2", "C3"]),
        "ldo" => {
            r.inputs = by(&["ADJ"]);
            r.od = by(&["PG"]);
        }
        "buckic" => {
            r.inputs = by(&["FB"]);
            r.od = by(&["PG"]);
        }
        "loadsw" => r.inputs = by(&["ON", "EN", "CE"]),
        "hsctl" => {
            r.inputs = by(&["SENSE", "EN", "FB", "OVLO"]);
            r.od = by(&["PGD"]);
        }
        "ws2812" => r.inputs = by(&["DIN"]),
        "boostic" | "offline" => r.inputs = by(&["FB"]),
        "charger" => {
            r.inputs = by(&["TEMP", "CE"]);
            r.od = by(&["STDBY", "CHRG", "STAT"]);
        }
        "batprot" => r.inputs = by(&["CS"]),
        "hbridge2" => r.inputs = by(&["AIN1", "AIN2", "BIN1", "BIN2", "nSLEEP", "PWMA", "PWMB", "STBY"]),
        "stepdrv" => r.inputs = by(&["EN", "MS1", "MS2", "MS3", "RST", "SLP", "STEP", "DIR"]),
        "timer556" => {
            r.inputs = by(&["THR1", "RST1", "TRIG1", "TRIG2", "RST2", "THR2"]);
            r.od = by(&["DIS1", "DIS2"]);
        }
        "inamp" => r.inputs = by(&["in+", "in-", "ref"]),
        "mult" => r.inputs = by(&["x1", "x2", "y1", "y2", "z"]),
        "ota" => r.inputs = by(&["in+", "in-", "iabc"]),
        "digipot" => {
            r.inputs = by(&["nINC", "U_nD", "nCS", "SCK", "SDI_SDO", "SCL", "SDA"]);
            r.od = by(&["SDA"]);
        }
        "touch" => r.inputs = by(&["AHLB", "TOG"]),
        // hd44780 RS, RW, D0..D7 and the I2C OLED lines have pull-ups
        "display" => {
            r.inputs = match if v.is_empty() { "hd44780" } else { v } {
                "hd44780" => by(&["E"]),
                "oled_spi" => by(&["D0", "D1", "RES", "DC", "CS"]),
                "tft_spi" => by(&["CS", "RESET", "DC", "SDI", "SCK"]),
                "epaper" => by(&["DIN", "CLK", "CS", "DC", "RST"]),
                _ => Vec::new(),
            }
        }
        "darr" => r.od = starts("out"),
        "opto" if v == "logic" => r.od = by(&["out"]),
        // the linear output is push-pull whatever `od` says (sensors.rs Hall::load)
        "hall" if v != "linear" && on("od", if v == "omni" { 0.0 } else { 1.0 }) => r.od = by(&["OUT"]),
        "bldc" => r.od = by(&["ha", "hb", "hc"]),
        _ => {}
    }
    r
}

/// A pin name as the warning shows it: logic pin names in capitals (CLK, J, EN), input names as they are (in1, in+).
pub fn shown(name: &str) -> String {
    if name.chars().any(|c| c.is_ascii_uppercase()) || name.starts_with("in") {
        name.to_string()
    } else {
        name.to_ascii_uppercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: &str, variant: Option<&str>, p: &str) -> Part {
        let n = crate::params::pin_names(kind, variant).map_or(0, |v| v.len());
        Part { id: "U1".into(), kind: kind.into(), variant: variant.map(Into::into), pins: (0..n).map(|k| [k as i32, 0]).collect(), nets: (1..=n).collect(), p: serde_json::from_str(p).unwrap() }
    }

    fn inputs(kind: &str, variant: Option<&str>, p: &str) -> Vec<String> {
        let x = part(kind, variant, p);
        let nm = names(&x);
        roles(&x).inputs.iter().map(|&k| nm[k].clone()).collect()
    }

    /// Every name the table lists is a pin of its type (a typo would silently drop an input).
    #[test]
    fn listed_inputs_are_pins_of_their_type() {
        let want: &[(&str, Option<&str>, &str, &[&str])] = &[
            ("nmos", None, "{}", &["g"]),
            ("opamp", Some("sd"), "{}", &["in+", "in-", "en"]),
            ("comparator", None, "{}", &["in+", "in-"]),
            ("timer555", None, "{}", &["trig", "reset", "thr"]),
            ("jkff", None, "{}", &["j", "clk", "k"]),
            ("tff", None, "{}", &["t", "clk"]),
            ("dlatch", None, "{}", &["d", "en"]),
            ("srlatch", None, "{}", &["s", "r"]),
            ("counter4", None, "{}", &["clk"]),
            ("gate", Some("and3"), "{}", &["in1", "in2", "in3"]),
            ("gate", Some("tri_buf"), "{}", &["in", "oe"]),
            ("logic", Some("74"), "{}", &["1nCLR", "1D", "1CLK", "1nPRE", "2nCLR", "2D", "2CLK", "2nPRE"]),
            ("lvlshift", Some("1t45"), "{}", &["DIR"]),
            ("lvlshift", Some("txs2"), "{}", &["OE"]),
            ("rs485", None, "{}", &["nRE", "DE", "DI"]),
            ("can", Some("5v"), "{}", &["TXD", "S"]),
            ("can", Some("3v3"), "{}", &["D", "RS"]),
            ("rs232", Some("max232"), "{}", &["T2IN", "T1IN"]),
            ("isolator", Some("4ch"), "{}", &["INA", "INB", "INC", "IND", "EN2"]),
            ("chip", Some("eeprom"), "{}", &["A0", "A1", "A2", "SDA", "SCL", "WP"]),
            ("chip", Some("spi_flash"), "{}", &["nCS", "DI", "CLK"]),
            ("chip", Some("i2c_dev"), "{}", &["SCL", "SDA", "ADDR"]),
            ("chip", Some("spi_dev"), "{}", &["SCK", "MOSI", "CS"]),
            ("csa", Some("bidir"), "{}", &["IN+", "IN-", "REF"]),
            ("amux", Some("1x8"), "{}", &["S0", "S1", "S2"]),
            ("amux", Some("spdt"), "{}", &["IN"]),
            ("ldo", Some("adj3"), "{}", &["ADJ"]),
            ("buckic", Some("sync"), "{}", &["FB"]),
            ("loadsw", Some("efuse"), "{}", &["EN"]),
            ("loadsw", Some("ideal_diode"), "{}", &["CE"]),
            ("hsctl", Some("hotswap"), "{}", &["SENSE", "EN", "FB", "OVLO"]),
            ("hsctl", Some("ideal_diode"), "{}", &["SENSE", "EN", "FB", "OVLO"]),
            ("ws2812", None, "{}", &["DIN"]),
            ("boostic", None, "{}", &["FB"]),
            ("charger", Some("tp4056"), "{}", &["TEMP", "CE"]),
            ("batprot", None, "{}", &["CS"]),
            ("hbridge2", Some("pwm_dir"), "{}", &["AIN1", "AIN2", "PWMA", "BIN1", "BIN2", "PWMB", "STBY"]),
            ("hbridge2", Some("in_in"), "{}", &["AIN1", "AIN2", "BIN1", "BIN2", "nSLEEP"]),
            ("stepdrv", None, "{}", &["EN", "MS1", "MS2", "MS3", "RST", "SLP", "STEP", "DIR"]),
            ("offline", None, "{}", &["FB"]),
            ("timer556", None, "{}", &["THR1", "RST1", "TRIG1", "TRIG2", "RST2", "THR2"]),
            ("inamp", Some("rg"), "{}", &["in+", "in-", "ref"]),
            ("mult", None, "{}", &["x1", "x2", "y1", "y2", "z"]),
            ("ota", None, "{}", &["in+", "in-", "iabc"]),
            ("digipot", Some("spi"), "{}", &["nCS", "SCK", "SDI_SDO"]),
            ("touch", None, "{}", &["AHLB", "TOG"]),
            ("display", Some("epaper"), "{}", &["DIN", "CLK", "CS", "DC", "RST"]),
            ("display", Some("hd44780"), "{}", &["E"]),
            ("uc384x", None, "{}", &["FB", "CS"]),
            ("pwmgen", None, "{}", &["ctrl"]),
            ("sh", None, "{}", &["in", "ctrl"]),
            ("pid", None, "{}", &["in", "sp"]),
            ("softstart", None, "{}", &["en"]),
            ("ocp", None, "{}", &["cs"]),
            // internal pulls or defaults: no input
            ("gatedrv", None, "{}", &[]),
            ("hbridge", None, "{}", &[]),
            ("pwmctl", None, "{}", &[]),
            ("ldo", Some("en5"), "{}", &[]),
            ("display", Some("oled_i2c"), "{}", &[]),
            ("audioamp", Some("btl"), "{}", &[]),
        ];
        for (k, v, p, names) in want {
            let mut got = inputs(k, *v, p);
            let mut w: Vec<String> = names.iter().map(|s| s.to_string()).collect();
            got.sort();
            w.sort();
            assert_eq!(got, w, "{k} {v:?}");
        }
    }

    #[test]
    fn open_drain_outputs() {
        let od = |k: &str, v: Option<&str>, p: &str| {
            let x = part(k, v, p);
            let nm = names(&x);
            roles(&x).od.iter().map(|&i| nm[i].clone()).collect::<Vec<_>>()
        };
        assert_eq!(od("gate", Some("nand2"), r#"{"od":1}"#), vec!["out"]);
        assert!(od("gate", Some("nand2"), "{}").is_empty());
        assert_eq!(od("comparator", None, r#"{"opendrain":1}"#), vec!["out"]);
        assert_eq!(od("ldo", Some("en_pg"), "{}"), vec!["PG"]);
        assert_eq!(od("hall", None, "{}"), vec!["OUT"]);
        assert!(od("hall", Some("omni"), "{}").is_empty());
        assert!(od("hall", Some("linear"), "{}").is_empty());
    }
}
