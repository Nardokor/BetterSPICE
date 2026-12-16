//! The live-view family interface: one family per file under `equiv_multi/`.
//!
//! A family is one template of the automatic run (`bspice models generic`) and one step of `bspice models equiv
//! --family multi`: it says whether it applies to a catalog entry, measures the vendor model in ngspice, fits its
//! engine part and returns a record with the measured error and the error limit the fit is kept within.
//!
//! To add a family:
//!
//! 1. write `equiv_multi/<name>.rs` with a unit struct and `impl Family for <Name>Family`;
//! 2. add one line to the list in [`super::families`]: `&<name>::<Name>Family,`.
//!
//! `applies` must decide from the job's kind, part number and pin names only: no ngspice runs there. `fit` measures
//! the vendor model in `rig` and returns the fit; `Err` is for ngspice failing (the caller stops the part on a fatal
//! failure, and tries the next family otherwise). A fit that is a real candidate but misses its limit is returned
//! with `limit` set and `over_limit = true`: the generic run keeps the best of those and flags it, while
//! `models equiv --family multi` ignores it and moves on, as it always did.

use crate::equiv::{EquivJob, EquivOut};
use crate::ng::NgFail;

use super::PinRig;

/// One family of vendor subcircuits: whether it applies, its measurement, its fit, and the record with its error
/// (`err`, `max`) and its limit (`limit`, `over_limit`).
pub trait Family: Send + Sync {
    /// Family name in records and flags ("network", "mos", "logic", "opamp", "regulator", ...).
    fn name(&self) -> &'static str;

    /// True when this family is a candidate for the model: from its kind, part number and pin names only (no
    /// ngspice). A family that applies but does not fit the model sets `why` in [`Family::fit`] and returns
    /// `Ok(None)`, so later families are tried.
    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool;

    /// Measure the vendor model in `rig`, fit this family's template against the measurement, and return the
    /// record with its error (`err`, and `max` where there is a second figure) and its limit (`limit`; `over_limit`
    /// when the fit misses it). `Ok(None)` means the model is not this family's part and `why` says why.
    /// `Err` means ngspice failed; a fatal failure (`fatal` or `rig.dead`) stops the part.
    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail>;

    /// True for a family that fits `.model` cards or accurate-only models (BSIM / other-level devices fitted from
    /// measured curves) rather than subcircuits. The generic run calls those families only in its accurate-only
    /// stage, with `job.mode == "accurate"` and `rig.deck` / `rig.model` / `rig.mode` set to the vendor `.model`
    /// card (raw text first, then the converted deck when that did not fit); `models equiv --family multi` never
    /// calls them. Return `Ok(None)` with `why` (not `Err`) when a raw run fails non-fatally, so the driver tries
    /// the converted deck next.
    fn serves_models(&self) -> bool {
        false
    }

    /// True for a family that fits a block to measured figures: the vendor's own network, which is exact, is taken
    /// instead when it fits as well.
    fn yields_to_network(&self) -> bool {
        false
    }

    /// True for a family whose error on the vendor's original text only asks for the converted text: the families
    /// after it are still tried on the original text first.
    fn retries_converted(&self) -> bool {
        false
    }

    /// True for a family whose fit is kept even when it misses its limit: the part still computes its function from the
    /// table and only a fitted figure (a delay) is over the limit, so the block runs as functional with `over_limit`
    /// set rather than falling to the N-port placeholder. Only the truth-table family says so: a table that is wrong
    /// is no fit at all (`fit` returns `None`), a table whose delay is over the limit is a candidate worth keeping.
    fn keeps_over_limit(&self) -> bool {
        false
    }
}

/// A family that builds a live-view record for a Cadence-encrypted model from datasheet values already on this
/// machine. It never opens or runs the encrypted vendor file: the automatic run calls it before it marks the entry
/// `encrypted`, and a `None` answer leaves the entry without a live record.
pub trait DatasheetFamily: Send + Sync {
    /// Family name in records and flags ("datasheet-regulator", "datasheet-gate", ...).
    fn name(&self) -> &'static str;
    /// Fit the datasheet record for `job` (id, part number, kind, pins); `None` when there is no datasheet record
    /// for the part. The record is a normal [`EquivOut`] (`equiv`, `err`, `limit`, `over_limit`, `how`).
    fn fit(&self, job: &EquivJob, pins: &[String]) -> Option<EquivOut>;
}

/// Whether a family record is within its limit: the record says so (`over_limit`), and when it carries a numeric
/// limit (`limit > 0`) its error is compared with it too (a family that sets neither is an exact table fit).
pub fn within(o: &EquivOut) -> bool {
    !o.over_limit && (o.limit <= 0.0 || o.err <= o.limit)
}
