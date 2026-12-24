//! Extra integration tests for failure-analysis stage 2 (item E3, `notes/BRIEF-E3.md` sections 1-3): the tool JSON and
//! CSV shape, the `maxDepth` argument contract at the engine level, the vendor/accurate refusal, and a determinism
//! repeat on a cascading fixture. A module of the `it` test binary (`tests/it/main.rs`), like every other engine test
//! module (the tests `README.md` rule: a new test file goes in `tests/it/` with a `mod name;` line and stays a
//! separate binary only if it changes process-wide state - this file changes none):
//!
//! ```text
//! cargo test -p bs-engine --test it cascade_extra::
//! ```
//!
//! Why a second file: W137's `tests/it/cascade.rs` pins the cascade algorithm itself (the closed forms, severities 3/4,
//! the `maxDepth` cut and the 1-vs-6-threads JSON). This file covers what that file does not: the exact `report_json`
//! and `csv_report` surface the UI/export read (`summary.severity["3"]`, the `cascade` array with its camelCase
//! `ratingValue`, the `part:mode` CSV column), the estimate/cap arithmetic for a non-zero depth, the argument defaults
//! and the explicit `0` and `2`, the accurate/vendor refusal on a circuit that would otherwise cascade, and a same-seed
//! repeat.
//!
//! # The API this file fixes
//!
//! ```text
//! bs_engine::fmea
//!     FmeaOptions { ..., max_depth: usize, cascade_refusal: Option<String> }   // max_depth default 3, 0 = stage 1
//!     FmeaRow { ..., cascade: Vec<CascadeStep>, cascade_note: Option<String> }
//!     FmeaSummary { ..., level_3: usize }
//!     FmeaReport { ..., max_depth: usize, cascade_runs: usize }
//!     report_json(r) -> rows[].cascade [{step, part, kind, rating, value, ratingValue, pct, mode}],
//!                        rows[].cascadeNote, maxDepth, cascadeRuns, summary.severity["3"]
//!     csv_report(r)  -> the cascade column ("part:mode" entries joined with ";", "R3:open;R4:open"), then the
//!                       last column "pFail" (empty without a mission time)
//!     estimate_json(r, max_parallel) -> runs = 1 + faults_planned * (1 + max_depth), cascadeUpperBound: true
//! ```
//!
//! `cascade_note`/`cascadeNote` and `cascade_runs`/`cascadeRuns` are the builder's names for the "cascade not checked"
//! state and for the analyses the cascade actually ran; without them an empty `cascade` would read as "nothing burned"
//! on a vendor circuit, which BRIEF-E3 section 2.6 forbids.
//!
//! # CLI and MCP arguments
//!
//! `bs-engine` cannot depend on `bs-cli` (the dependency direction is the other way), and the headless app/MCP harness
//! lives in `crates/bs-cli/tests/app_cli.rs`, so the argument surface is pinned here at the engine level:
//! `FmeaOptions::default().max_depth == 3`, an explicit `0` (stage 1) and an explicit `2`, and the `maxDepth` echo in
//! `report_json`. The CLI flag `--max-depth` is derived from the MCP schema's `maxDepth` by `app_cmd::flag_name`, and
//! `fmea_max_depth` in `crates/bs-cli/src/mcp.rs` parses it (whole number from 0, absent = the engine default); those
//! two layers are covered by W140's `crates/bs-cli` tests (`app_cli.rs`'s headless `fmea` case passes `--max-depth 1`,
//! and `mcp::platform_tests::fmea_max_depth_is_a_whole_number` refuses a fraction). The same rows are expected from
//! `bspice app fmea <file> --analysis op --max-depth N --json` and from the MCP `fmea` tool with `maxDepth: N`; the
//! engine API is the one thing this file can run.
//!
//! # Red first
//!
//! At the base commit `7355e20f2` none of the stage-2 API exists: `FmeaOptions` has no `max_depth`/`cascade_refusal`,
//! `FmeaRow` no `cascade`/`cascade_note`, `FmeaSummary` no `level_3`, `FmeaReport` no `max_depth`/`cascade_runs`. This
//! file is therefore compile-red by design; while it was still a separate test binary, `cargo test -p bs-engine --test
//! cascade_extra` and its errors were recorded in `agents/W145-e3-extra-tests/REPORT.md`. The builder's merge (W140)
//! turned it green with W137's `it/cascade.rs`.
//!
//! # Fixtures (`crates/bs-engine/tests/fixtures/failure/`, all new names, no clash with W137's)
//!
//! | file | circuit | what it pins |
//! |---|---|---|
//! | `cascade_extra_pair.bsc` | 12 V, R1 = R2 = 2 k, both `prated` 0.05 W, OUT at the junction | the plan is exactly two faults (R1 short, R2 short); each short puts 12 V across the other resistor = 12^2 / 2000 = 72 mW = **144 %** -> SMOKE -> open; final V(OUT) = 12 V and I(V1) = 0 (R2 short: OUT is ground, final I(V1) = 0). Used for the estimate/cap numbers (2 faults) and the explicit `0`/`2` depths. |
//! | `cascade_extra_chain.bsc` | 10 V, RS 1 k series, R2 1 k `prated` 0.02, R3 1 k `prated` 0.012, R4 2 k `prated` 0.01, R5 100 k `prated` 0.1, all shunts at X, plus `gnd` | the two-step chain: nominal X = 10/3.51 = **2.849002849 V**, only `R2 open` cascades (X = 10/2.51 = 3.984064 V, R3 = **132.273 %** -> open; X = 10/1.51 = 6.622517 V, R4 = **219.289 %** -> open; then X = 10/1.01 = **9.900990 V** and nothing smokes). Every other single open is a dead end. Used for the JSON/CSV shape and the determinism repeat. |
//! | `cascade_extra_vendor.bsc` | the rated pair plus U1, a `subckt` part (accurate-only) across the source | `needs_accurate` is true (any `subckt`), so P4's `accurate_derate_refusal` refuses the circuit; with the refusal passed in, every row says "cascade not checked", no cascade runs and no row is severity 3 -- while without the refusal the same R1 short destroys R2 at 144 %. |
//!
//! Every value is closed form and was probed at the base commit through the base API (`analysis::op`,
//! `failure_modes::apply`, `stress::derate`); the probe log is quoted in the report.

