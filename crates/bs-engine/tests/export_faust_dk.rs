//! The Faust export's dk method (`bs_engine::export_faust::dk`): the DK model run in Rust follows the engine's transient
//! analysis on the audio examples (`bspice verify-faust`), the Faust program computes what the Rust model computes
//! (`faustprobe`, see `faust_tools/mod.rs`), and small cases with a known answer. The live controls (pots, resistors with a
//! slider) follow the AC analysis of the circuit with the control moved.

#[macro_use]
mod faust_tools;

use bs_engine::devices::sources::Wave;
use bs_engine::export_faust::drive::{drive, sos_run};
use bs_engine::export_faust::verify::{against_ac_controls, against_tran, verify, Spec};
use bs_engine::export_faust::{dk, to_faust, FaustOpts, Method};

fn example(rel: &str) -> bs_engine::Circuit {
    let p = format!("{}/../../examples/{rel}", env!("CARGO_MANIFEST_DIR"));
    bs_engine::load(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// The distortion examples, with the length of the comparison (s).
const TARGETS: &[(&str, f64)] = &[
    ("audio/diode-soft-limiter.bsc", 0.004),
    ("audio/overdrive-diode-clipping-stage.bsc", 0.01),
    ("op-amp-circuits/guitar-overdrive-diode-clipper-in-feedback-loop.bsc", 0.01),
    ("audio/jfet-guitar-input-buffer.bsc", 0.01),
    ("audio/audio-envelope-follower.bsc", 0.05),
    ("audio/class-ab-complementary-emitter-follower-diode-bias.bsc", 0.01),
    ("audio/tremolo-lfo-multiplier.bsc", 0.05),
];

fn example_files() -> Vec<std::path::PathBuf> {
    let root = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let mut v: Vec<_> = std::fs::read_dir(format!("{root}/audio")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "bsc")).collect();
    v.push(format!("{root}/op-amp-circuits/guitar-overdrive-diode-clipper-in-feedback-loop.bsc").into());
    v.sort();
    v
}

/// `bspice verify-faust` on the audio examples: every export (dk against the transient analysis at 48 kHz, sos against
/// the AC analysis) within its tolerance, with the `.faust.json` sidecars of the examples.
#[test]
fn every_audio_example_passes_verify_faust() {
    let (mut dk_checks, mut skipped) = (0, 0);
    for f in example_files() {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let spec = match std::fs::read_to_string(f.with_extension("faust.json")) {
            Ok(t) => Spec::parse(&t).unwrap_or_else(|e| panic!("{name}: {e}")),
            Err(_) => Spec::default(),
        };
        if spec.skip.is_some() {
            skipped += 1;
            continue;
        }
        let c = bs_engine::load(&std::fs::read_to_string(&f).unwrap()).unwrap();
        for k in verify(&c, &spec).unwrap_or_else(|d| panic!("{name}: {d:?}")) {
            assert!(k.pass, "{name} {} {}: {:.2e} above {:.0e} ({})", k.method, k.what, k.value, k.tol, k.how);
            dk_checks += (k.method == "dk") as usize;
        }
    }
    assert!(dk_checks >= 25, "only {dk_checks} dk checks");
    assert_eq!(skipped, 1);
}

#[test]
fn diodes_both_ways_between_two_nodes_are_one_port() {
    let c = example("audio/diode-soft-limiter.bsc");
    let m = to_faust(&c, &FaustOpts::default()).unwrap().dk.expect("a diode circuit takes the dk method by default");
    assert_eq!((m.nv, m.nq, m.ports.len()), (1, 1, 1));
    assert_eq!(m.ports[0].id, "D1+D2");
}

/// With too few Newton iterations the model is less accurate but stays bounded: the states take the currents of the
/// last linearization, which the linear network can carry.
#[test]
fn too_few_newton_iterations_do_not_blow_up() {
    let c = example("audio/overdrive-diode-clipping-stage.bsc");
    let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![48_000.0], iters: 2, ..Default::default() }).unwrap().dk.unwrap();
    let r = against_tran(&c, &m, 0, 0.01).unwrap();
    assert!(r[0].1 < 0.1, "{r:?}");
}

const RC: &str = r#"{"bsc":1,"name":"RC low-pass","parts":[
    {"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":1,"freq":1000}},{"id":"G1","type":"gnd","pins":[[0,4]]},
    {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
    {"id":"C1","type":"cap","pins":[[10,0],[10,4]],"p":{"c":1e-7}},{"id":"G2","type":"gnd","pins":[[10,4]]}],
    "wires":[],"labels":[{"name":"IN","at":[0,0]},{"name":"OUT","at":[10,0]}],
    "probes":[{"label":"IN","kind":"v","at":[0,0]},{"label":"OUT","kind":"v","at":[10,0]}]}"#;

/// The input stage of the Maestro FZ-1 fuzz (US patent 3,213,181, after github.com/grwhitehead/us3213181): a germanium
/// 2N270 (Gert Willmann's model) as an emitter follower fed through 100k and 10n, its base held by 1M. Its
/// base-collector junction sits at -0.136 V, about -5 Vt, where the engine (as ngspice's bjtload.c) takes the reverse
/// cubic instead of the exponential; with IS = 24 uA the two differ by a tenth of a uA, 4 % of the base current.
const GE_FOLLOWER: &str = r#"{"bsc":1,"name":"germanium emitter follower","parts":[
    {"id":"VIN","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":0.14,"freq":440}},{"id":"G1","type":"gnd","pins":[[0,4]]},
    {"id":"R14","type":"res","pins":[[0,0],[10,0]],"p":{"r":100000}},
    {"id":"C15","type":"cap","pins":[[10,0],[20,0]],"p":{"c":1e-8}},
    {"id":"R20","type":"res","pins":[[20,0],[20,4]],"p":{"r":1000000}},{"id":"G2","type":"gnd","pins":[[20,4]]},
    {"id":"Q16","type":"pnp","pins":[[30,-10],[20,0],[30,0]],"p":{"is":2.43e-5,"bf":172,"nf":1.055,"vaf":25,"ikf":0.143,
        "ise":2.57e-6,"ne":1.99,"br":17.2,"nr":1.055,"var":25,"ikr":0.143,"isc":8.35e-6,"nc":1.7,"rc":0.843,"re":0.172,
        "rb":308,"cje":1.1e-10,"vje":0.3,"mje":0.5,"cjc":1.83e-10,"vjc":0.3,"mjc":0.5,"tf":1.56e-7,"tr":1.56e-6,
        "eg":0.67,"xti":9.32,"xtb":1.5,"fc":0.5,"tnom":25}},
    {"id":"R19","type":"res","pins":[[30,0],[30,4]],"p":{"r":10000}},{"id":"G3","type":"gnd","pins":[[30,4]]},
    {"id":"VB","type":"vdc","pins":[[40,4],[30,-10]],"p":{"v":3.1}},{"id":"G4","type":"gnd","pins":[[40,4]]}],
    "wires":[],"labels":[{"name":"IN","at":[0,0]},{"name":"OUT","at":[30,0]}],
    "probes":[{"label":"OUT","kind":"v","at":[30,0]}]}"#;

/// A BJT port takes the reverse cubic below -3 Vt as the engine does: the germanium follower, whose base current is
/// mostly that region's leakage, follows the transient analysis. With the exponential there it was 3.9e-2 off, and
/// with the cubic but its capacitances fixed at the operating point 2.8e-3 (the base-collector one, 0.18 nF at
/// zero bias, is in the 100k source's path).
#[test]
fn a_germanium_bjt_in_reverse_bias_follows_the_transient() {
    let c = bs_engine::load(GE_FOLLOWER).unwrap();
    let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![48_000.0], ..Default::default() }).unwrap().dk.unwrap();
    let r = against_tran(&c, &m, 0, 0.03).unwrap();
    assert!(r[0].1 < TOL_GE, "{r:?}");
}
const TOL_GE: f64 = 1e-3;

