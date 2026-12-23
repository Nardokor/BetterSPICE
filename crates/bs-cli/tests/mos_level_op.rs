//! `bspice op` on power MOSFETs whose vendor model is a BSIM3v3 card: more gate voltage must give a lower drain voltage. Simulate ran them as BSIM4
//! (`LEVEL=8` in ngspice's PSpice mode) and the drain voltage rose with the gate: TI's CSD17303Q5 went from 42.8 mV at 3 V to 50.5 mV at 8 V.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The drain voltage of `model` in `lib` at `id` amperes, for each gate voltage.
fn drain_volts(dir: &Path, model: &str, lib: &Path, id: f64, gate: &[f64]) -> Vec<f64> {
    gate.iter()
        .map(|vg| {
            let doc = serde_json::json!({"bsc": 1, "name": "ron", "wires": [], "probes": [],
                "parts": [
                    {"id": "U1", "type": "subckt", "pins": [[0, 0], [8, 0], [16, 0]], "p": {"model": model, "lib": lib.to_string_lossy(), "pinout": "d:l g:l s:l"}},
                    {"id": "I1", "type": "idc", "pins": [[24, 0], [32, 0]], "p": {"i": id}},
                    {"id": "V1", "type": "vdc", "pins": [[40, 0], [48, 0]], "p": {"v": vg}},
                    {"id": "G1", "type": "gnd", "pins": [[16, 0]]}, {"id": "G2", "type": "gnd", "pins": [[24, 0]]}, {"id": "G3", "type": "gnd", "pins": [[48, 0]]}],
                "labels": [{"name": "D", "at": [0, 0]}, {"name": "G", "at": [8, 0]}, {"name": "G", "at": [40, 0]}, {"name": "D", "at": [32, 0]}]});
            let f = dir.join("ron.bsc");
            std::fs::write(&f, doc.to_string()).unwrap();
            let o = Command::new(env!("CARGO_BIN_EXE_bspice")).arg("op").arg(&f).env("BSPICE_PORT", "1").stdin(Stdio::null()).output().unwrap();
            let out = String::from_utf8_lossy(&o.stdout);
            let r: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}{}", String::from_utf8_lossy(&o.stderr)));
            assert_eq!(r["engine"], "ngspice", "{out}");
            let k = r["net_names"].as_array().unwrap().iter().position(|n| n == "D").unwrap();
            r["node_v"][k].as_f64().unwrap().abs()
        })
        .collect()
}

fn falls(v: &[f64]) -> bool {
    v.windows(2).all(|w| w[1] < w[0])
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bs-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A 3 mohm device written the ways vendors write it: LEVEL 7 first and last in the card, and LEVEL 8. The vendor's text needs no conversion in `RAW` and
/// conversion (a value without `=`) in the other.
#[test]
fn drain_voltage_falls_with_the_gate_voltage() {
    bs_ngspice::require_ngspice!();
    let dir = temp("mos-level");
    let mut all = vec![];
    for raw in [true, false] {
        for card in ["LEVEL=7 VERSION=3.2 @", "@ LEVEL=7", "LEVEL=8 VERSION=3.2 @", "@ LEVEL=8", "LEVEL=49 VERSION=3.2 @"] {
            let keys = "TOX=1.8e-8 NCH=1.6e17 NSUB=1e16 VSAT=8e4 UA=1.3e-9 UB=4e-18 K1=0.9 VOFF=-0.2 NFACTOR=1.8 NLX=1.7e-7 LINT=5e-8 XJ=3e-7 CAPMOD=2";
            let w = if raw { ".param wide=3" } else { ".param wide 3" };
            let text = format!(".SUBCKT PWR 1 2 3\n{w}\nM1 10 2 3 3 MP W={{wide}} L=0.5u\nRD 1 10 0.9m\n.MODEL MP NMOS ({})\n.ENDS\n", card.replace('@', keys));
            let lib = dir.join("pwr.lib");
            std::fs::write(&lib, text).unwrap();
            let v = drain_volts(&dir, "PWR", &lib, 25.0, &[3.0, 4.5, 8.0]);
            eprintln!("{} {card}: {v:?}", if raw { "as written" } else { "converted " });
            all.push((raw, card, v));
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    let want = all[4].2.clone();
    assert!(falls(&want), "{want:?}");
    for (raw, card, v) in &all {
        assert!(v.iter().zip(&want).all(|(a, b)| (a / b - 1.0).abs() < 1e-4), "raw {raw} {card}: {v:?}, LEVEL=49 {want:?}");
    }
}

/// CSD17303Q5 from the vendor library, against its datasheet (SLPS246B, 25 A): 2.7 mohm typical at 3 V on the gate, 2.0 mohm at 4.5 V, 1.7 mohm at 8 V.
#[test]
fn csd17303q5_has_its_datasheet_on_resistance() {
    bs_ngspice::require_ngspice!();
    let Some(models) = std::env::var_os("BSPICE_MODELS") else { return };
    let lib = PathBuf::from(models).join("library/raw/ti-pspice/SLLM117/CSD17303Q5.lib");
    if !lib.is_file() {
        return;
    }
    let dir = temp("csd17303");
    let v = drain_volts(&dir, "CSD17303Q5", &lib, 25.0, &[3.0, 4.5, 8.0]);
    std::fs::remove_dir_all(&dir).ok();
    let mohm: Vec<f64> = v.iter().map(|v| v / 25.0 * 1e3).collect();
    eprintln!("CSD17303Q5 at 3, 4.5 and 8 V: {mohm:?} mohm");
    assert!(falls(&v), "{v:?}");
    for (got, typical) in mohm.iter().zip([2.7, 2.0, 1.7]) {
        assert!((got / typical - 1.0).abs() < 0.05, "{mohm:?}");
    }
}
