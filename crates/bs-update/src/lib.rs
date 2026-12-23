//! Patches and update checks for BetterSPICE (an update check, plus a plain patch).
//!
//! A patch is a zip of only the files that changed, with a signed `patch.json`. `bs-patch` is the same zip appended to a
//! small program: run it and it finds the installed copy and patches it; the app opens the same file without running it.
//! `patch` applies one with rollback; `elevate` is the patch step as administrator for an all-users copy on Windows; `installed` keeps Windows' list of installed apps right; `net` (feature) asks the private releases repo for a newer version.
pub mod elevate;
pub mod installed;
pub mod patch;
pub mod sign;
pub mod version;
#[cfg(feature = "net")]
pub mod net;
#[cfg(feature = "net")]
pub mod bugreport;
#[cfg(feature = "net")]
pub mod schedule;

/// `app` in a patch and in a release's app.json, and the tag prefix `betterspice-v`.
pub const APP: &str = "betterspice";