/// The whole Maestro FZ-1 fuzz (after github.com/grwhitehead/us3213181, MIT, `ngspice/fuzztone.mod`, Attack and
/// Volume at 0.99): the follower above, then two common-emitter stages, three 2N270s in all. With `rbm_irb`, the
/// model card's RBM = 26.8 and IRB = 0.686 mA: the base resistance falls from 308 ohms as the base current grows. With
/// `caps` Some(XCJC), its capacitances: CJE, CJC (the part XCJC of it at the inner base; the model card's is 1) and the
/// transit times TF = 0.156 us and TR = 1.56 us; with None, none.
fn fz1(rbm_irb: bool, caps: Option<f64>) -> String {
    let rb = if rbm_irb { r#""rb":308,"rbm":26.8,"irb":6.86e-4"# } else { r#""rb":308"# };
    let caps = match caps {
        Some(xcjc) => format!(r#","cje":1.1e-10,"vje":0.3,"mje":0.5,"cjc":1.83e-10,"vjc":0.3,"mjc":0.5,"xcjc":{xcjc},"tf":1.56e-7,"tr":1.56e-6"#),
        None => String::new(),
    };
    let model = format!(
        r#""is":2.43e-5,"bf":172,"nf":1.055,"vaf":25,"ikf":0.143,"ise":2.57e-6,"ne":1.99,"br":17.2,"nr":1.055,"var":25,
        "ikr":0.143,"isc":8.35e-6,"nc":1.7,"rc":0.843,"re":0.172,{rb},"eg":0.67,"xti":9.32,"xtb":1.5,"fc":0.5,"tnom":25{caps}"#
    );
    // nets: in [0,0], 1 [10,0], 2 [20,0], 3 [30,0], 4 (the -3.1 V rail) [30,-10], 5 [40,0], 6 [50,0], 7 [60,0],
    // 8 [70,0], 9 [80,0], 10 [90,0], out [100,0], ground [0,4]
    format!(
        r#"{{"bsc":1,"name":"Maestro FZ-1 fuzz","parts":[
    {{"id":"VIN","type":"vsin","pins":[[0,0],[0,4]],"p":{{"amp":0.14,"freq":440}}}},{{"id":"G1","type":"gnd","pins":[[0,4]]}},
    {{"id":"R14","type":"res","pins":[[0,0],[10,0]],"p":{{"r":100000}}}},
    {{"id":"C15","type":"cap","pins":[[10,0],[20,0]],"p":{{"c":1e-8}}}},
    {{"id":"R20","type":"res","pins":[[20,0],[0,4]],"p":{{"r":1000000}}}},
    {{"id":"Q16","type":"pnp","pins":[[30,-10],[20,0],[30,0]],"p":{{{model}}}}},
    {{"id":"R19","type":"res","pins":[[30,0],[0,4]],"p":{{"r":10000}}}},
    {{"id":"C24","type":"cap","pins":[[30,0],[40,0]],"p":{{"c":2e-5}}}},
    {{"id":"R261","type":"res","pins":[[30,-10],[40,0]],"p":{{"r":470000}}}},
    {{"id":"R29","type":"res","pins":[[40,0],[50,0]],"p":{{"r":2200}}}},
    {{"id":"R30","type":"res","pins":[[50,0],[0,4]],"p":{{"r":22000}}}},
    {{"id":"R12","type":"res","pins":[[50,0],[0,4]],"p":{{"r":49500}}}},
    {{"id":"Q25","type":"pnp","pins":[[60,0],[40,0],[0,4]],"p":{{{model}}}}},
    {{"id":"R26","type":"res","pins":[[30,-10],[60,0]],"p":{{"r":1500}}}},
    {{"id":"C31","type":"cap","pins":[[60,0],[70,0]],"p":{{"c":2e-5}}}},
    {{"id":"R33","type":"res","pins":[[70,0],[0,4]],"p":{{"r":10000}}}},
    {{"id":"Q32","type":"pnp","pins":[[80,0],[70,0],[0,4]],"p":{{{model}}}}},
    {{"id":"R35","type":"res","pins":[[30,-10],[80,0]],"p":{{"r":10000}}}},
    {{"id":"C37","type":"cap","pins":[[80,0],[90,0]],"p":{{"c":3.3e-9}}}},
    {{"id":"R38","type":"res","pins":[[90,0],[0,4]],"p":{{"r":56000}}}},
    {{"id":"R11A","type":"res","pins":[[90,0],[100,0]],"p":{{"r":5000}}}},
    {{"id":"R11B","type":"res","pins":[[100,0],[0,4]],"p":{{"r":495000}}}},
    {{"id":"VBATT","type":"vdc","pins":[[0,4],[30,-10]],"p":{{"v":3.1}}}}],
    "wires":[],"labels":[{{"name":"IN","at":[0,0]}},{{"name":"OUT","at":[100,0]}}],
    "probes":[{{"label":"OUT","kind":"v","at":[100,0]}}]}}"#
    )
}

/// A BJT port's base resistance follows the bias as the engine's does (RBM, IRB): the FZ-1, whose second and third
/// stages drive their germanium transistors hard, follows the transient analysis as closely with the model card's
/// RBM and IRB as without them. With RB fixed it was 2.40e-2 off with them, 6.25e-3 without.
#[test]
fn a_bias_dependent_base_resistance_follows_the_transient() {
    for rbm_irb in [true, false] {
        let c = bs_engine::load(&fz1(rbm_irb, None)).unwrap();
        let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![48_000.0], ..Default::default() }).unwrap().dk.unwrap();
        assert!(m.ignored.iter().all(|s| !s.contains("RBM")), "{:?}", m.ignored);
        // a third port quantity per transistor only where the base resistance depends on the bias
        assert_eq!((m.nv, m.nq), (6, if rbm_irb { 9 } else { 6 }));
        let r = against_tran(&c, &m, 0, 0.03).unwrap();
        assert!(r[0].1 < TOL_FZ1, "rbm_irb {rbm_irb}: {r:?}");
    }
}
const TOL_FZ1: f64 = 8e-3;

/// The junction charges follow the bias as the engine's do: the whole FZ-1, whose 2N270s store charge for TR = 1.56 us
/// when they saturate, follows the transient analysis once the steps are short enough for it (2 times oversampled).
/// With the capacitances fixed at the operating point it stayed 2.0e-2 off at 2 and at 4 times.
#[test]
fn junction_charges_that_follow_the_bias_follow_the_transient() {
    let c = bs_engine::load(&fz1(true, Some(1.0))).unwrap();
    let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![48_000.0], oversample: 2, ..Default::default() }).unwrap().dk.unwrap();
    assert!(m.fixed_caps.is_empty(), "{:?}", m.fixed_caps);
    // per transistor: the two currents, the two charges and the base resistance's voltage, a state per charge, and
    // the base resistance's current as a third port voltage, since rbb carries the charges' currents
    assert_eq!((m.nv, m.nq), (9, 15));
    let r = against_tran(&c, &m, 0, 0.03).unwrap();
    assert!(r[0].1 < TOL_FZ1_CHARGES, "{r:?}");
}
const TOL_FZ1_CHARGES: f64 = 5e-3;

/// Where the steps no longer count (8 times oversampled), what is left against the transient analysis is the model:
/// the FZ-1 with RBM and IRB and the outer part (1 - XCJC) of CJC at the outer base, whose base resistance carries the
/// charges' currents too. It is 3.48e-4 off; with rbb carrying the DC base current only and the outer part of CJC at
/// the inner base it was 4.10e-4 (4.0e-4 with XCJC = 1, 4.26e-4 without RBM and IRB).
#[test]
fn the_base_resistance_carries_the_charges_currents_and_the_outer_cjc_sits_at_the_outer_base() {
    let c = bs_engine::load(&fz1(true, Some(0.5))).unwrap();
    let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![48_000.0], oversample: 8, ..Default::default() }).unwrap().dk.unwrap();
    // per transistor: the two currents, three charges and the base resistance's voltage
    assert_eq!((m.nv, m.nq), (9, 18));
    let r = against_tran(&c, &m, 0, 0.03).unwrap();
    assert!(r[0].1 < TOL_FZ1_MODEL, "{r:?}");
}
const TOL_FZ1_MODEL: f64 = 3.8e-4;