use bs_engine::fmea::{self, FmeaMeasure, FmeaOptions, FmeaReport, FmeaRow};
use bs_engine::measure::{MeasureDef, MeasureResult};
use bs_engine::Circuit;

/// The failure fixtures' folder (`CARGO_MANIFEST_DIR/tests/fixtures/failure`).
fn read_fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/failure/{name}.bsc", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("Cannot read {path}: {e}"))
}

fn load_fixture(name: &str) -> Circuit {
    match bs_engine::load(&read_fixture(name)) {
        Ok(c) => c,
        Err(d) => panic!("{name}: {d:#?}"),
    }
}

/// A measurement on an operating point: `kind: "value"`, `signal` is `V(NET)` or `I(ID)`.
fn def(name: &str, signal: &str, min: Option<f64>, max: Option<f64>) -> MeasureDef {
    MeasureDef { name: name.into(), kind: "value".into(), signal: signal.into(), min, max, ..Default::default() }
}

/// Stage-2 options: the modes to plan, and the cascade depth (0 = stage 1).
fn options(modes: Option<&[&str]>, max_depth: usize) -> FmeaOptions {
    FmeaOptions { modes: modes.map(|m| m.iter().map(|s| s.to_string()).collect()).unwrap_or_default(), max_depth, ..Default::default() }
}

fn run_with(c: &Circuit, opts: FmeaOptions, measurements: &[MeasureDef]) -> FmeaReport {
    fmea::run(c, &opts, measurements).unwrap_or_else(|d| panic!("{d:#?}"))
}

fn row<'a>(report: &'a FmeaReport, part: &str, mode: &str) -> &'a FmeaRow {
    report
        .rows
        .iter()
        .find(|r| r.part == part && r.mode == mode)
        .unwrap_or_else(|| panic!("no {part} {mode} row; the rows are {:?}", report.rows.iter().map(|r| (r.part.as_str(), r.mode.as_str())).collect::<Vec<_>>()))
}

fn measurement<'a>(row: &'a FmeaRow, name: &str) -> &'a FmeaMeasure {
    row.measurements
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("{} {} has no measurement {name}; it has {:?}", row.part, row.mode, row.measurements.iter().map(|m| m.name.as_str()).collect::<Vec<_>>()))
}

fn value(m: &FmeaMeasure) -> f64 {
    m.value.unwrap_or_else(|| panic!("measurement {} has no value", m.name))
}

fn nominal_value(m: &MeasureResult) -> f64 {
    m.value.unwrap_or_else(|| panic!("nominal {} has no value", m.name))
}

/// The overstress chain of one row as (step, part, kind, rating, mode), in the order the steps were applied. Building a
/// tuple keeps the step type out of this file: only the field *names* are part of the contract.
fn cascade_of(row: &FmeaRow) -> Vec<(usize, String, String, String, String)> {
    row.cascade.iter().map(|s| (s.step, s.part.clone(), s.kind.clone(), s.rating.clone(), s.mode.clone())).collect()
}

