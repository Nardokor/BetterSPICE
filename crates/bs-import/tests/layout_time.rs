//! The SPICE netlist layout of the medium netlist-golden decks (12-17 KB, 89-260 parts) stays byte for byte what it
//! was, and its import stays out of the seconds class on a release build. The biggest deck (`combinational-logic.cir`,
//! 52 KB, 528 parts) is drawn in one routing attempt and the drawing keeps that attempt.
//!
//! The hashes are FNV-1a over the whole emitted `.bsc` document, recorded from the tree before the router's state
//! storage changed. They are the drawing contract for these decks the same way `small_netlists_lay_out_as_before` is
//! for the synthetic chains in `big_netlist_hx3.rs`: a change that reorders equal-cost paths or moves a wire changes
//! them. All three tests are `#[ignore]`d for their run time and run together in the weekly tier (entry
//! `ignored-layout-medium-goldens` in `tools/test/tiers.d/ib3.json`, a release build because the budget is wall
//! clock). Run them by hand the same way:
//!
//!   cargo test --release -p bs-import --test layout_time -- --ignored --nocapture
//!
//! The import budget is a multiple of a fixed calibration workload timed in the same run, so a busier or slower
//! machine does not decide the result: the workload is a deterministic integer mix over a 32 MB buffer and does no
//! routing, so it measures the machine while the decks measure the machine and the router. The multiples are set from
//! the router this test was written for: before the dense state arrays and the single routing attempt it measured
//! about 1.202 / 6.0 / 5.3 s for timing / basics / rf against 0.507 / 1.48 / 1.77 s now, 2.4-4x slower, so a multiple
//! that the router now clears with room still fails that one. A generous absolute ceiling stays as well, so a router
//! that is stuck rather than slower still fails.
//!
//! `tools/netlist-golden/*.cir` are legal decks the importer is expected to read (`tools/README.md`); the folder is
//! part of the repository, not user data.

use std::path::PathBuf;
use std::time::Instant;

use bs_import::{import, ImportResult, MemFiles, Options};

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/netlist-golden").join(name)
}

fn import_once(name: &str) -> (f64, ImportResult) {
    let path = golden(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let t = Instant::now();
    let r = import(name, text.as_bytes(), &MemFiles::default(), &Options::default()).unwrap_or_else(|d| panic!("{name}: {d:?}"));
    (t.elapsed().as_secs_f64(), r)
}

/// Whole-document FNV-1a of each deck as it was drawn before the router's state storage changed.
const HASHES: [(&str, u64); 8] = [
    ("timing.cir", 0x62a88bb9f8a8de47),
    ("mixed-signal.cir", 0x335d1686b4b718e8),
    ("control-systems.cir", 0x9b73a5089547f675),
    ("rf.cir", 0x20bb1f616cfb56a4),
    ("basics.cir", 0x55780e414227a5c5),
    ("logic-families.cir", 0xa664a8b18e908684),
    ("led-drivers.cir", 0x033c0ddb9b32ea78),
    ("pll-and-clocking.cir", 0xb6199aa79fadb6e6),
];

#[test]
#[ignore = "imports eight medium decks (seconds each in release, slow in debug)"]
fn medium_netlists_lay_out_as_before() {
    for (name, want) in HASHES {
        let (_, r) = import_once(name);
        let doc = r.doc.to_string();
        assert_eq!(fnv(&doc), want, "{name}: the layout changed");
        // the drawing is only useful if the import still joins the nets it says it does
        let errors: Vec<&str> = r.diags.iter().filter(|d| d.is_error()).map(|d| d.message.as_str()).collect();
        assert!(errors.is_empty(), "{name}: import errors: {errors:?}");
        assert_eq!(r.report["nets"]["merged"].as_u64(), Some(0), "{name}: the import merged nets");
        assert_eq!(r.report["unmatchedCount"].as_u64(), Some(0), "{name}: parts were left unmatched");
    }
}

/// The fixed calibration workload: [`CAL_WORDS`] u32 values from a xorshift seed (built once, before the timing) mixed
/// with the FNV-1a prime in [`CAL_PASSES`] passes. Each pass feeds the next, so the compiler cannot vectorize the mix
/// away, and the workload does no routing or file work: it measures this machine's speed, not the router's.
const CAL_WORDS: usize = 8 * 1024 * 1024;
const CAL_PASSES: usize = 8;

fn calibration_buffer() -> Vec<u32> {
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    // the values are never all the same, so the mix cannot be folded to a closed form
    (0..CAL_WORDS)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u32
        })
        .collect()
}