/// The FZ-1's program, with its junction charges (the outer part of CJC too) and bias-dependent base resistances (`tan`
/// in `fq` and `fj`, the base resistance's current as a port voltage), against the model run in Rust.
#[test]
fn the_program_with_charges_and_a_bias_dependent_base_resistance_computes_what_the_model_computes() {
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-rbb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let c = bs_engine::load(&fz1(true, Some(0.5))).unwrap();
    for (what, rel) in faust_against_rust_of(&dir, "fz1", &c, &FaustOpts { method: Method::Dk, ..Default::default() }, &[], 0.01) {
        eprintln!("{what}: faust vs rust {rel:.2e}");
        assert!(rel < 1e-9, "{what}: the program differs from the model by {rel:.2e}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A linear circuit in DK form is the trapezoidal rule: an RC low-pass is the bilinear transform of 1 / (1 + sRC).
#[test]
fn an_rc_low_pass_in_dk_form_is_its_bilinear_transform() {
    let c = bs_engine::load(RC).unwrap();
    let sr = 48_000.0;
    let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![sr], ..Default::default() }).unwrap().dk.unwrap();
    assert_eq!((m.nx, m.nv), (1, 0));
    let f = 1000.0;
    let n = 48_000;
    let u = vec![(0..n).map(|k| (2.0 * std::f64::consts::PI * f * k as f64 / sr).sin()).collect::<Vec<f64>>()];
    let y = m.run(0, &u);
    // H(z) = 1 / (1 + W RC) with W = 2 sr (1 - z^-1) / (1 + z^-1): its gain at f
    let w = 2.0 * sr * (std::f64::consts::PI * f / sr).tan();
    let gain = 1.0 / (1.0 + (w * 1e-4).powi(2)).sqrt();
    // the amplitude over the second half (500 periods), by correlation with the input
    let (mut a, mut b) = (0.0, 0.0);
    for k in n / 2..n {
        let t = 2.0 * std::f64::consts::PI * f * k as f64 / sr;
        a += y[0][k] * t.sin();
        b += y[0][k] * t.cos();
    }
    let amp = 2.0 / (n / 2) as f64 * (a * a + b * b).sqrt();
    assert!((amp - gain).abs() < 1e-9, "amplitude {amp}, bilinear gain {gain}");
    assert!(m.faust("").contains("process = dkstep ~ si.bus(1)"));
}

/// A WAV file of 32-bit float samples, one channel per input.
fn write_wav(path: &std::path::Path, sr: f64, ch: &[Vec<f64>]) {
    let (nc, n) = (ch.len() as u32, ch[0].len() as u32);
    let data = n * nc * 4;
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + data).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(3u16.to_le_bytes());
    b.extend((nc as u16).to_le_bytes());
    b.extend((sr as u32).to_le_bytes());
    b.extend((sr as u32 * nc * 4).to_le_bytes());
    b.extend((nc as u16 * 4).to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    for k in 0..n as usize {
        for c in ch {
            b.extend((c[k] as f32).to_le_bytes());
        }
    }
    std::fs::write(path, b).unwrap();
}

/// A float64 `.npy` file (frames x outputs, C order) as its rows.
fn read_npy(path: &std::path::Path) -> Vec<Vec<f64>> {
    let b = std::fs::read(path).unwrap();
    assert_eq!(&b[..6], b"\x93NUMPY");
    let hl = u16::from_le_bytes([b[8], b[9]]) as usize;
    let head = String::from_utf8_lossy(&b[10..10 + hl]).to_string();
    assert!(head.contains("<f8"), "{head}");
    let shape = &head[head.find("'shape': (").unwrap() + 10..];
    let dims: Vec<usize> = shape[..shape.find(')').unwrap()].split(',').filter_map(|x| x.trim().parse().ok()).collect();
    let cols = if dims.len() > 1 { dims[1] } else { 1 };
    let vals: Vec<f64> = b[10 + hl..].chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect();
    vals.chunks(cols).map(|r| r.to_vec()).collect()
}

/// Examples with live controls and the control values the program is rendered at, with the length (s).
const LIVE: &[(&str, &[(&str, f64)], f64)] = &[
    ("audio/baxandall-bass-treble-tone-control-op-amp.bsc", &[("P1", 0.2), ("P2", 0.9)], 0.01),
    ("audio/pot-dual-log-stereo-volume-control.bsc", &[("P1", 0.3)], 0.01),
    ("audio/guitar-pickup-volume-tone-controls-resonance-sweep.bsc", &[("RT", 0.35), ("VR", 0.8)], 0.01),
];

/// The Faust program of each example, rendered by `faustprobe --double` with the controls `set`, against the DK model
/// run in Rust on the same input: the relative RMS difference of each output.
fn faust_against_rust(dir: &std::path::Path, f: &str, set: &[(&str, f64)], stop: f64, os: usize) -> Vec<(String, f64)> {
    let name = format!("{}-os{os}", f.rsplit('/').next().unwrap().replace(".bsc", ""));
    faust_against_rust_of(dir, &name, &example(f), &FaustOpts { method: Method::Dk, oversample: os, ..Default::default() }, set, stop)
}

/// [`faust_against_rust`] on a circuit given as it is, exported with `opts`.
fn faust_against_rust_of(dir: &std::path::Path, name: &str, c: &bs_engine::Circuit, opts: &FaustOpts, set: &[(&str, f64)], stop: f64) -> Vec<(String, f64)> {
    let sr = 48000.0;
    let x = to_faust(c, opts).unwrap();
    let m = x.dk.unwrap();
    let si = (0..m.sets.len()).position(|i| m.out_sr(i) == sr).unwrap();
    let n = (stop * sr) as usize;
    // the input as the WAV file carries it (32-bit float)
    let u: Vec<Vec<f64>> = m
        .inputs
        .iter()
        .enumerate()
        .map(|(j, id)| {
            let w = Wave::from_part(c.part(id).unwrap());
            (0..n).map(|k| ((w.value(k as f64 / sr) - m.u_op[j]) as f32) as f64).collect()
        })
        .collect();
    let theta: Vec<f64> = m.controls.iter().map(|k| set.iter().find(|s| s.0 == k.part).map_or(k.value, |s| s.1)).collect();
    assert_eq!(theta.len(), m.controls.len());
    let y = m.run_at(si, &theta, &u);
    let dsp = dir.join(format!("{name}.dsp"));
    std::fs::write(&dsp, &x.text).unwrap();
    let wav = dir.join(format!("{name}.wav"));
    write_wav(&wav, sr, &u);
    let npy = dir.join(format!("{name}.npy"));
    let mut cmd = std::process::Command::new(faust_tools::faustprobe().expect("faustprobe (checked at the start of the test)"));
    cmd.args(["--double", "--sr", "48000", "-n", &n.to_string(), "--in"]).arg(format!("file:{}", wav.display())).arg("--out").arg(&npy);
    for (p, v) in set {
        cmd.arg("--set").arg(format!("{p}={v}"));
    }
    let out = cmd.arg(&dsp).output().unwrap();
    assert!(out.status.success(), "{name}: {}\n{}", String::from_utf8_lossy(&out.stderr), x.text);
    let rows = read_npy(&npy);
    assert_eq!(rows.len(), n, "{name}");
    (0..m.outputs.len())
        .map(|o| {
            let r2: f64 = y[o].iter().map(|v| v * v).sum::<f64>() / n as f64;
            let e2: f64 = (0..n).map(|k| (rows[k][o] - y[o][k]).powi(2)).sum::<f64>() / n as f64;
            (format!("{name} V({})", m.outputs[o]), e2.sqrt() / r2.sqrt().max(1e-12))
        })
        .collect()
}

/// The Faust program of each example, rendered by `faustprobe --double`, against the DK model run in Rust on the same
/// input, the live controls at their value in the file or moved (a loud skip when `faustprobe` is not found).
#[test]
fn the_faust_program_computes_what_the_model_computes() {
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-dk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let runs = TARGETS.iter().map(|&(f, stop)| (f, &[][..], stop)).chain(LIVE.iter().copied());
    for (f, set, stop) in runs {
        for (what, rel) in faust_against_rust(&dir, f, set, stop, 1) {
            eprintln!("{what} {set:?}: faust vs rust {rel:.2e}");
            assert!(rel < 1e-9, "{what} {set:?}: the program differs from the model by {rel:.2e}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Faust tab's drive (bs-wasm `faustDrive`) of each audio example exported by the dk method at 48 kHz: its input is
/// the one `choose_iters` runs, and its model's difference from the transient analysis is what `bspice verify-faust`
/// measures.
#[test]
fn the_drive_is_the_input_of_choose_iters_and_matches_verify_faust() {
    let (mut dks, mut trans) = (0, 0);
    for f in example_files() {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        if f.with_extension("faust.json").exists() {
            continue;
        }
        let c = bs_engine::load(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let o = FaustOpts { srs: vec![48_000.0], ..Default::default() };
        let x = to_faust(&c, &o).unwrap_or_else(|d| panic!("{name}: {d:?}"));
        let Some(m) = &x.dk else { continue };
        let d = drive(&c, &o, 48_000.0, true).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(d.method, "dk", "{name}");
        assert_eq!(d.u, dk::test_input(&c, m, 48_000.0), "{name}: the drive is not the input of choose_iters");
        assert_eq!(d.model, m.run(0, &d.u), "{name}");
        dks += 1;
        if d.no_tran.is_none() {
            for (o, (what, rel, _)) in against_tran(&c, m, 0, 0.0).unwrap().iter().enumerate() {
                assert_eq!(d.model_vs_tran[o], *rel, "{name} {what}");
                assert_eq!(d.tran[o].len(), d.model[o].len(), "{name} {what}");
            }
            trans += 1;
        }
    }
    assert!(dks >= 10 && trans >= 10, "only {dks} dk drives, {trans} with the transient");
}

/// The sos cascades run in Rust (the Faust tab's model of an `sos` program) compute what the program computes,
/// rendered by `faustprobe --double` on the drive of each audio example the export writes by the sos method.
#[test]
fn the_sos_program_computes_what_its_rust_cascades_compute() {
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-sos-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sr = 48_000.0;
    let mut runs = 0;
    for f in example_files() {
        let name = f.file_stem().unwrap().to_string_lossy().into_owned();
        let c = bs_engine::load(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let o = FaustOpts { method: Method::Sos, ..Default::default() };
        let Ok(x) = to_faust(&c, &o) else { continue };
        let d = drive(&c, &o, sr, false).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(d.method, "sos", "{name}");
        // the input as the WAV file carries it (32-bit float)
        let u: Vec<Vec<f64>> = d.u.iter().map(|ch| ch.iter().map(|&v| v as f32 as f64).collect()).collect();
        let y = sos_run(&x.sos, &d.inputs, &d.outputs, sr, &u);
        let n = u[0].len();
        let (dsp, wav, npy) = (dir.join(format!("{name}.dsp")), dir.join(format!("{name}.wav")), dir.join(format!("{name}.npy")));
        std::fs::write(&dsp, &x.text).unwrap();
        write_wav(&wav, sr, &u);
        let out = std::process::Command::new(faust_tools::faustprobe().unwrap())
            .args(["--double", "--sr", "48000", "-n", &n.to_string(), "--in"])
            .arg(format!("file:{}", wav.display()))
            .arg("--out")
            .arg(&npy)
            .arg(&dsp)
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        let rows = read_npy(&npy);
        for (o, out) in d.outputs.iter().enumerate() {
            let r2: f64 = y[o].iter().map(|v| v * v).sum();
            let e2: f64 = (0..n).map(|k| (rows[k][o] - y[o][k]).powi(2)).sum();
            let rel = (e2 / r2.max(1e-300)).sqrt();
            eprintln!("{name} V({out}): faust vs rust {rel:.2e}");
            // Rounding only: the RAT's V(CLIP) cascade has a gain near 2000 and reaches 1.1e-12, the other circuits 5e-14.
            assert!(rel < 1e-11, "{name} V({out}): the program differs from the Rust cascades by {rel:.2e}");
        }
        runs += 1;
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(runs >= 10, "only {runs} sos programs");
}

/// Oversampled programs (the sub-steps, the interpolator and the decimator) against the model run in Rust through
/// the same filters, on the circuits with diodes, a transistor and live pots.
#[test]
fn the_oversampled_program_computes_what_the_model_computes() {
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-os-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let runs: [(&str, &[(&str, f64)], f64, usize); 4] = [
        ("audio/overdrive-diode-clipping-stage.bsc", &[], 0.01, 4),
        ("audio/diode-soft-limiter.bsc", &[], 0.004, 2),
        ("audio/jfet-guitar-input-buffer.bsc", &[], 0.01, 3),
        ("audio/baxandall-bass-treble-tone-control-op-amp.bsc", &[("P1", 0.2), ("P2", 0.9)], 0.01, 2),
    ];
    for (f, set, stop, os) in runs {
        for (what, rel) in faust_against_rust(&dir, f, set, stop, os) {
            eprintln!("{what} {set:?}: faust vs rust {rel:.2e}");
            assert!(rel < 1e-9, "{what} {set:?}: the program differs from the model by {rel:.2e}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The oversampling filter: symmetric, `OS_TAPS * K + 1` taps, each polyphase branch summing to 1/K, flat to 0.41 of
/// the output rate (within 0.005 dB) and at least 65 dB down from 0.59 of it to the high rate's Nyquist frequency.
#[test]
fn the_oversampling_filter_is_flat_then_65_db_down() {
    use bs_engine::export_faust::dk::{os_filter, OS_TAPS};
    for k in [2usize, 3, 4, 8] {
        let h = os_filter(k);
        assert_eq!(h.len(), OS_TAPS * k + 1);
        for i in 0..h.len() {
            assert!((h[i] - h[h.len() - 1 - i]).abs() < 1e-17, "K {k}: not symmetric at {i}");
        }
        for r in 0..k {
            let s: f64 = h.iter().skip(r).step_by(k).sum();
            assert!((s - 1.0 / k as f64).abs() < 1e-15, "K {k}: branch {r} sums to {s}");
        }
        // |H| at f, as a fraction of the output rate
        let mag = |f: f64| {
            let w = 2.0 * std::f64::consts::PI * f / k as f64;
            let (re, im) = h.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, v)| (a + v * (w * i as f64).cos(), b - v * (w * i as f64).sin()));
            (re * re + im * im).sqrt()
        };
        let ripple = (0..=400).map(|i| (20.0 * mag(0.41 * i as f64 / 400.0).log10()).abs()).fold(0.0, f64::max);
        let stop = (0..=2000).map(|i| 20.0 * mag(0.59 + (k as f64 / 2.0 - 0.59) * i as f64 / 2000.0).log10()).fold(f64::MIN, f64::max);
        eprintln!("K {k}: passband ripple {ripple:.4} dB, stopband {stop:.1} dB");
        assert!(ripple < 5e-3, "K {k}: {ripple:.4} dB of ripple below 0.41 of the rate");
        assert!(stop < -65.0, "K {k}: {stop:.1} dB above 0.59 of the rate");
    }
}

/// Oversampling removes the aliases of a clipper. The overdrive stage driven hard by a 7.01 kHz tone at 48 kHz: the
/// output is periodic over 4800 samples, so a rectangular DFT splits it exactly into the harmonics below Nyquist and
/// the rest, the aliases of the harmonics above it. They fall by about 10 dB for each doubling of the oversampling
/// (measured: -16.4, -25.9, -35.2, -39.5 and -51.4 dB at 1, 2, 4, 8 and 16; -39.0, -50.2 and -70.6 dB at 4, 8 and 16
/// with 30 Newton iterations, as a hard clipper's harmonics fall slowly).
#[test]
fn oversampling_removes_the_aliases_of_a_clipper() {
    let c = example("audio/overdrive-diode-clipping-stage.bsc");
    let (sr, n, f) = (48_000.0, 4800usize, 7010.0);
    let alias = |os: usize| -> f64 {
        let m = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![sr], oversample: os, ..Default::default() }).unwrap().dk.unwrap();
        let u = vec![(0..3 * n).map(|k| 0.6 * (2.0 * std::f64::consts::PI * f * k as f64 / sr).sin()).collect::<Vec<f64>>()];
        let y = &m.run(0, &u)[0][2 * n..];
        let mean = y.iter().sum::<f64>() / n as f64;
        let total: f64 = y.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>();
        // the harmonics below Nyquist: bins 701, 1402 and 2103 of 4800
        let harm: f64 = (1..=3)
            .map(|h| {
                let bin = 701.0 * h as f64;
                let (mut a, mut b) = (0.0, 0.0);
                for (k, v) in y.iter().enumerate() {
                    let t = 2.0 * std::f64::consts::PI * bin * k as f64 / n as f64;
                    a += (v - mean) * t.cos();
                    b += (v - mean) * t.sin();
                }
                2.0 * (a * a + b * b) / n as f64
            })
            .sum();
        10.0 * ((total - harm).max(1e-300) / total).log10()
    };
    let (a1, a2, a4) = (alias(1), alias(2), alias(4));
    eprintln!("aliases: {a1:.1} dB without oversampling, {a2:.1} dB by 2, {a4:.1} dB by 4");
    assert!(a1 > -30.0, "the test tone must clip hard: {a1:.1} dB");
    assert!(a2 < a1 - 6.0 && a4 < a2 - 6.0, "{a1:.1} dB, {a2:.1} dB, {a4:.1} dB");
}

/// The acceptance test of phase 3: the Baxandall tone control with both pots live follows the AC analysis of the
/// circuit at 5 positions of each pot, the 25 pairs, from 20 Hz to 20 kHz.
#[test]
fn the_baxandall_with_both_pots_live_follows_ac_at_every_pair_of_positions() {
    use bs_engine::num::C64;
    let c = example("audio/baxandall-bass-treble-tone-control-op-amp.bsc");
    let x = to_faust(&c, &FaustOpts { srs: vec![48_000.0], ..Default::default() }).unwrap();
    assert_eq!(x.method, "dk", "pots make the default method dk");
    assert!(x.text.contains("hslider(\"P1\", 5.0e-1, 0.0, 1.0, 1.0e-3)"), "{}", x.text);
    assert!(!x.notes.iter().any(|n| n.message.contains("frozen")), "{:?}", x.notes);
    let m = x.dk.unwrap();
    assert_eq!(m.controls.len(), 2);
    assert_eq!(m.vres.len(), 4);
    let pos = [0.0, 0.25, 0.5, 0.75, 1.0];
    let mut worst = 0.0f64;
    for &p1 in &pos {
        for &p2 in &pos {
            let mats = m.mats_at(0, &[p1, p2]);
            let mut c2 = c.clone();
            for (id, v) in [("P1", p1), ("P2", p2)] {
                let i = c2.part_index(id).unwrap();
                c2.parts[i].p.insert("pos".into(), serde_json::json!(v));
            }
            let r = bs_engine::analysis::ac(&c2, "V1", 20.0, 20_000.0, 10).unwrap();
            let s = r.series.iter().find(|x| x.name == "V(VOUT)").unwrap();
            for (k, &f) in r.f.iter().enumerate() {
                let a = 10f64.powf(s.mag_db[k] / 20.0);
                let t = s.phase_deg[k].to_radians();
                let h = C64::new(a * t.cos(), a * t.sin());
                let e = m.response(&mats, f).unwrap()[0][0];
                worst = worst.max((e - h).norm() / h.norm());
            }
        }
    }
    assert!(worst < 1e-9, "largest relative difference {worst:.2e}");
    // and verify-faust checks each pot at 5 positions
    let checks = against_ac_controls(&c, &m, 0).unwrap();
    assert_eq!(checks.len(), 2);
    assert!(checks.iter().all(|k| k.1 < 1e-9), "{checks:?}");
}

const RC_SLIDER: &str = r#"{"bsc":1,"name":"RC low-pass with a variable resistor","parts":[
    {"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":1,"freq":1000}},{"id":"G1","type":"gnd","pins":[[0,4]]},
    {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000},"sliders":{"r":{"min":100,"max":100000,"log":true}}},
    {"id":"C1","type":"cap","pins":[[10,0],[10,4]],"p":{"c":1e-7},"sliders":{"c":{"min":1e-9,"max":1e-6,"log":true}}},
    {"id":"G2","type":"gnd","pins":[[10,4]]}],
    "wires":[],"labels":[{"name":"OUT","at":[10,0]}],"probes":[{"label":"OUT","kind":"v","at":[10,0]}]}"#;

/// A resistor with a slider range is a live control with a log slider; a capacitor's slider stays frozen.
#[test]
fn a_resistor_slider_is_live_and_a_capacitor_slider_is_frozen() {
    let c = bs_engine::load(RC_SLIDER).unwrap();
    let x = to_faust(&c, &FaustOpts { srs: vec![48_000.0], ..Default::default() }).unwrap();
    assert_eq!(x.method, "dk");
    assert!(x.text.contains("hslider(\"R1 [unit:ohm] [scale:log]\", 1.0e3, 1.0e2, 1.0e5,"), "{}", x.text);
    assert!(x.notes.iter().any(|n| n.message.contains("C1.c is frozen")), "{:?}", x.notes);
    let m = x.dk.unwrap();
    let checks = against_ac_controls(&c, &m, 0).unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].1 < 1e-9, "{checks:?}");
    assert!(checks[0].2.contains("100, 562.34, 3162.3, 17783, 100000"), "{}", checks[0].2);
}

/// `controls` picks the live controls: none gives back the sos method, a name that is not a control is refused.
#[test]
fn the_controls_option_chooses_the_live_controls() {
    let c = example("audio/baxandall-bass-treble-tone-control-op-amp.bsc");
    let x = to_faust(&c, &FaustOpts { controls: Some(Vec::new()), ..Default::default() }).unwrap();
    assert_eq!(x.method, "sos");
    let x = to_faust(&c, &FaustOpts { controls: Some(vec!["P2".into()]), ..Default::default() }).unwrap();
    assert_eq!(x.method, "dk");
    assert_eq!(x.dk.as_ref().unwrap().controls.len(), 1);
    assert!(x.notes.iter().any(|n| n.message.contains("P1.pos is frozen")), "{:?}", x.notes);
    let e = to_faust(&c, &FaustOpts { controls: Some(vec!["C1".into()]), ..Default::default() }).unwrap_err();
    assert!(e[0].message.contains("not a control"), "{e:?}");
    let e = to_faust(&bs_engine::load(RC_SLIDER).unwrap(), &FaustOpts { controls: Some(vec!["C1".into()]), ..Default::default() }).unwrap_err();
    assert!(e[0].message.contains("cannot be a live control"), "{e:?}");
}


const BIASED_DIODE: &str = r#"{"bsc":1,"name":"Diode biased through a pot","parts":[
    {"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":0.2,"freq":1000}},{"id":"G1","type":"gnd","pins":[[0,4]]},
    {"id":"R3","type":"res","pins":[[0,0],[10,0]],"p":{"r":10000}},
    {"id":"D1","type":"diode","pins":[[10,0],[10,4]]},{"id":"G2","type":"gnd","pins":[[10,4]]},
    {"id":"V2","type":"vdc","pins":[[30,0],[30,4]],"p":{"v":5}},{"id":"G3","type":"gnd","pins":[[30,4]]},
    {"id":"P1","type":"pot","pins":[[30,0],[30,10],[25,5]],"p":{"r":100000,"pos":0.5}},{"id":"G4","type":"gnd","pins":[[30,10]]},
    {"id":"R2","type":"res","pins":[[25,5],[10,0]],"p":{"r":10000}}],
    "wires":[],"labels":[{"name":"OUT","at":[10,0]}],"probes":[{"label":"OUT","kind":"v","at":[10,0]}]}"#;