/// A row of the tool JSON, found by part and mode.
fn json_row<'a>(json: &'a serde_json::Value, part: &str, mode: &str) -> &'a serde_json::Value {
    json["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("the report JSON has no rows array: {json}"))
        .iter()
        .find(|r| r["part"] == part && r["mode"] == mode)
        .unwrap_or_else(|| panic!("no {part} {mode} row in the report JSON: {json}"))
}

/// Relative closeness: `|a - b| <= tol * (1 + |b|)`.
fn close_rel(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * (1.0 + b.abs())
}

fn pair_defs() -> Vec<MeasureDef> {
    vec![def("V(OUT)", "V(OUT)", Some(4.0), Some(8.0)), def("I(V1)", "I(V1)", None, None)]
}

fn chain_defs() -> Vec<MeasureDef> {
    vec![def("V(X)", "V(X)", Some(2.7), Some(3.0)), def("I(V1)", "I(V1)", None, None)]
}

/// The exact refusal `bs_verify::report_sec::accurate_derate_refusal` produces for `cascade_extra_vendor.bsc` (P4's
/// message and fix, `report_sec.rs:446`). `bs-engine` cannot call `bs-verify` (the dependency is the other way, and
/// `bs-engine` must not grow a bs-models dependency), so the CLI computes it and passes it into `FmeaOptions`; the engine
/// carries it verbatim into every row's `cascade_note`. A change to P4's wording changes this constant only.
const P4_REFUSAL: &str = "U1 (subckt) needs the accurate deck, which has no derating figures. The built-in engine judges a stand-in, so a derating row can read 0 W / 0 % and PASS on a part the vendor run shows over its rating. Check the ratings in the exported netlist (`bspice export-spice`), or derate the behavioural model.";

// ------------------------------------------------------------------------------------ the JSON shape

