//! A part's readouts (`Device::readouts`: a motor's speed, a relay's armature, a thermistor's temperature) as signals.
//!
//! Every readout is a series of its own in a transient, a DC sweep and the operating point, named `@ID[key]` (the
//! ngspice spelling of a device's internal quantity, `@m1[id]`): `@M1[rpm]`, `@K1[state]`, `@TH1[T]`. The live view
//! reads the same values per frame (`Frame.extra`), the UI's quantity probes (`"kind": "q"`) plot them and the agent
//! tools and the command line take the names in `get_waveform` and `measure`. Units come from [`unit`], which the UI
//! mirrors in `ui/src/panels/inspector/ext-readouts.ts` (a test compares the two tables).

use crate::circuit::Circuit;
use crate::engine::Engine;

/// The signal name of readout `key` of part `id`: `@M1[rpm]`.
pub fn signal(id: &str, key: &str) -> String {
    format!("@{id}[{key}]")
}

/// `@M1[rpm]` -> ("M1", "rpm"); None for any other name.
pub fn parse(name: &str) -> Option<(&str, &str)> {
    let s = name.trim().strip_prefix('@')?.strip_suffix(']')?;
    let (id, key) = s.rsplit_once('[')?;
    (!id.is_empty() && !key.is_empty()).then_some((id, key))
}

/// True for a readout signal name (`@ID[key]`).
pub fn is_signal(name: &str) -> bool {
    parse(name).is_some()
}

/// The unit of readout `key` of a part of type `kind`: SI symbols with the app's spelling ("N·m", "°C"), "rpm" and "°"
/// for speeds and angles, "" for a pure number (a state 0 / 1, a fraction 0 to 1, a count).
pub fn unit(kind: &str, key: &str) -> &'static str {
    // keys whose meaning depends on the type
    match (kind, key) {
        ("lamp", "T") => return "K",
        ("hall", "b") => return "mT",
        ("solar", "g") => return "W/m²",
        ("display" | "ws2812" | "led_rgbw", "r" | "g" | "b") => return "",
        ("solenoid", "x") => return "mm",
        ("xfmr_wdg", "Im") => return "A",
        ("xfmr_wdg", "Vm") => return "V",
        ("xfmr_wdg", "Flux") => return "Wb",
        ("xfmr_wdg", "B") => return "T",
        ("xfmr_wdg", "Lm") => return "H",
        ("xfmr_wdg", "Pcore") => return "W",
        _ => {}
    }
    match key {
        "rpm" => "rpm",
        "angle" | "target" | "angle_e" | "step_angle" => "°",
        "torque" | "t_em" | "t_load" => "N·m",
        "p_mech" | "p" | "p_drive" | "p_el" | "p_heat" | "p_loss" | "p_cond" | "p_sw" => "W",
        "back_emf" | "v" | "vout" | "vdd" | "emf" | "vab" | "vdiff" | "vref" | "comp" | "cs_th" | "vin" | "vm" => "V",
        "i_coil" | "i_ph" | "ic" | "if" | "i" | "i_chg" | "i_sw" | "idd" | "icc" | "i_cm" | "i_dm" | "i_out" | "i_abc" | "i_load"
        | "i_sense" | "i_a" | "i_b" => "A",
        "tj" | "T" | "temp" => "°C",
        "dT" => "K",
        "r" | "rs" => "Ω",
        "lux" => "lx",
        "energy" | "e_on" | "e_off" | "e_rr" | "e_cond" | "e_sw" => "J",
        "f_osc" | "f" => "Hz",
        "force" => "N",
        "x" => "mm",
        "speed" => "m/s",
        "i2t_arc" => "A²s",
        "hours" => "h",
        "minutes" => "min",
        "seconds" => "s",
        // a PWM output's period, named by its pin (out_period, PB1_period)
        k if k.ends_with("_period") => "s",
        _ => "",
    }
}

/// Every readout of `c` as (part index, slot, signal name, unit), in part order and each part's readout order.
/// Building the devices is what fixes the readout list, so this builds them (no matrix); a circuit with a part that
/// cannot be built has none (the analysis then fails with its own message).
pub fn series(c: &Circuit) -> Vec<(usize, usize, String, &'static str)> {
    match Engine::readout_names_of(c) {
        Some(n) => from_names(c, &n),
        None => Vec::new(),
    }
}