/// With nonlinear ports, a live pot that moves the bias: the model at the new position, plus the DC of the file's
/// position, is the model exported at the new position plus its own DC (the constant terms follow the pot).
#[test]
fn a_live_pot_that_moves_a_diode_bias_matches_the_circuit_exported_at_that_position() {
    let c = bs_engine::load(BIASED_DIODE).unwrap();
    let o = FaustOpts { method: Method::Dk, srs: vec![48_000.0], iters: 30, ..Default::default() };
    let x = to_faust(&c, &o).unwrap();
    assert!(x.notes.iter().any(|n| n.message.contains("shift the outputs' DC")), "{:?}", x.notes);
    let m = x.dk.unwrap();
    assert_eq!((m.controls.len(), m.nq), (1, 1));
    let mut c2 = c.clone();
    let i = c2.part_index("P1").unwrap();
    c2.parts[i].p.insert("pos".into(), serde_json::json!(0.25));
    let m2 = to_faust(&c2, &FaustOpts { controls: Some(Vec::new()), ..o }).unwrap().dk.unwrap();
    assert!((m.y_op[0] - m2.y_op[0]).abs() > 1e-3, "the pot moves the bias: {} and {}", m.y_op[0], m2.y_op[0]);
    let n = 960;
    let u = vec![(0..n).map(|k| 0.2 * (2.0 * std::f64::consts::PI * 1000.0 * k as f64 / 48_000.0).sin()).collect::<Vec<f64>>()];
    let y1 = m.run_at(0, &[0.25], &u);
    let y2 = m2.run(0, &u);
    let e2: f64 = (0..n).map(|k| (y1[0][k] + m.y_op[0] - y2[0][k] - m2.y_op[0]).powi(2)).sum();
    let r2: f64 = (0..n).map(|k| (y2[0][k] + m2.y_op[0]).powi(2)).sum();
    // two models solved separately: they agree to the Newton iteration's rounding
    assert!((e2 / r2).sqrt() < 1e-7, "relative RMS difference {:.2e}", (e2 / r2).sqrt());
}