/// The tool JSON of a cascading run: `summary.severity["3"]`, the `cascade` array on the row with its exact figures and
/// the camelCase `ratingValue`, the `maxDepth`/`cascadeRuns` echoes and the `cascadeNote` null on a checked row.
///
/// Fixture `cascade_extra_chain.bsc`, modes `["open"]`, default depth 3. Five fault rows: only `R2 open` cascades
/// (step 1 R3 over `prated` 132.2730327 %, step 2 R4 over `prated` 219.2886277 %; the last circuit reads X = 9.900990099
/// V and I(V1) = -99.00990099 uA). The other four opens are stage 1: RS open 0 V (fails 2.7..3.0 V), R3 open 3.984064 V
/// (fails), R4 open 3.322259 V (fails), R5 open 2.857143 V (PASS, I(V1) moved 0.11 % < the 1 % band) -> level 0 1,
/// level 2 3, level 3 1.
#[test]
fn the_json_carries_the_cascade_level_three_and_the_final_values() {
    let c = load_fixture("cascade_extra_chain");
    let defs = chain_defs();
    let report = run_with(&c, options(Some(&["open"]), 3), &defs);

    assert!(close_rel(nominal_value(&report.nominal.measures[0]), 2.84900284900284895, 1e-12), "nominal X = 10 / 3.51 V, got {}", nominal_value(&report.nominal.measures[0]));
    assert!(close_rel(nominal_value(&report.nominal.measures[1]), -0.00715099715099715, 1e-12), "nominal I(V1) = -10 / 1398.406 ohm, got {}", nominal_value(&report.nominal.measures[1]));
    assert_eq!((report.faults_planned, report.faults_run, report.failed_runs), (5, 5, 0));
    assert_eq!(report.max_depth, 3, "the default cascade depth is 3");
    assert_eq!(report.cascade_runs, 2, "R2 open ran two cascade analyses; the other rows ran none");
    assert_eq!(report.rows.len(), 5, "RS open, R2 open, R3 open, R4 open, R5 open");
    assert_eq!(report.summary.level_3, 1, "one destructive row");
    assert_eq!(
        (report.summary.level_0, report.summary.level_1, report.summary.level_2, report.summary.level_4),
        (1, 0, 3, 0),
        "level 0 is the R5 open row; the three failing opens (RS/R3/R4) are level 2; no level 1 or 4"
    );

    let r = row(&report, "R2", "open");
    assert_eq!(r.severity, Some(3), "R2 open destroys R3 and R4: destructive, not the stage-1 2");
    assert_eq!(
        cascade_of(r),
        vec![
            (1, "R3".to_string(), "res".to_string(), "prated".to_string(), "open".to_string()),
            (2, "R4".to_string(), "res".to_string(), "prated".to_string(), "open".to_string()),
        ]
    );
    // the row is judged on the last circuit of the chain, not on the step that spotted the next part
    assert!(close_rel(value(measurement(r, "V(X)")), 9.9009900990099009, 1e-9), "final X = 10 / 1.01 V, got {}", value(measurement(r, "V(X)")));
    assert!(close_rel(value(measurement(r, "I(V1)")), -9.9009900990099017e-5, 1e-9), "final I(V1) = -X / 100 k, got {}", value(measurement(r, "I(V1)")));
    assert_eq!(measurement(r, "V(X)").pass, Some(false), "9.9 V leaves 2.7..3.0 V, but severity 3 is the destruction, not the final spec");
    assert!(r.warnings.iter().all(|w| !w.starts_with("W_CASCADE_DEPTH")), "the chain stopped by itself: no depth warning, got {:?}", r.warnings);

    let json = fmea::report_json(&report);
    assert_eq!(json["maxDepth"].as_u64(), Some(3), "{json}");
    assert_eq!(json["cascadeRuns"].as_u64(), Some(2), "{json}");
    let severity = &json["summary"]["severity"];
    assert_eq!(severity["3"].as_u64(), Some(1), "summary.severity[\"3\"] is the level_3 count: {json}");
    assert_eq!(severity["2"].as_u64(), Some(3), "{json}");
    assert_eq!(severity["0"].as_u64(), Some(1), "{json}");
    assert_eq!(severity["1"].as_u64(), Some(0), "{json}");
    assert_eq!(severity["4"].as_u64(), Some(0), "{json}");

    let jr = json_row(&json, "R2", "open");
    assert_eq!(jr["severity"].as_u64(), Some(3), "{jr}");
    let chain = jr["cascade"].as_array().unwrap_or_else(|| panic!("no cascade array in {jr}"));
    assert_eq!(chain.len(), 2, "{jr}");
    let first = &chain[0];
    assert_eq!(
        (first["step"].as_u64(), first["part"].as_str(), first["kind"].as_str(), first["rating"].as_str(), first["mode"].as_str()),
        (Some(1), Some("R3"), Some("res"), Some("prated"), Some("open")),
        "{first}"
    );
    assert!(close_rel(first["value"].as_f64().unwrap_or(f64::NAN), 0.015872763924382152, 1e-9), "{first}");
    assert!(close_rel(first["ratingValue"].as_f64().unwrap_or(f64::NAN), 0.012, 1e-12), "the JSON key is camelCase ratingValue: {first}");
    assert!(close_rel(first["pct"].as_f64().unwrap_or(f64::NAN), 132.27303270318458, 1e-9), "{first}");
    assert!(first.get("rating_value").is_none(), "no snake_case key in the tool JSON: {first}");
    let second = &chain[1];
    assert_eq!(
        (second["step"].as_u64(), second["part"].as_str(), second["kind"].as_str(), second["rating"].as_str(), second["mode"].as_str()),
        (Some(2), Some("R4"), Some("res"), Some("prated"), Some("open")),
        "{second}"
    );
    assert!(close_rel(second["value"].as_f64().unwrap_or(f64::NAN), 0.021928862769176792, 1e-9), "{second}");
    assert!(close_rel(second["ratingValue"].as_f64().unwrap_or(f64::NAN), 0.01, 1e-12), "{second}");
    assert!(close_rel(second["pct"].as_f64().unwrap_or(f64::NAN), 219.2886276917679, 1e-9), "{second}");
    assert!(jr["cascadeNote"].is_null(), "a checked cascade has no note: {jr}");

    // a checked row that burned nothing carries the empty array and no note: the UI never has to guess
    let other = json_row(&json, "R5", "open");
    assert_eq!(other["cascade"].as_array().map(Vec::len), Some(0), "{other}");
    assert!(other["cascadeNote"].is_null(), "{other}");
    assert_eq!(other["severity"].as_u64(), Some(0), "{other}");
}

// ------------------------------------------------------------------------------------- the CSV shape

