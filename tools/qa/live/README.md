# Live-view suite (`tools/qa/live/`)

This folder is the live-versus-Simulate suite. `suite.mjs` runs items on worker processes (`worker.mjs`, default 6) and prints one JSON line per check, `{"id","ok","skip","ms","msg"}`, and exits 1 when any check fails. The items come from the groups in `tests/`. `build.mjs` first builds the WASM package and the native driver (`crates/bs-live/examples/live_identity.rs`) from the commit under test, and caches them. Run it with `node tools/qa/live/suite.mjs --tier quick` (or `prerelease`, with `--only`, `--grep`, `--jobs`). The tier runner in [tools/test](../../test/README.md) starts it as the live entries.

## Files

| File | What it does |
|---|---|
| `boards.mjs` | Generates heavy boards of 100 or more parts (net labels, one pin per grid point) for the native-equals-WASM check on big circuits. |
| `build.mjs` | Builds the WASM package and the native live driver from the commit under test into the suite's temp folder, with a keyed cache. |
| `compare-selftest.mjs` | Planted-error proofs of the chunked live-vs-Simulate compare: a Simulate result over one JSON text (`E_RESULT_SIZE`, the one oversized example) is read as typed arrays (`tranPick` for LV-ID2, `tranArrays` for the LV-ID3 hash) and compared / hashed every step, never skipped. The picked read equals the full result on the compared signals, and a planted source change still fails. Run alone, not part of the suite's items. |
| `design-selftest.mjs` | Planted-error proofs of the per-case check design for the five LV-JS2 cases in `tests/accuracy.mjs` (`JS2_CASE`): a 0.077 A bridge commutation error must still fail, a buck NaN edge is skipped while a measurable late edge fails, a 1.5 % oscillator period error fails the start-phase rule, and the interleaved converter's per-period figures against the converged /32 reference pass while a planted 0.06 V switching-node level error fails them. Run alone, not part of the suite's items. |
| `lib.mjs` | Shared parts: loading the engines, the identity schedule, sampler runs, the signal classifier, tolerances and the timing calibration. |
| `proctree.mjs` | Stops a process and every process it started, by PID only, so a timed-out item leaves no child behind. |
| `suite.mjs` | The suite entry: picks items by tier, runs them on workers, prints the JSON lines, runs serial items last and alone. |
| `worker.mjs` | A worker process of `suite.mjs`: takes items over IPC, runs them and turns a throw into a failed check. |

## Folders

| Folder | What it holds |
|---|---|
| `schedule/` | Data: `id1-sessions.tsv`, the live sessions (example file, stop time, step count) that `tests/identity.mjs` replays. |
| `tests/` | The check groups the suite runs. |