/// The op-amp examples driven at 3 V peak, into clipping: a gain of 11 asks for 33 V, the rails stop the output
/// just below ±13.5 V (±15 V less 1.5 V of headroom, less the drop in the output resistance and the soft knee) or ±9.8 V (real ±12 V supplies, 100 Ω into 2 kΩ).
fn clipping_opamps() -> [(&'static str, bs_engine::Circuit, f64); 2] {
    let at3 = |rel: &str, from: &str| {
        let p = format!("{}/../../examples/{rel}", env!("CARGO_MANIFEST_DIR"));
        let t = std::fs::read_to_string(p).unwrap();
        assert!(t.contains(from), "{rel}");
        bs_engine::load(&t.replace(from, "\"amp\":3")).unwrap()
    };
    [
        ("non-inverting-amplifier", at3("op-amp-circuits/non-inverting-amplifier.bsc", "\"amp\":0.4"), 13.5),
        ("opamp-with-real-supplies", at3("op-amp-circuits/opamp-with-real-supplies.bsc", "\"amp\":1.2"), 9.8),
    ]
}

/// With `opamps: rails` the op-amp keeps its rail clipping: the model follows the transient analysis of a clipping
/// amplifier and its peak is the rail. Linearized, the same export misses the clipping by the whole signal.
#[test]
fn rail_clipping_op_amps_follow_the_transient_and_linearized_ones_do_not() {
    for (name, c, rail) in clipping_opamps() {
        let opts = |rails| FaustOpts { method: Method::Dk, srs: vec![48_000.0], opamp_rails: rails, ..Default::default() };
        let m = to_faust(&c, &opts(true)).unwrap().dk.unwrap();
        assert_eq!(m.ports.len(), 1, "{name}");
        let r = against_tran(&c, &m, 0, 0.01).unwrap();
        assert!(r[0].1 < 1e-2, "{name} rails: {r:?}");
        let w = Wave::from_part(c.part(&m.inputs[0]).unwrap());
        let u = vec![(0..480).map(|k| w.value(k as f64 / 48_000.0) - m.u_op[0]).collect::<Vec<f64>>()];
        let peak = m.run(0, &u)[0].iter().fold(0.0f64, |a, v| a.max(v.abs()));
        eprintln!("{name}: peak {peak:.3} V");
        assert!(peak < rail && peak > rail - 0.5, "{name}: peak {peak} V, rail {rail} V");
        let lin = to_faust(&c, &opts(false)).unwrap().dk.unwrap();
        let r = against_tran(&c, &lin, 0, 0.01).unwrap();
        assert!(r[0].1 > 0.5, "{name} linearized: {r:?}");
    }
}

/// The program with rail-clipping op-amps against the model run in Rust, at 1× and oversampled 2×.
#[test]
fn the_rail_clipping_program_computes_what_the_model_computes() {
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-rails-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, c, _) in clipping_opamps() {
        for os in [1, 2] {
            let opts = FaustOpts { method: Method::Dk, oversample: os, opamp_rails: true, ..Default::default() };
            for (what, rel) in faust_against_rust_of(&dir, &format!("{name}-rails-os{os}"), &c, &opts, &[], 0.01) {
                eprintln!("{what}: faust vs rust {rel:.2e}");
                assert!(rel < 1e-9, "{what}: the program differs from the model by {rel:.2e}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Wright omega function of the `omega` solver: w + ln w = x to rounding, from deep below 0 (where w = e^x) to
/// far above (where w is about x - ln x).
#[test]
fn omega_solves_w_plus_log_w_equals_x() {
    use bs_engine::export_faust::dk::omega;
    for i in 0..=2000 {
        let x = -60.0 + 0.4 * i as f64;
        let w = omega(x);
        if x < -37.0 {
            assert!((w / x.exp() - 1.0).abs() < 1e-15, "x {x}: {w} against e^x {}", x.exp());
        } else {
            assert!((w + w.ln() - x).abs() <= 4e-15 * x.abs().max(1.0), "x {x}: w {w}, w + ln w - x = {:.1e}", w + w.ln() - x);
        }
    }
}

/// One diode port (a diode, or diodes between the same two nodes) starts Newton from a bound on its voltage, from which
/// the steps descend to the answer in a number that does not grow with the drive: from 0.01 to 100 times the
/// circuit's own input, the model with the iterations chosen stays within 1e-6 of the converged one. Started from the
/// last sample with its steps limited as SPICE limits a junction, the limiter took 9 iterations and the overdrive 12 at
/// 48 kHz, and a 440 Hz sine of 20 V (limiter) or 1 V (overdrive) left them 4.3e-2 and 5.6e-2 V off. A pot that moves
/// the resistance the diode sees keeps the bound; the circuits with more port voltages keep the last sample's start.
#[test]
fn one_diode_port_starts_from_a_bound_and_converges_at_any_drive() {
    use bs_engine::export_faust::dk::Solver;
    let opts = FaustOpts { method: Method::Dk, srs: vec![48_000.0], ..Default::default() };
    for f in ["audio/diode-soft-limiter.bsc", "audio/overdrive-diode-clipping-stage.bsc"] {
        let c = example(f);
        let m = to_faust(&c, &opts).unwrap().dk.unwrap();
        assert!(matches!(m.solver, Solver::Bound(_)), "{f}: {:?}", m.solver);
        assert!(m.iters <= 5, "{f}: {} iterations", m.iters);
        for level in [0.01, 0.1, 1.0, 10.0, 100.0] {
            let u: Vec<Vec<f64>> = dk::test_input(&c, &m, 48_000.0).into_iter().map(|x| x.into_iter().map(|v| v * level).collect()).collect();
            let (yc, _) = m.run_converged(0, &u, 1e-12, 200);
            let e = rel_rms(&m.run(0, &u), &yc);
            eprintln!("{f} at {level} times its input: {e:.1e} from the converged model");
            assert!(e < 1e-6, "{f} at {level} times its input: {e:.1e} from the converged model");
        }
    }
    let c = bs_engine::load(BIASED_DIODE).unwrap();
    let m = to_faust(&c, &opts).unwrap().dk.unwrap();
    assert!(matches!(m.solver, Solver::Bound(_)) && !m.controls.is_empty(), "{:?}", m.solver);
    for f in ["op-amp-circuits/guitar-overdrive-diode-clipper-in-feedback-loop.bsc", "audio/class-ab-complementary-emitter-follower-diode-bias.bsc"] {
        let m = to_faust(&example(f), &opts).unwrap().dk.unwrap();
        assert_eq!(m.solver, Solver::Newton, "{f}");
    }
}

/// The `table` and `omega` solvers on the diode circuits: as close to the transient as Newton, with fewer Newton steps
/// (none for omega on one diode or a pair, one after the table).
#[test]
fn the_table_and_omega_solvers_follow_the_transient_like_newton() {
    use bs_engine::export_faust::PortSolver;
    for (f, stop) in [("audio/diode-soft-limiter.bsc", 0.004), ("audio/overdrive-diode-clipping-stage.bsc", 0.01)] {
        let c = example(f);
        let opts = |solver| FaustOpts { method: Method::Dk, srs: vec![48_000.0], solver, ..Default::default() };
        let newton = to_faust(&c, &opts(PortSolver::Newton)).unwrap().dk.unwrap();
        let rn = against_tran(&c, &newton, 0, stop).unwrap()[0].1;
        for (solver, iters) in [(PortSolver::Omega, 0), (PortSolver::Table, 1)] {
            let m = to_faust(&c, &opts(solver)).unwrap().dk.unwrap();
            assert_eq!(m.iters, iters, "{f} {solver:?}");
            assert!(m.iters < newton.iters);
            let r = against_tran(&c, &m, 0, stop).unwrap()[0].1;
            assert!((r - rn).abs() < 1e-4 * rn.max(1e-3), "{f} {solver:?}: {r:.3e} against Newton's {rn:.3e}");
        }
    }
}

/// What each solver takes: the table one port voltage that the live controls leave alone, omega one diode port (its
/// resistance may follow a slider). Elsewhere the export says why and names the solvers that apply.
#[test]
fn the_table_and_omega_solvers_take_one_port_and_say_why_not() {
    use bs_engine::export_faust::PortSolver;
    let opts = |solver| FaustOpts { method: Method::Dk, srs: vec![48_000.0], solver, ..Default::default() };
    let msg = |c: &bs_engine::Circuit, s| to_faust(c, &opts(s)).err().map(|d| d[0].message.clone()).unwrap_or_default();
    let two = example("op-amp-circuits/guitar-overdrive-diode-clipper-in-feedback-loop.bsc");
    assert!(msg(&two, PortSolver::Table).contains("one port voltage, and this circuit has 2"), "{}", msg(&two, PortSolver::Table));
    assert!(msg(&two, PortSolver::Omega).contains("D1 (diode), D2 (diode)"), "{}", msg(&two, PortSolver::Omega));
    let jfet = example("audio/jfet-guitar-input-buffer.bsc");
    assert!(msg(&jfet, PortSolver::Omega).contains("Q1 (jfet)"));
    // the pot moves the diode's bias and the resistance it sees: no table, but omega follows the slider
    let c = bs_engine::load(BIASED_DIODE).unwrap();
    assert!(msg(&c, PortSolver::Table).contains("a slider here changes the resistance the port sees"), "{}", msg(&c, PortSolver::Table));
    let m = to_faust(&c, &opts(PortSolver::Omega)).unwrap().dk.unwrap();
    let mut c2 = c.clone();
    let i = c2.part_index("P1").unwrap();
    c2.parts[i].p.insert("pos".into(), serde_json::json!(0.25));
    let m2 = to_faust(&c2, &FaustOpts { controls: Some(Vec::new()), iters: 30, ..opts(PortSolver::Newton) }).unwrap().dk.unwrap();
    let n = 960;
    let u = vec![(0..n).map(|k| 0.2 * (2.0 * std::f64::consts::PI * 1000.0 * k as f64 / 48_000.0).sin()).collect::<Vec<f64>>()];
    let (y1, y2) = (m.run_at(0, &[0.25], &u), m2.run(0, &u));
    let e2: f64 = (0..n).map(|k| (y1[0][k] + m.y_op[0] - y2[0][k] - m2.y_op[0]).powi(2)).sum();
    let r2: f64 = (0..n).map(|k| (y2[0][k] + m2.y_op[0]).powi(2)).sum();
    assert!((e2 / r2).sqrt() < 1e-6, "omega at the pot's other position: {:.2e}", (e2 / r2).sqrt());
}

/// The programs of the table and omega solvers against the model run in Rust: the table read and the omega function
/// compute the same numbers in Faust (with an oversampled one and rail-clipping op-amps through the table).
#[test]
fn the_table_and_omega_programs_compute_what_the_model_computes() {
    use bs_engine::export_faust::PortSolver;
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-solvers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut runs: Vec<(String, bs_engine::Circuit, FaustOpts, f64)> = Vec::new();
    for (f, stop) in [("audio/diode-soft-limiter.bsc", 0.004), ("audio/overdrive-diode-clipping-stage.bsc", 0.01)] {
        for (solver, os) in [(PortSolver::Omega, 1), (PortSolver::Table, 1), (PortSolver::Omega, 2)] {
            let name = format!("{}-{solver:?}-os{os}", f.rsplit('/').next().unwrap().replace(".bsc", ""));
            runs.push((name, example(f), FaustOpts { method: Method::Dk, solver, oversample: os, ..Default::default() }, stop));
        }
    }
    let (name, c, _) = clipping_opamps().into_iter().next().unwrap();
    runs.push((format!("{name}-rails-table"), c, FaustOpts { method: Method::Dk, opamp_rails: true, solver: PortSolver::Table, ..Default::default() }, 0.01));
    for (name, c, opts, stop) in runs {
        for (what, rel) in faust_against_rust_of(&dir, &name, &c, &opts, &[], stop) {
            eprintln!("{what}: faust vs rust {rel:.2e}");
            assert!(rel < 1e-9, "{what}: the program differs from the model by {rel:.2e}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `wdf` program rendered by `faustprobe --double` against [`bs_engine::export_faust::wdf::WdfModel::run_at`].
fn faust_against_rust_wdf(dir: &std::path::Path, name: &str, c: &bs_engine::Circuit, set: &[(&str, f64)], stop: f64) -> Vec<(String, f64)> {
    let sr = 48000.0;
    let x = to_faust(c, &FaustOpts { method: Method::Wdf, ..Default::default() }).unwrap();
    let m = x.wdf.unwrap();
    let n = (stop * sr) as usize;
    let w = Wave::from_part(c.part(&m.inputs[0]).unwrap());
    let u = vec![(0..n).map(|k| (w.value(k as f64 / sr) as f32) as f64).collect::<Vec<f64>>()];
    let theta: Vec<f64> = m.controls.iter().map(|k| set.iter().find(|s| s.0 == k.part).map_or(k.value, |s| s.1)).collect();
    let y = m.run_at(sr, &theta, &u);
    let dsp = dir.join(format!("{name}.dsp"));
    std::fs::write(&dsp, &x.text).unwrap();
    let wav = dir.join(format!("{name}.wav"));
    write_wav(&wav, sr, &u);
    let npy = dir.join(format!("{name}.npy"));
    let mut cmd = std::process::Command::new(faust_tools::faustprobe().expect("faustprobe (checked at the start of the test)"));
    cmd.args(["--double", "--sr", "48000", "-n", &n.to_string(), "--in"]).arg(format!("file:{}", wav.display())).arg("--out").arg(&npy);
    for (p, v) in set {
        cmd.arg("--set").arg(format!("{p}={v}"));
    }
    let out = cmd.arg(&dsp).output().unwrap();
    assert!(out.status.success(), "{name}: {}\n{}", String::from_utf8_lossy(&out.stderr), x.text);
    let rows = read_npy(&npy);
    (0..m.outputs.len())
        .map(|o| {
            let r2: f64 = y[o].iter().map(|v| v * v).sum::<f64>() / n as f64;
            let e2: f64 = (0..n).map(|k| (rows[k][o] - y[o][k]).powi(2)).sum::<f64>() / n as f64;
            (format!("{name} V({})", m.outputs[o]), e2.sqrt() / r2.sqrt().max(1e-12))
        })
        .collect()
}

/// Relative RMS difference of two sets of outputs.
fn rel_rms(a: &[Vec<f64>], b: &[Vec<f64>]) -> f64 {
    let e2: f64 = a.iter().flatten().zip(b.iter().flatten()).map(|(x, y)| (x - y) * (x - y)).sum();
    let r2: f64 = b.iter().flatten().map(|y| y * y).sum();
    (e2 / r2.max(1e-300)).sqrt()
}

/// A linear wave digital filter is the trapezoidal rule, like the dk model: the two agree to rounding and the 1e-12 S
/// of a probe, on RC, LC, pot and probe circuits, with the live controls at their file values and moved.
#[test]
fn the_wdf_of_a_linear_circuit_is_the_dk_model() {
    let runs: [(&str, &[(&str, f64)]); 6] = [
        ("filters/rc-high-pass.bsc", &[]),
        ("filters/rc-phase-shift-network-three-section-180-degrees-at-650hz.bsc", &[]),
        ("audio/speaker-crossover-lc-2way.bsc", &[]),
        ("audio/zobel-network-flattens-loudspeaker-impedance.bsc", &[]),
        ("audio/pot-dual-pan-control-mono-to-stereo.bsc", &[("P1", 0.2)]),
        ("audio/guitar-pickup-volume-tone-controls-resonance-sweep.bsc", &[("RT", 0.3), ("VR", 0.8)]),
    ];
    let sr = 48_000.0;
    for (f, set) in runs {
        let c = example(f);
        let w = to_faust(&c, &FaustOpts { method: Method::Wdf, ..Default::default() }).unwrap().wdf.unwrap();
        let d = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![sr], ..Default::default() }).unwrap().dk.unwrap();
        assert_eq!(w.controls.len(), d.controls.len(), "{f}");
        let src = Wave::from_part(c.part(&w.inputs[0]).unwrap());
        let u = vec![(0..2400).map(|k| src.value(k as f64 / sr)).collect::<Vec<f64>>()];
        let e = rel_rms(&w.run(sr, &u), &d.run(0, &u));
        assert!(e < 1e-6, "{f}: wdf against dk {e:.2e}");
        if !set.is_empty() {
            let theta: Vec<f64> = w.controls.iter().map(|k| set.iter().find(|s| s.0 == k.part).map_or(k.value, |s| s.1)).collect();
            let e = rel_rms(&w.run_at(sr, &theta, &u), &d.run_at(0, &theta, &u));
            assert!(e < 1e-6, "{f} {set:?}: wdf against dk {e:.2e}");
        }
    }
}

/// The diode root solves the same equation as the dk model: the limiter (two diodes both ways, no state) and the
/// filtered half-wave rectifier (one diode, a capacitor) agree with the dk model run to convergence.
#[test]
fn the_wdf_diode_root_is_the_converged_dk_model() {
    let sr = 48_000.0;
    for (f, tol) in [("audio/diode-soft-limiter.bsc", 1e-6), ("diode-circuits/half-wave-rectifier-filtered.bsc", 1e-6)] {
        let c = example(f);
        let w = to_faust(&c, &FaustOpts { method: Method::Wdf, ..Default::default() }).unwrap().wdf.unwrap();
        let d = to_faust(&c, &FaustOpts { method: Method::Dk, srs: vec![sr], iters: 40, ..Default::default() }).unwrap().dk.unwrap();
        let src = Wave::from_part(c.part(&w.inputs[0]).unwrap());
        let u = vec![(0..4800).map(|k| src.value(k as f64 / sr)).collect::<Vec<f64>>()];
        let e = rel_rms(&w.run(sr, &u), &d.run(0, &u));
        assert!(e < tol, "{f}: wdf against the converged dk model {e:.2e}");
    }
}

const BRIDGE: &str = r#"{"bsc":1,"name":"Wheatstone bridge","parts":[
    {"id":"V1","type":"vsin","pins":[[0,0],[0,20]],"p":{"amp":1,"freq":1000}},{"id":"G1","type":"gnd","pins":[[0,20]]},
    {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},{"id":"R2","type":"res","pins":[[0,0],[10,10]],"p":{"r":2000}},
    {"id":"R3","type":"res","pins":[[10,0],[20,0]],"p":{"r":3000}},{"id":"G2","type":"gnd","pins":[[20,0]]},
    {"id":"R4","type":"res","pins":[[10,10],[20,10]],"p":{"r":4000}},{"id":"G3","type":"gnd","pins":[[20,10]]},
    {"id":"C1","type":"cap","pins":[[10,0],[10,10]],"p":{"c":1e-7}}],
    "wires":[],"labels":[{"name":"OUT","at":[10,0]}],"probes":[{"label":"OUT","kind":"v","at":[10,0]}]}"#;

/// The wdf method takes series-parallel circuits at rest with one input source and at most one diode port, and says why
/// it refuses the others.
#[test]
fn the_wdf_method_says_why_not() {
    let msg = |f: &str| to_faust(&example(f), &FaustOpts { method: Method::Wdf, ..Default::default() }).err().map(|d| d[0].message.clone()).unwrap_or_default();
    assert!(msg("audio/overdrive-diode-clipping-stage.bsc").contains("U1 (opamp)"), "{}", msg("audio/overdrive-diode-clipping-stage.bsc"));
    assert!(msg("audio/class-ab-complementary-emitter-follower-diode-bias.bsc").contains("Q1 (npn)"), "{}", msg("audio/class-ab-complementary-emitter-follower-diode-bias.bsc"));
    // a bridge is not series-parallel
    let c = bs_engine::load(BRIDGE).unwrap();
    let m = to_faust(&c, &FaustOpts { method: Method::Wdf, ..Default::default() }).err().map(|d| d[0].message.clone()).unwrap_or_default();
    assert!(m.contains("not series-parallel"), "{m}");
    assert!(to_faust(&c, &FaustOpts { method: Method::Dk, ..Default::default() }).is_ok());
    // a DC operating point
    let biased = bs_engine::load(BIASED_DIODE).unwrap();
    let m = to_faust(&biased, &FaustOpts { method: Method::Wdf, ..Default::default() }).err().map(|d| d[0].message.clone()).unwrap_or_default();
    assert!(m.contains("V2") || m.contains("DC operating point"), "{m}");
}

/// The wdf programs against their model run in Rust: the tree of wdmodels.lib, the diode root, the probes, the output
/// routing and the sliders compute the same numbers.
#[test]
fn the_wdf_program_computes_what_the_model_computes() {
    let _probe = require_faustprobe!();
    let dir = std::env::temp_dir().join(format!("bs-faust-wdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let runs: [(&str, &[(&str, f64)], f64); 6] = [
        ("audio/diode-soft-limiter.bsc", &[], 0.004),
        ("diode-circuits/half-wave-rectifier-filtered.bsc", &[], 0.02),
        ("filters/rc-phase-shift-network-three-section-180-degrees-at-650hz.bsc", &[], 0.01),
        ("audio/speaker-crossover-lc-2way.bsc", &[], 0.01),
        ("audio/pot-dual-pan-control-mono-to-stereo.bsc", &[("P1", 0.2)], 0.01),
        ("audio/guitar-pickup-volume-tone-controls-resonance-sweep.bsc", &[("RT", 0.3), ("VR", 0.8)], 0.01),
    ];
    for (f, set, stop) in runs {
        let name = format!("wdf-{}", f.rsplit('/').next().unwrap().replace(".bsc", ""));
        for (what, rel) in faust_against_rust_wdf(&dir, &name, &example(f), set, stop) {
            eprintln!("{what} {set:?}: faust vs rust {rel:.2e}");
            assert!(rel < 1e-9, "{what} {set:?}: the program differs from the model by {rel:.2e}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