/// The CSV carries the stage-2 chain in its own column as "part:mode" entries joined with ";", and the row's severity 3.
/// The header gains one column before the last (`cascade`) and, since stage 3, the importance columns (`birnbaum`,
/// `importanceRank`) and ends with the mission-time `pFail` column (empty without a mission time); a checked row with no
/// cascade has an empty cascade field (never a missing column, so a consumer can split on the comma).
#[test]
fn the_csv_carries_the_part_mode_chain_in_the_last_column() {
    let c = load_fixture("cascade_extra_chain");
    let report = run_with(&c, options(Some(&["open"]), 3), &chain_defs());
    let csv = fmea::csv_report(&report);
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 11, "a header plus five rows times two measurements: {csv}");
    let header: Vec<&str> = lines[0].split(',').collect();
    assert_eq!(header.len(), 23, "the E2 header plus the cascade, importance and pFail columns: {csv}");
    assert_eq!(header[19], "cascade", "the cascade column stays before pFail: {csv}");
    assert_eq!((header[20], header[21]), ("birnbaum", "importanceRank"), "the importance columns come after cascade: {csv}");
    assert_eq!(*header.last().unwrap_or(&""), "pFail", "the new last column is pFail: {csv}");

    let mut cascading = 0;
    let mut plain = 0;
    for line in &lines[1..] {
        let cols: Vec<&str> = line.split(',').collect();
        assert_eq!(cols.len(), 23, "every line keeps the 23 columns: {line}");
        let chain = cols[19];
        let last = *cols.last().unwrap_or(&"");
        assert_eq!(last, "", "no mission time in this run, so every pFail cell is empty: {line}");
        if cols[0] == "R2" && cols[2] == "open" {
            assert_eq!(cols[6], "3", "the CSV carries the destructive severity: {line}");
            assert_eq!(chain, "R3:open;R4:open", "the two steps in order: {line}");
            cascading += 1;
        } else {
            assert_eq!(chain, "", "a checked row with no cascade has an empty cascade field: {line}");
            plain += 1;
        }
    }
    assert_eq!(cascading, 2, "the R2 open row has two measurements, so two lines");
    assert_eq!(plain, 8, "the four other rows times two measurements");
}

// ------------------------------------------------------------------------------ the estimate and the cap

/// The estimate and the 2000-run cap count the cascade as an upper bound, on a fixture whose plan is exactly two faults
/// (`cascade_extra_pair.bsc` with modes `["short"]`: R1 short and R2 short). `runs = 1 + faults * (1 + maxDepth)`, so
/// 9 at the default 3, 7 at an explicit 2 and 3 at `maxDepth` 0. `maxDepth` 998 gives 1999 (under the cap, and the run
/// still stops after each chain); 999 gives 2001 and is refused with E2's stage-1 count in the message.
#[test]
fn the_estimate_and_the_cap_count_the_cascade_upper_bound() {
    let c = load_fixture("cascade_extra_pair");
    let defs = pair_defs();

    let report = run_with(&c, options(Some(&["short"]), 3), &defs);
    assert_eq!((report.faults_planned, report.faults_run, report.cascade_runs), (2, 2, 2), "the plan is exactly the two shorts");
    let estimate = fmea::estimate_json(&report, 2);
    assert_eq!(estimate["faults"].as_u64(), Some(2), "{estimate}");
    assert_eq!(estimate["maxDepth"].as_u64(), Some(3), "{estimate}");
    assert_eq!(estimate["runs"].as_u64(), Some(9), "1 + 2 * (1 + 3) = 9, got {estimate}");
    assert_eq!(estimate["cascadeUpperBound"].as_bool(), Some(true), "the estimate must say it is an upper bound: {estimate}");
    assert_eq!(estimate["maxParallelRuns"].as_u64(), Some(2), "{estimate}");

    let depth_two = run_with(&c, options(Some(&["short"]), 2), &defs);
    assert_eq!(fmea::estimate_json(&depth_two, 2)["runs"].as_u64(), Some(7), "1 + 2 * (1 + 2) = 7");
    let stage_one = run_with(&c, options(Some(&["short"]), 0), &defs);
    assert_eq!(fmea::estimate_json(&stage_one, 2)["runs"].as_u64(), Some(3), "stage 1: 1 nominal + 2 faults");
    assert_eq!(stage_one.cascade_runs, 0, "maxDepth 0 runs no cascade analysis");

    // the CLI's `--estimate` sets maxFaults 0 and plans the full two faults: 1 + 2 * (1 + 998) = 1999
    let estimate_only = fmea::run(&c, &FmeaOptions { max_depth: 998, max_faults: Some(0), modes: vec!["short".into()], ..Default::default() }, &defs)
        .unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!((estimate_only.faults_planned, estimate_only.faults_run, estimate_only.cascade_runs), (2, 0, 0));
    let estimate = fmea::estimate_json(&estimate_only, 6);
    assert_eq!(estimate["runs"].as_u64(), Some(1999), "1 + 2 * (1 + 998) = 1999, got {estimate}");
    assert_eq!(estimate["maxDepth"].as_u64(), Some(998), "{estimate}");
    assert_eq!(estimate["cascadeUpperBound"].as_bool(), Some(true), "{estimate}");

    // 1999 upper-bound runs is under the cap and the run itself stops after each one-step chain: 1 + 2 + 2 = 5 analyses,
    // far below the 1999 the estimate quotes, which is the point of calling it an upper bound.
    let deep = run_with(&c, options(Some(&["short"]), 998), &defs);
    assert_eq!((deep.faults_run, deep.cascade_runs), (2, 2));
    assert!(1 + deep.faults_run + deep.cascade_runs < fmea::estimate_json(&deep, 6)["runs"].as_u64().unwrap_or(0) as usize, "the estimate is an upper bound over the analyses actually run");

    // 1 + 2 * (1 + 999) = 2001 is over the limit: refused before any analysis, with E2's stage-1 count and the bound
    let err = fmea::run(&c, &FmeaOptions { max_depth: 999, modes: vec!["short".into()], ..Default::default() }, &defs)
        .expect_err("the cascade upper bound must count into the run cap");
    assert_eq!(err[0].code, bs_engine::codes::E_PARAM, "{err:#?}");
    let message = &err[0].message;
    assert!(message.contains("1 nominal and 2 faults"), "E2's stage-1 count stays in the message: {message}");
    assert!(message.contains("2001"), "the upper bound is named: {message}");
    assert!(message.contains("maxDepth 999"), "the depth that caused it is named: {message}");
    assert!(message.contains("over the limit of 2000"), "{message}");
}