/// Seconds one calibration slice took: [`CAL_PASSES`] passes over the buffer. About 60 ms on the machine the
/// multiples below were measured on; a slower machine takes longer, a faster one less, and both the decks and the
/// slices see the same machine.
fn calibration_slice(buf: &[u32]) -> f64 {
    let t = Instant::now();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for pass in 0..CAL_PASSES {
        for &x in buf {
            h = (h ^ (x as u64).wrapping_add(pass as u64)).wrapping_mul(0x100000001b3);
        }
    }
    std::hint::black_box(h);
    t.elapsed().as_secs_f64()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

#[test]
#[ignore = "wall-clock budget, release build only"]
fn medium_netlists_import_in_seconds() {
    // Per deck: the most it may take as a multiple of the calibration workload, and a generous absolute ceiling (the
    // decks measured 0.507 / 1.48 / 1.77 s on the machine the multiples were set on, so the ceiling only catches a
    // router that is stuck, or a machine many times slower than that one).
    const BUDGETS: [(&str, f64, f64); 3] = [("timing.cir", 15.0, 10.0), ("basics.cir", 70.0, 30.0), ("rf.cir", 55.0, 30.0)];
    let buf = calibration_buffer();
    let mut slices: Vec<f64> = Vec::new();
    let mut bests: Vec<f64> = Vec::new();
    for (name, _, _) in BUDGETS {
        slices.push(calibration_slice(&buf));
        let mut best = f64::MAX;
        let mut last = None;
        for _ in 0..3 {
            let (dt, r) = import_once(name);
            best = best.min(dt);
            last = Some(r);
        }
        let r = last.unwrap();
        assert_eq!(r.report["nets"]["merged"].as_u64(), Some(0), "{name}: the import merged nets");
        let errors: Vec<&str> = r.diags.iter().filter(|d| d.is_error()).map(|d| d.message.as_str()).collect();
        assert!(errors.is_empty(), "{name}: import errors: {errors:?}");
        bests.push(best);
        slices.push(calibration_slice(&buf));
    }
    slices.push(calibration_slice(&buf));
    let slice_count = slices.len();
    let calib = median(slices);
    assert!(calib > 0.005, "the calibration workload measured {calib:.4} s, too short to time this machine");
    println!("calibration workload: {calib:.3} s (median of {slice_count} slices)");
    for ((name, multiple, ceiling), best) in BUDGETS.iter().zip(&bests) {
        let ratio = best / calib;
        println!("{name}: best {best:.3} s of 3, {ratio:.1} x the calibration, limit {multiple:.0} x, ceiling {ceiling:.0} s");
        assert!(*best < *ceiling, "{name}: {best:.3} s is over the {ceiling:.0} s ceiling: the router is stuck, not only on a slow machine");
        assert!(
            ratio <= *multiple,
            "{name}: {best:.3} s is {ratio:.1} x the calibration workload ({calib:.3} s), over the {multiple:.0} x \
             limit: the router is slower than this machine explains"
        );
    }
}

/// The biggest netlist deck leaves 58 nets unrouted on its only routing attempt. The retry this test used to guard is
/// gone: one attempt is the contract now, so a retry that comes back fails the record assertion below.
#[test]
#[ignore = "imports the biggest netlist deck (about a minute in release)"]
fn combinational_logic_draws_one_attempt() {
    let name = "combinational-logic.cir";
    let path = golden(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let c = bs_import::read_circuit(name, text.as_bytes(), &MemFiles::default())
        .unwrap_or_else(|| panic!("{name}: not read as a netlist"))
        .unwrap_or_else(|d| panic!("{name}: {d:?}"));
    let t = Instant::now();
    let (_, diags, attempts) = bs_import::layout::draw_with_attempts(&c);
    let dt = t.elapsed().as_secs_f64();
    println!("{name}: attempt {} of {} emitted, failed nets per attempt {:?}, drawing {dt:.1} s", attempts.emitted, attempts.failed.len(), attempts.failed);
    assert!(dt < 300.0, "{name}: the drawing took {dt:.1} s");
    assert_eq!(attempts.failed.len(), 1, "{name}: the sheet must be routed once, {} attempt(s): {:?}", attempts.failed.len(), attempts.failed);
    assert_eq!(attempts.emitted, 0, "{name}: the drawing kept is attempt {}", attempts.emitted);
    assert!(attempts.failed[0] > 0, "{name}: attempt 0 left no net unrouted, so this deck no longer exercises the one-attempt guard");
    let want = format!("{} connection(s) found no free path", attempts.failed[0]);
    assert!(diags.iter().any(|d| d.message.starts_with(&want)), "{name}: the drawing does not report {} failed nets; diagnostics: {:?}", attempts.failed[0], diags.iter().map(|d| d.message.clone()).collect::<Vec<_>>());
}
