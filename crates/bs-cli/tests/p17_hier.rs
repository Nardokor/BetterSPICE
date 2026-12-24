//! P17: the hierarchical SPICE export on the CLI surface (`bspice export-spice --hier`), and the flat default's byte
//! identity with the W36 baseline for all 21 hierarchical examples.
//!
//! The expected SHA-256 / length pairs are the official baseline decks under `notes\baseline-P17\flat\*.cir` (W36,
//! commit 6986b9900, written with `bspice export-spice <example> -o <baseline>.cir`). `notes\` is not part of the
//! repository, so the hashes live in this test; they are the regression gate for "flat stays byte-identical".
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn fixture(name: &str) -> PathBuf {
    repo().join("crates").join("bs-engine").join("tests").join("circuits").join("p17").join(name)
}

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_bspice"))
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let o = Command::new(bin()).args(args).output().unwrap();
    (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

/// One CLI run whose stdout is a deck, byte for byte (the hash gate must not go through a lossy string).
fn run_bytes(args: &[&str]) -> (Option<i32>, Vec<u8>, String) {
    let o = Command::new(bin()).args(args).output().unwrap();
    (o.status.code(), o.stdout, String::from_utf8_lossy(&o.stderr).into_owned())
}

fn hex(d: impl AsRef<[u8]>) -> String {
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// `bspice export-spice --hier` on a sheet file placed twice: one definition, two placements, the CLI deck shape (no
/// analysis, no `.end`); without the switch the two placements are the flat prefixed cards and there is no `.subckt`.
#[test]
fn hier_on_a_sheet_placed_twice_is_one_subckt_and_two_x_lines() {
    let f = fixture("sheet-twice.bsc");
    assert!(f.is_file(), "missing fixture {}", f.display());
    let p = f.to_string_lossy().to_string();

    let (code, flat, err) = run(&["export-spice", &p]);
    assert_eq!(code, Some(0), "{err}");
    assert!(!flat.contains(".subckt"), "flat by default:\n{flat}");
    assert!(flat.contains("RS1_R1 VIN MID 2e3") && flat.contains("RS2_R1 MID OUT 2e3"), "{flat}");

    let (code, hier, err) = run(&["export-spice", &p, "--hier"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(hier.matches(".subckt ").count(), 1, "one definition for the sheet file placed twice:\n{hier}");
    assert_eq!(hier.matches(".ends").count(), 1, "{hier}");
    assert_eq!(hier.lines().filter(|l| l.starts_with("XS")).count(), 2, "one X line per placement:\n{hier}");
    assert!(hier.contains(".subckt Amp IN OUT"), "{hier}");
    assert!(hier.contains("R1 IN OUT 2e3"), "{hier}");
    assert_ne!(
        hier.lines().find(|l| l.starts_with("XS1 ")).map(|l| l.to_string()),
        hier.lines().find(|l| l.starts_with("XS2 ")).map(|l| l.to_string()),
        "the two placements sit on different nets:\n{hier}"
    );
    // the CLI flat shape: no analysis, no `.end`; the caller adds what it needs
    assert!(!hier.lines().any(|l| l.starts_with(".tran") || l.starts_with(".ac") || l.starts_with(".op")), "{hier}");
    assert!(!hier.contains(".end\n") && !hier.trim_end().ends_with(".end"), "{hier}");

    // `--hier` is a switch: it does not swallow the `-o` that follows it
    let out = std::env::temp_dir().join(format!("p17-hier-{}.cir", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let (code, out_text, err) = run(&["export-spice", &p, "--hier", "-o", &out.to_string_lossy()]);
    assert_eq!(code, Some(0), "{out_text}{err}");
    assert!(err.contains("wrote"), "{err}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), hier, "the file is the same deck as stdout");
    let _ = std::fs::remove_file(&out);
}

/// A circuit Simulate runs on the accurate (vendor) deck is refused with `--hier`, with the part named and no deck
/// written; the flat default still writes that accurate deck.
#[test]
fn hier_refuses_a_vendor_circuit_naming_the_part() {
    let f = fixture("vendor-in-sheet.bsc");
    let p = f.to_string_lossy().to_string();

    let (code, flat, err) = run(&["export-spice", &p]);
    assert_eq!(code, Some(0), "{flat}{err}");
    assert!(flat.contains(".subckt BUF"), "the flat deck is the accurate one:\n{flat}");

    let (code, out, err) = run(&["export-spice", &p, "--hier"]);
    assert_eq!(code, Some(1), "{out}{err}");
    let diag = out.lines().find(|l| l.contains("E_MODEL")).unwrap_or_else(|| panic!("no E_MODEL diag:\n{out}\n{err}"));
    assert!(diag.contains("S1/U1 (BUF)"), "{diag}");
    assert!(diag.contains("hierarchical export does not write vendor models"), "{diag}");
    assert!(diag.contains("without --hier"), "the fix says how to export it:\n{diag}");
    assert!(!out.contains("* exported by bs-engine"), "no deck was written:\n{out}");

    // with -o nothing is created either
    let w = std::env::temp_dir().join(format!("p17-vendor-{}.cir", std::process::id()));
    let _ = std::fs::remove_file(&w);
    let (code, _, _) = run(&["export-spice", &p, "--hier", "-o", &w.to_string_lossy()]);
    assert_eq!(code, Some(1));
    assert!(!w.exists(), "a refused export wrote {}", w.display());

    // `--hier` takes no value
    let (code, _, err) = run(&["export-spice", &p, "--hier=false"]);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("--hier") && err.contains("no value"), "{err}");
}

/// `bspice export-spice --help` names the option, so the flat default stays documented.
#[test]
fn the_export_help_names_the_hierarchical_option() {
    let (code, out, err) = run(&["export-spice", "--help"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("--hier") && out.contains("one .subckt per sheet definition"), "{out}");
}

/// `(example, baseline SHA-256, baseline bytes)` for the 21 `examples/**/*.bsc` with `"sheets"` (W36 baseline).
/// The four data converters with comparators carry the supply current of fc1ae9c33: 29 lines, one per comparator.
const FLAT_BASELINE: [(&str, &str, usize); 21] = [
    ("examples/combinational-logic/adder-subtractor-4bit.bsc", "1486aab5488fe1f7509a2d2265826b3a34ecba29650ea9ad7ff0cdf0e230f640", 4363),
    ("examples/combinational-logic/alu-slice-1bit.bsc", "a5c8e134031407b4fb5433778494cc35e4c896e7601244be2266c7abb43e9297", 1790),
    ("examples/combinational-logic/comparator-4bit.bsc", "796f4822da22c1f9c810e96de275ce5fb2c99b53abb17095335bd228d0933c3e", 3484),
    ("examples/combinational-logic/ripple-carry-adder-4bit.bsc", "4ec38bde247a41bafa69d38b3dba8967d14101c2fc2581653b779b4945b5a801", 3976),
    ("examples/counters-and-registers/digital-stopwatch-seconds.bsc", "8599ccdc11ac606ef99a7c6e6abd00f13dfc26001137e3fba9faf6eda6a365a7", 1468),
    ("examples/counters-and-registers/johnson-counter-decoded.bsc", "2bbe4ec52d606fc0ca1e4e708c6f971c6c54f9ea68abcb4d263a88672cc7f27d", 6430),
    ("examples/data-converters/flash-adc-3bit.bsc", "b36e2f57c3637bc51082b19e4493c2ddfaafc78d7a12bbf78298ec3ab1383ca5", 13827),
    ("examples/discrete-data-converters/flash-adc-4bit-15-comparators-gate-encoder.bsc", "8bc73e279e7756917c94ef9cd5d0459f0b9f618e40104d83f27f461f9c6630d1", 29839),
    ("examples/discrete-data-converters/pipeline-adc-three-1p5bit-stages.bsc", "9114c292b9f34d2169945bbb3f9492f8da44941b5c60841883ced8b266045a77", 20540),
    ("examples/discrete-data-converters/r2r-current-mode-dac-4bit-opamp.bsc", "6c87508d8cd53910ea6c03b911d8e66616190bcefeef94d171b9efc44b74f20a", 5718),
    ("examples/discrete-data-converters/resistor-string-dac-3bit-decoder.bsc", "a1ea8faedf4472e0ce2bb880b211ec2711a828d493e38bede48ace217b95afcd", 5503),
    ("examples/discrete-data-converters/sar-adc-4bit-flip-flops-and-gates.bsc", "4a04eedec0d5de9ddfa32f07bb812bb3fd65c216f01f2706778b38227ec24f41", 13388),
    ("examples/discrete-data-converters/thermometer-coded-dac-3bit-unary-current-cells.bsc", "3de16f71713524480326face1e6c49bb87621e9d113ddfcb59aa0f73baeeeba0", 6656),
    ("examples/gate-level-logic/alu-4bit-gates-and-multiplexers.bsc", "53778d51e04f7b0a89bb195beb74a196d26e68d5efdda27d28598a585c3ed7e4", 4474),
    ("examples/gate-level-logic/bcd-adder-one-digit.bsc", "e146f061adf448245edfddb6a0cc36a41ecdcac44251bbe0ac825d2bf83ba40b", 4437),
    ("examples/gate-level-logic/bcd-to-7-segment-decoder-from-gates.bsc", "fc83b9cc6f12bf64141aabcc83106f495af0d7d942d49c908887dfbd54267d57", 3688),
    ("examples/gate-level-logic/carry-lookahead-adder-4bit.bsc", "409b99f56d0eeafd53df7677d555b6c227a1dfd524372ba8c93bc2f7c4a16e91", 4036),
    ("examples/gate-level-logic/cmos-mirror-full-adder-28-transistors.bsc", "9ca26cce48806c8f9722b092c86d7c17b2480fc05a65a4881f86f49b8c611113", 5569),
    ("examples/gate-level-logic/hamming-7-4-error-correcting-code-gates.bsc", "85a498646891c67a749822735eec10ca0aa7d15507f43390a768b6b2793a9381", 6783),
    ("examples/gate-level-logic/multiplier-3x3-array-gates.bsc", "0b46a800daf23438979026e988d45df1f90d8a40825a3ed9d2923905d901cf46", 5945),
    ("examples/gate-level-logic/priority-encoder-8to3-gates.bsc", "e3c66eaea8c6bcd394540a6cad8f1eb4b4fb97a5222e63baedbeda39f73e62f2", 4475),
];

/// P17's identity gate: the flat default of every hierarchical example is byte-identical to its W36 baseline deck.
/// The command is the one W36 used (`bspice export-spice <example>`, no `--hier`), so a byte change anywhere in the
/// flat path (engine card writer, net names, ids, comments) fails here.
#[test]
fn the_21_flat_decks_are_byte_identical_to_the_baseline() {
    let mut checked = 0;
    for (rel, want_sha, want_len) in FLAT_BASELINE {
        let path = repo().join(rel);
        assert!(path.is_file(), "missing example {rel}");
        let (code, out, err) = run_bytes(&["export-spice", &path.to_string_lossy()]);
        assert_eq!(code, Some(0), "{rel}: {err}");
        assert_eq!(out.len(), want_len, "{rel}: {} bytes, baseline {want_len}", out.len());
        let got = hex(Sha256::digest(&out));
        assert_eq!(got, want_sha, "{rel}: the flat deck changed\n{}", String::from_utf8_lossy(&out));
        checked += 1;
    }
    assert_eq!(checked, 21);
    assert_eq!(FLAT_BASELINE.iter().map(|r| r.0).collect::<std::collections::BTreeSet<_>>().len(), 21, "no duplicate example");
    assert!(FLAT_BASELINE.iter().all(|(rel, _, _)| rel.starts_with("examples/") && rel.ends_with(".bsc")), "example paths");
    assert!(Path::new(&repo().join("examples")).is_dir());
}