// -------------------------------------------------------------------------------- the depth arguments

/// The `maxDepth` contract at the engine level: the default is 3, an explicit 0 is stage 1 (no cascade, no cascade
/// analysis, the E2 severity), an explicit 2 is honoured, and `report_json` echoes the depth the caller asked for.
/// This is the engine half of `--max-depth`/`maxDepth`; the CLI/MCP parsing layer is described in the module doc.
#[test]
fn max_depth_defaults_to_three_and_explicit_zero_and_two_are_honoured() {
    assert_eq!(FmeaOptions::default().max_depth, 3, "the default cascade depth is 3 (BRIEF-E3 section 2.3)");
    assert_eq!(FmeaOptions::default().cascade_refusal, None, "a plain circuit is cascade-checked by default");
    let c = load_fixture("cascade_extra_pair");
    let defs = pair_defs();

    // explicit 0: stage 1 only. R1 short leaves OUT at 12 V (fails 4..8 V) -> E2's severity 2, no cascade, no analysis.
    let stage_one = run_with(&c, options(Some(&["short"]), 0), &defs);
    assert_eq!(stage_one.max_depth, 0);
    assert_eq!(stage_one.cascade_runs, 0);
    let r1 = row(&stage_one, "R1", "short");
    assert_eq!(r1.severity, Some(2), "maxDepth 0 is E2's stage 1: 12 V leaves 4..8 V");
    assert!(r1.cascade.is_empty(), "maxDepth 0 has no cascade: {:?}", cascade_of(r1));
    assert!(close_rel(value(measurement(r1, "V(OUT)")), 12.0, 1e-12));
    assert!(close_rel(value(measurement(r1, "I(V1)")), -0.006, 1e-12), "12 V across 4 k = 6 mA");
    assert_eq!(stage_one.summary.level_3, 0);
    let stage_one_json = fmea::report_json(&stage_one);
    assert_eq!(stage_one_json["maxDepth"].as_u64(), Some(0), "{stage_one_json}");
    assert_eq!(stage_one_json["cascadeRuns"].as_u64(), Some(0), "{stage_one_json}");
    assert_eq!(stage_one_json["summary"]["severity"]["3"].as_u64(), Some(0), "{stage_one_json}");

    // explicit 2: both shorts cascade one step (the chain stops there by itself), 2 analyses, no cut warning.
    let depth_two = run_with(&c, options(Some(&["short"]), 2), &defs);
    assert_eq!(depth_two.max_depth, 2);
    assert_eq!(depth_two.cascade_runs, 2, "one cascade analysis per short row");
    let r1 = row(&depth_two, "R1", "short");
    assert_eq!(r1.severity, Some(3));
    assert_eq!(cascade_of(r1), vec![(1, "R2".to_string(), "res".to_string(), "prated".to_string(), "open".to_string())]);
    assert!(close_rel(r1.cascade[0].value, 0.07200000000000001, 1e-9), "12^2 / 2000 = 72 mW, got {}", r1.cascade[0].value);
    assert!(close_rel(r1.cascade[0].rating_value, 0.05, 1e-12));
    assert!(close_rel(r1.cascade[0].pct, 144.0, 1e-9), "72 mW is 144 % of 50 mW, got {}", r1.cascade[0].pct);
    assert!(close_rel(value(measurement(r1, "V(OUT)")), 12.0, 1e-12), "after R2 opens the shorted R1 holds OUT at IN");
    assert!(close_rel(value(measurement(r1, "I(V1)")), 0.0, 1e-12), "R2 open: no current");
    assert!(r1.warnings.iter().all(|w| !w.starts_with("W_CASCADE_DEPTH")), "the chain ended, it was not cut: {:?}", r1.warnings);
    let r2 = row(&depth_two, "R2", "short");
    assert_eq!(r2.severity, Some(3));
    assert_eq!(cascade_of(r2), vec![(1, "R1".to_string(), "res".to_string(), "prated".to_string(), "open".to_string())]);
    assert_eq!(measurement(r2, "V(OUT)").value, None, "OUT is the ground net after the R2 short");
    assert!(close_rel(value(measurement(r2, "I(V1)")), 0.0, 1e-12), "R1 open: no current");
    assert_eq!(depth_two.summary.level_3, 2);
    let depth_two_json = fmea::report_json(&depth_two);
    assert_eq!(depth_two_json["maxDepth"].as_u64(), Some(2), "{depth_two_json}");
    assert_eq!(depth_two_json["cascadeRuns"].as_u64(), Some(2), "{depth_two_json}");

    // the default run gives the same steps as the explicit 2 (the chain is shorter than either depth) and echoes 3
    let default = run_with(&c, FmeaOptions { modes: vec!["short".into()], ..Default::default() }, &defs);
    assert_eq!(default.max_depth, 3);
    assert_eq!(cascade_of(row(&default, "R1", "short")), cascade_of(row(&depth_two, "R1", "short")));
    assert_eq!(default.cascade_runs, 2);
    assert_eq!(fmea::report_json(&default)["maxDepth"].as_u64(), Some(3));
}