/// [`series`] from the names an engine of `c` gives (`Engine::readout_names`).
pub fn from_names(c: &Circuit, names: &[Vec<String>]) -> Vec<(usize, usize, String, &'static str)> {
    let mut out = Vec::new();
    for (i, (p, ns)) in c.parts.iter().zip(names).enumerate() {
        for (k, n) in ns.iter().enumerate() {
            out.push((i, k, signal(&p.id, n), unit(&p.kind, n)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        assert_eq!(signal("M1", "rpm"), "@M1[rpm]");
        assert_eq!(parse("@M1[rpm]"), Some(("M1", "rpm")));
        assert_eq!(parse(" @S1/M2[angle] "), Some(("S1/M2", "angle")));
        assert_eq!(parse("V(OUT)"), None);
        assert_eq!(parse("@[rpm]"), None);
        assert_eq!(parse("@M1[]"), None);
        assert_eq!(unit("dcmotor", "rpm"), "rpm");
        assert_eq!(unit("lamp", "T"), "K");
        assert_eq!(unit("ntc", "T"), "°C");
        assert_eq!(unit("relay", "state"), "");
    }

    /// The transient's readout series hold, point for point, what the parts report at that point: the same engine
    /// stepped by hand (op, start, step) and asked for its readouts after every accepted step, as the live view does
    /// for its frames. A DC motor switched on at 1 ms (speed, torque, angle, back-EMF) and a relay closing.
    #[test]
    fn transient_readouts_are_the_parts_readouts() {
        let json = r#"{"bsc":1,"name":"t","parts":[
            {"id":"V1","type":"vpulse","pins":[[0,0],[0,4]],"p":{"v1":0,"v2":12,"delay":1e-3,"rise":1e-5,"fall":1e-5,"width":1,"period":2}},
            {"id":"M1","type":"dcmotor","pins":[[0,0],[0,4]],"p":{}},
            {"id":"K1","type":"relay","variant":"spst_no","pins":[[0,0],[0,4],[4,0],[4,4]],"p":{"vcoil":12,"rcoil":400}},
            {"id":"R1","type":"res","pins":[[4,4],[0,4]],"p":{"r":100}},
            {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#;
        let c = crate::load(json).unwrap();
        let o = crate::analysis::SimOptions::default();
        let (stop, ms) = (0.05, 2e-4);
        let w = crate::analysis::tran_with(&c, stop, ms, &o).unwrap();
        let ro = series(&c);
        let names: Vec<&str> = ro.iter().map(|r| r.2.as_str()).collect();
        for n in ["@M1[rpm]", "@M1[torque]", "@M1[angle]", "@M1[back_emf]", "@K1[state]", "@K1[a]", "@K1[i_coil]"] {
            assert!(names.contains(&n), "{n} not in {names:?}");
            assert!(w.get(n).is_some(), "{n} not in the transient");
        }
        assert_eq!(w.get("@M1[rpm]").unwrap().unit, "rpm");
        assert_eq!(w.get("@M1[angle]").unwrap().unit, "°");
        assert_eq!(w.get("@K1[i_coil]").unwrap().unit, "A");
        // series_names lists them after the currents, in the transient's order
        let all = crate::analysis::series_names(&c);
        assert_eq!(all, w.series.iter().map(|s| s.name.clone()).collect::<Vec<_>>());
        // the same engine by hand
        let mut e = crate::analysis::engine_for(&c, &o).unwrap();
        e.op().unwrap();
        e.stop_bp = stop;
        e.start_tran_until(ms, stop);
        let mut buf = Vec::new();
        let mut k = 0;
        let check = |e: &Engine, k: usize, buf: &mut Vec<(&'static str, f64)>| {
            assert_eq!(e.t, w.t[k], "point {k}");
            for (pi, slot, name, _) in &ro {
                e.readouts_of(*pi, buf);
                let want = buf[*slot].1;
                let got = w.get(name).unwrap().values[k];
                assert!(got == want || (got.is_nan() && want.is_nan()), "{name} at t = {}: series {got}, part {want}", e.t);
            }
        };
        check(&e, k, &mut buf);
        while e.t < stop - stop * 1e-12 {
            e.step().unwrap();
            k += 1;
            check(&e, k, &mut buf);
        }
        assert_eq!(k + 1, w.t.len());
        // keeping only one readout records the same values
        let keep: Vec<bool> = all.iter().map(|n| n == "@M1[rpm]").collect();
        let wk = crate::analysis::tran_keep(&c, stop, ms, &o, Some(&keep)).unwrap();
        assert_eq!(wk.get("@M1[rpm]").unwrap().values, w.get("@M1[rpm]").unwrap().values);
        // the operating point lists them too (V1 is 0 V at t = 0: the motor stands, the relay is open)
        let op = crate::analysis::op_with(&c, &o).unwrap();
        let rpm = op.readouts.iter().find(|r| r.name == "@M1[rpm]").unwrap();
        assert_eq!((rpm.unit.as_str(), rpm.value), ("rpm", 0.0));
        assert_eq!(op.readouts.iter().find(|r| r.name == "@K1[state]").unwrap().value, 0.0);
    }
}
