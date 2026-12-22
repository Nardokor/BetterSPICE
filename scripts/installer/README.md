# Installer helpers (`scripts/installer/`)

Helpers for the setups and packages that are not made by Tauri alone. The model library is packed once (`pack-model-library.py`) and then unpacked by a Windows setup (`model-library.nsi`, built by `build-model-setup.sh`, which calls `bs-unzip` from `crates/bs-unzip`) or by the Linux script (`install-model-library.sh`). `build-ngspice-linux.sh` and `build-ngspice-macos.sh` build the ngspice 47 shared library for those packages. `assemble-guide.py` and `write-checksums.py` finish an installer folder. The release chain in `scripts/release/` calls these. See [RELEASING.md](../../docs/RELEASING.md).

## Files

| File | What it does |
|---|---|
| `assemble-guide.py` | Builds the install guide as one HTML file with images embedded, from `guide/README.html`, filling in version markers, the folder tree, screenshots and test table. |
| `build-model-setup.sh` | Builds the Windows model library setup around the model zip, using the NSIS that Tauri downloads and `bs-unzip.exe`. |
| `build-ngspice-linux.sh` | Builds ngspice 47 as a shared library for the Linux packages and lays it out like `vendor/ngspice/bin`. |
| `build-ngspice-macos.sh` | The same for the Mac app, as `libngspice.dylib`, without OpenMP. |
| `mac-sign.mjs` | Signs the Mac bundle's ngspice libraries and code models with the app's identity, innermost first. `prepare-bundle.mjs` runs it before Tauri signs the app. |
| `mac-sign.test.mjs` | Node test of the signing plan and the Mac signing config (`node --test`, tier entry `mac-sign-plan`). |
| `dedupe-zip.py` | Drops duplicate names from a zip's central directory in place, keeping the first copy of each. |
| `install-model-library.sh` | Unpacks the model library zip for one user or, with `--system`, for everyone on Linux. Option `--uninstall`. |
| `model-library.nsi` | The NSIS script of the Windows model library setup: unpacks into the install folder's `models`, for you or for everyone, wherever BetterSPICE is. |
| `pack-model-library.py` | Packs the vendor model files the catalog points at into one zip with `catalog/`, `library/` and `sources/`. |
| `run-betterspice-nixos.sh` | Runs the Full AppImage on NixOS through `appimage-run` with the DMA-BUF renderer off. |
| `write-checksums.py` | Writes `VERSION.txt` and `CHECKSUMS.txt` (SHA-256 of every file) at the top of an installer folder. |

## Folders

| Folder | What it holds |
|---|---|
| `arch/` | The Arch Linux `PKGBUILD` and its README. |
| `guide/` | The install guide template, `README.html`. |
| `qa/` | NSIS test scripts that run single steps of the Windows setup (model unpack, server check, offline search, who it is for) on their own. |