// ------------------------------------------------------------------------------ the vendor refusal

/// A circuit the accurate deck refuses must not cascade: `needs_accurate` is true for any `subckt` (U1 here), P4 refuses
/// the derating report (`bs_verify::report_sec::accurate_derate_refusal`, E_MODEL), and E3 refuses only the cascade: the
/// FMEA still runs on the stand-in, every row says "cascade not checked" with that same message, no derating runs and no
/// row is severity 3. The control run without the refusal proves the refusal suppresses a real cascade (R1 short would
/// destroy R2 at 144 %).
#[test]
fn a_vendor_circuit_is_refused_and_never_cascades() {
    let c = load_fixture("cascade_extra_vendor");
    assert!(c.parts.iter().any(|p| p.kind == "subckt"), "the fixture must carry the accurate-only subckt U1: {:?}", c.parts.iter().map(|p| (p.id.as_str(), p.kind.as_str())).collect::<Vec<_>>());
    let defs = pair_defs();

    // without its live model U1 would be left out of every run: the estimate does not start and names it
    let mut open = c.clone();
    open.parts.iter_mut().find(|p| p.id == "U1").unwrap().p.remove("equiv");
    let e = fmea::run(&open, &options(Some(&["short"]), 2), &defs).expect_err("a part would be left out");
    assert!(e[0].is_error() && e[0].message == "The failure estimate cannot run U1 (LOAD): no live model." && e[0].parts == ["U1"], "{e:?}");

    // the control: without the refusal the same fixture does cascade, so the test below cannot pass by accident
    let control = run_with(&c, options(Some(&["short"]), 2), &defs);
    assert!(close_rel(nominal_value(&control.nominal.measures[0]), 6.0, 1e-12), "U1 across the source does not change the pair's nominal OUT");
    let burned = row(&control, "R1", "short");
    assert_eq!(burned.severity, Some(3), "without the refusal R1 short destroys R2");
    assert_eq!(cascade_of(burned), vec![(1, "R2".to_string(), "res".to_string(), "prated".to_string(), "open".to_string())]);
    assert!(close_rel(burned.cascade[0].pct, 144.0, 1e-9));
    // the mirror row cascades too: R2 short puts 12 V across R1
    let mirror = row(&control, "R2", "short");
    assert_eq!(mirror.severity, Some(3));
    assert_eq!(cascade_of(mirror), vec![(1, "R1".to_string(), "res".to_string(), "prated".to_string(), "open".to_string())]);
    assert_eq!(control.cascade_runs, 2);
    assert_eq!(control.summary.level_3, 2);

    let refused = run_with(&c, FmeaOptions { cascade_refusal: Some(P4_REFUSAL.to_string()), ..options(Some(&["short"]), 2) }, &defs);
    assert!(close_rel(nominal_value(&refused.nominal.measures[0]), 6.0, 1e-12), "the FMEA itself still runs on the stand-in");
    assert_eq!(refused.faults_run, 2, "both faults are still run and judged; only the cascade is refused");
    assert_eq!(refused.cascade_runs, 0, "a refused cascade runs no derating and no extra analysis");
    assert_eq!(refused.summary.level_3, 0, "a refused circuit can never be destructive");
    for r in &refused.rows {
        assert!(r.cascade.is_empty(), "{} {} must not carry a cascade: {:?}", r.part, r.mode, cascade_of(r));
        assert_ne!(r.severity, Some(3), "{} {}", r.part, r.mode);
        assert!(r.warnings.iter().all(|w| !w.starts_with("W_CASCADE_DEPTH")), "{} {}", r.part, r.mode);
        let note = r.cascade_note.as_deref().unwrap_or_else(|| panic!("{} {} must say why the cascade was not checked", r.part, r.mode));
        assert!(note.starts_with("cascade not checked"), "the note's shape is fixed so the UI can show it: {note}");
        assert!(note.contains("E_MODEL"), "the note carries P4's E_MODEL code: {note}");
        assert!(note.contains(P4_REFUSAL), "the engine must carry P4's refusal verbatim, got {note}");
        assert!(note.contains("U1") && note.contains("accurate"), "the refusal names the part and the deck: {note}");
    }
    // the rows are E2's stage-1 rows: the refusal stops only the cascade, never the fault analysis
    let r1 = row(&refused, "R1", "short");
    assert_eq!(r1.severity, Some(2), "12 V leaves 4..8 V: E2's fails-spec level, not destructive");
    assert!(close_rel(value(measurement(r1, "V(OUT)")), 12.0, 1e-12));

    let json = fmea::report_json(&refused);
    assert_eq!(json["cascadeRuns"].as_u64(), Some(0), "{json}");
    assert_eq!(json["summary"]["severity"]["3"].as_u64(), Some(0), "{json}");
    for jr in json["rows"].as_array().unwrap_or_else(|| panic!("no rows in {json}")) {
        assert_eq!(jr["cascade"].as_array().map(Vec::len), Some(0), "the cascade array is present and empty: {jr}");
        let note = jr["cascadeNote"].as_str().unwrap_or_else(|| panic!("no cascadeNote in {jr}"));
        assert!(note.starts_with("cascade not checked") && note.contains("E_MODEL") && note.contains("U1"), "{note}");
    }

    // maxDepth 0 has no cascade to check: the refusal changes nothing at stage 1
    let stage_one = run_with(&c, options(Some(&["short"]), 0), &defs);
    let stage_one_refused = run_with(&c, FmeaOptions { cascade_refusal: Some(P4_REFUSAL.to_string()), ..options(Some(&["short"]), 0) }, &defs);
    assert_eq!(stage_one.rows.len(), stage_one_refused.rows.len());
    for (a, b) in stage_one.rows.iter().zip(&stage_one_refused.rows) {
        assert_eq!((a.part.as_str(), a.mode.as_str(), a.severity), (b.part.as_str(), b.mode.as_str(), b.severity), "{} {}", a.part, a.mode);
        assert!(b.cascade.is_empty() && b.cascade_note.is_none(), "stage 1 has no cascade and needs no note: {} {}", b.part, b.mode);
        for (ma, mb) in a.measurements.iter().zip(&b.measurements) {
            assert_eq!(ma.value.map(f64::to_bits), mb.value.map(f64::to_bits), "{} {} {}", a.part, a.mode, ma.name);
        }
    }
}

