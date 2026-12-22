# Desktop app shell (`src-tauri/`)

The Tauri 2 shell of BetterSPICE. The Rust crate `betterspice` (library `betterspice_lib`) opens one window that shows the Preact UI from `ui/` (the dev server in development, `ui/dist` in a build). The window talks to the Rust side in two ways. The UI calls commands with `invoke` from `@tauri-apps/api/core` (for example `simulate`, `open_file`, `import_file`, `report`), and the Rust side sends events back, such as `file://changed` from `src/watcher.rs` and `agent://request` from `src/agent_api.rs`. The commands are registered in `src/lib.rs` in one `generate_handler!` list, and most of them are thin wrappers over `bs-cli`, `bs-engine`, `bs-import`, `bs-verify`, `bs-live` and `bs-update`. Run the Rust tests with `cargo test -p betterspice`. How to run and build the app from source is in [GETTING_STARTED.md](../docs/GETTING_STARTED.md). The installer flow is in [RELEASING.md](../docs/RELEASING.md) and the agent protocol in [AGENT_API.md](../docs/AGENT_API.md).

## Files

| File | What it does |
|---|---|
| `.gitignore` | Ignores the `target/` build folder and the generated `gen/schemas/`. |
| `Cargo.toml` | Crate manifest: Tauri 2, the dialog and single-instance plugins, the workspace crates the commands call, and on Linux `webkit2gtk` for the window's media-stream setting. Features `custom-protocol` and `test-dialogs`. |
| `Info.plist` | Merged into the Mac app's Info.plist by Tauri: `NSMicrophoneUsageDescription`, why the Faust tab's live input asks for the microphone. |
| `build.rs` | Runs `tauri-build` and embeds `windows-app-manifest.xml` into every Windows artifact so test binaries load. |
| `tauri.bundle.json` | Config overlay for a bundled build: runs `scripts/prepare-bundle.mjs`, adds the `bspice` sidecar, the examples, the part library and ngspice as resources. |
| `tauri.conf.json` | Main Tauri config: product name, window, dev and build commands, the NSIS target, file associations. |
| `tauri.full.json` | Overlay that adds the model library zip and `bs-unzip.exe` as resources and an offline WebView2 installer. |
| `tauri.full.linux.json` | Overlay that adds the unpacked model library folder as a resource on Linux. |
| `tauri.linux.conf.json` | Linux bundle config: deb and AppImage targets, MIME type and icon files. |
| `tauri.macos.conf.json` | macOS bundle config: app and dmg targets, minimum system version, ad-hoc signing with the hardened runtime and `macos.entitlements`. |
| `macos.entitlements` | The Mac app's entitlements: `disable-library-validation` (an ad-hoc signature has no Team ID, so without it the hardened runtime refuses the bundled ngspice) and `device.audio-input` (the Faust tab's live input: the hardened runtime refuses the microphone without it). |
| `tauri.prereq.json` | Overlay that adds the staged prerequisite installers as resources. |
| `tauri.ti-offline.json` | Overlay that adds the offline TI PSpice model library zip as a resource. |
| `tauri.ti.json` | Overlay that adds the TI PSpice setup program as a resource. |
| `tauri.update.json` | Overlay that adds the staged `update.json` as a resource. |
| `windows-app-manifest.xml` | Windows application manifest that requests Common Controls version 6. |

## Folders

| Folder | What it holds |
|---|---|
| `capabilities/` | Tauri permission files: `default.json` gives the main window the core, event, window and dialog permissions. |
| `icons/` | App icons in the sizes and formats the bundles need, and the file type icons in `filetypes/`. |
| `installer/` | The Windows setup's own steps (`installer-hooks.nsh`) and its choice between just me and everyone (`install-mode.nsh`), its pictures, and the files of the Linux package in `linux/`. |
| `src/` | The Rust source of the shell and its commands. |
