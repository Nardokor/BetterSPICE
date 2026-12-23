# Updater source (`crates/bs-update/src/`)

The modules of `bs-update`. `lib.rs` wires them together. `patch.rs` is the core: it builds, verifies and applies patches with a lock and a rollback. `sign.rs` signs and verifies with Ed25519. `net.rs` (feature `net`) asks the releases for the newest package for a platform and downloads it. `schedule.rs` decides how often the app asks. `bugreport.rs` sends the problem report. `version.rs` orders version strings. See [RELEASING.md](../../../docs/RELEASING.md) for the flow. Test with `cargo test -p bs-update --features net`.

## Files

| File | What it does |
|---|---|
| `bugreport.rs` | Sends the report from Help > Report a problem (and `bspice report-problem`) as one HTTPS POST to the report Worker, after a size check. |
| `elevate.rs` | The patch step as Windows administrator for an all-users copy: when it is needed, what it trusts, how it starts and answers. |
| `installed.rs` | Windows' list of installed apps after an update: the version and size in the uninstall entry of the copy that was updated. |
| `lib.rs` | Crate root: the module list. `net`, `bugreport` and `schedule` need the `net` feature. |
| `net.rs` | The update check (`check`), package choice (`choose`), hash check (`verified`) and resumable `download`. |
| `patch.rs` | Patch format and `make`, `read`, `apply`, `recover`, with a lock and rollback on failure. |
| `schedule.rs` | Asks at most once a day, keeps the last result in `update-check.json`, retries a failed check after an hour. |
| `sign.rs` | Ed25519 key generation, signing and verification, with room for a second trusted key. |
| `version.rs` | Version order: numbers compare as numbers, a fourth number counts, `-rc1` sorts below the release. |

## Folders

| Folder | What it holds |
|---|---|
| `bin/` | The `bs-patch` program. |