// ------------------------------------------------------------------------------------------ determinism

/// The same seed gives the same cascade: two engine runs (same process, same options) produce byte-identical
/// `report_json` and `csv_report`, including the two-step chain. This is the same-seed repeat; W137's `it/cascade.rs`
/// pins the 1-vs-6-threads variant.
#[test]
fn the_same_seed_repeats_the_cascade_byte_for_byte() {
    let c = load_fixture("cascade_extra_chain");
    let defs = chain_defs();
    let opts = options(Some(&["open"]), 3);
    let first = run_with(&c, opts.clone(), &defs);
    let second = run_with(&c, opts, &defs);
    assert_eq!(first.seed, 1, "the default seed is 1 and is echoed");
    assert_eq!(second.seed, 1);
    assert_eq!(first.cascade_runs, 2);
    assert_eq!(second.cascade_runs, 2);

    let json = |r: &FmeaReport| serde_json::to_string(&fmea::report_json(r)).unwrap_or_else(|e| panic!("report JSON: {e}"));
    assert_eq!(json(&first), json(&second), "the same seed must give the same cascade report");
    assert_eq!(fmea::csv_report(&first), fmea::csv_report(&second), "and the same CSV");

    // the repeated chain is still the two-step one, not an empty or reordered one
    let a = row(&first, "R2", "open");
    let b = row(&second, "R2", "open");
    assert_eq!(a.cascade, b.cascade, "the cascade steps must be equal, including their f64 figures");
    assert_eq!(
        cascade_of(a),
        vec![
            (1, "R3".to_string(), "res".to_string(), "prated".to_string(), "open".to_string()),
            (2, "R4".to_string(), "res".to_string(), "prated".to_string(), "open".to_string()),
        ]
    );
    assert_eq!(a.severity, Some(3));
    assert_eq!(first.summary.level_3, 1, "the repeat is destructive too");
}
