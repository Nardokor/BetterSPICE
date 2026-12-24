# BetterSPICE <version>: everything that must change at release

The generic list for every release. `python tools/release/version_sweep.py --checklist <version>` copies it to
`projects/audit-tracker/RELEASE-<version>.md` with the version and the previous release (<previous>) filled in. Tick a line
only when it is done and checked, not when it is planned. Where a line has a command, run it and read the answer.

Two rules before anything else. A version or a figure that changes with a release is never fixed from memory: the sweep
finds every place. And a page, banner or table that says "current" is wrong the day after a release, so it is fixed
in the release, not later.

## 0. Start: the sweep

- [ ] `python tools/release/version_sweep.py --from <previous> --to <version> --site <staging folder>`: read the whole list
- [ ] Every hit is fixed, moved into the right place, or (history only) added to `tools/release/version-allow.txt` with a reason
- [ ] Figures stored for this release: `version_sweep.py --facts-update --to <version>` once the catalog is frozen (facts.json)
- [ ] The verification figure is the counts of `verification/runs/<version>.txt`, in `docs/VERIFICATION.md` and in the README's result table (`release.py publish` refuses any other counts, or a figure with no run)
- [ ] The sweep is rerun at section 10 and must end PASS

## 1. Before the build

- [ ] Tracker: every item of <version> Done (`python tools/release/tracker_check.py <version>`; every build script and `release.py publish` refuse otherwise)
- [ ] Language packs: `python tools/release/lang_gate.py update <version>`, translate `target/lang-missing/*.json` (every pack), `lang_gate.py merge <id> <file>`, update again, commit; `lang_gate.py check <version>` passes (every build script, `release.py publish` and the web deploy refuse otherwise)
- [ ] Full weekly test run green: every failure triaged, real bugs fixed, the entries rerun
- [ ] Mutation gate: every planted engine bug caught (`python tools/test/mutation_gate.py`, about 70 min, alone on the PC)
- [ ] Readiness PDF for the owner (branded)
- [ ] Model library frozen and checked: datasheet-check.json hash noted, corrected models validate
- [ ] Catalog committed at the release commit
- [ ] Version <version> in every crate (Cargo.toml and Cargo.lock), src-tauri/tauri.conf.json, ui/package.json and
      ui/package-lock.json, nix/default.nix, the Arch package, the Debian control, the installer scripts, codemagic.yaml and the web app's version.json
- [ ] Windows installer pictures drawn for <version> before the bundle step: `python docs/readme/brand/make_brand.py --installer` (version from Cargo.toml, model count from facts.json), then LOOK at header.bmp, sidebar.bmp and model-sidebar.bmp in src-tauri/installer and commit them with installer-images.json
- [ ] THIRD-PARTY-NOTICES.md matches Cargo.lock and ui/package-lock.json (`python tools/gen_notices.py --check`)

## 1a. The release commit, in order

Rehearsed for 1.3.0 on 23 December. Each step needs the ones before it. The pictures and the manual need `ui/node_modules`.

1. Merge the branches, adopt the catalog records, then the gates: `python tools/test/run_tier.py quick`, `bspice validate examples`, `python tools/release/tracker_check.py <version>` in the main tree (the tracker is not in git, a worktree skips it).
2. `grep -rnE "TODO-LEAD|RELEASE-DAY" docs README.md ui/src tools/manual/content tools/release-email/releases/<version>`: fill in each, delete the marks.
3. The version: `Cargo.toml`, then `cargo update --workspace --offline` (Cargo.lock), `src-tauri/tauri.conf.json`, `ui/package.json`, the first two places in `ui/package-lock.json` (a later hit is a dependency), `nix/default.nix` line 11.
4. `python -u tools/release/version_sweep.py --facts-update --to <version>`, once catalog and examples are final.
5. `docs/readme/brand/make_brand.py`: the figures in `BADGES` (status, signals, models, examples). Run it, then run it with `--installer`. Look at the pictures.
6. `cargo build --release -p bs-cli`, then `bspice verify verification/circuits`. Its counts go to `verification/runs/<version>.txt` (copy the head of the last one), `docs/VERIFICATION.md` line 12 and the README result table. `python scripts/release/test_release_verification.py` stays green.
7. README.md: the figures of `tools/release/README-FIGURES.md`, version paragraph, What's new, and the `alt` text of the status and examples badges at the top.
8. Language packs, after the last text change: `lang_gate.py update`, translate, `merge`, `update`, `check` (section 1).
9. Pictures: `node tools/manual/capture.mjs --url <preview> --only=<scene>`. Then DATE in `tools/manual/content/index.mjs`, `node tools/manual/build.mjs`, `node --test ui/tests/guide-fresh.test.mjs`.
10. `python -u tools/release/version_sweep.py --from <previous> --to <version>`: only the README Install tables may be left. Commit. This is the commit the packages are built from.
11. After the builds: README Install tables (names, sizes, checksums), commit, sweep again: PASS. Publish needs this one.

## 2. App contents

- [ ] What's new: the <version> entry first, shown after an update from <previous>
- [ ] Every new feature of the release is in the app, the guide and the manual, with its screen text through the voice lint
- [ ] The tags and counts the app shows (verified, unverified, corrected) read from the catalog, not typed
- [ ] The release notes list <version> changes only (docs/release/<version>-notes.txt, copied to the release work folder)
- [ ] No @name in the notes outside backticks (GitHub would notify that user)
- [ ] Examples count and model count in the app texts equal facts.json

## 3. Manual, guide and README

- [ ] PDF manual rebuilt for <version> (tools/manual, DATE in content/index.mjs), pictures retaken from the release build
- [ ] The manual's table captions and rows name <version> where they show today's figures; older figures stay dated
- [ ] In-app guide rebuilt (ui/public/guide)
- [ ] docs/USER_GUIDE.md, DEVICES.md, DEVICES_EXT.md, VERIFICATION.md, MODELS.md, PRIVACY.md, COMPATIBILITY.md and ARCHITECTURE.md: figures and "current" statements
- [ ] README.md: status badge, version paragraph, What's new entry, the model, datasheet and example numbers, the badges in docs/readme/brand and the banner SVG
- [ ] README.md Install section: <version> file names, sizes, checksums, the patch table, "every system on <version>"
- [ ] Codebase READMEs name every file (voice-lint check: `node --test ui/tests/voice-lint.test.mjs`)

## 4. Builds and packages

- [ ] Windows: Setup, Full Setup, Model Library Setup
- [ ] Debian and Ubuntu: deb, Full deb, library deb
- [ ] Any Linux: AppImage, Full AppImage
- [ ] Arch: the app package and the models package, pkgver set
- [ ] macOS: pkg and dmg on Codemagic; the bundled ngspice runs; the update path works
- [ ] NixOS: flake and prebuilt closure, or the site and README say which version NixOS is on
- [ ] Model zip
- [ ] Patches from <previous> (and the other supported older versions) on Windows, Debian, Arch and Mac, signed
- [ ] Every package installs and runs on a clean system
- [ ] A fresh Full install opens as <version> with the shipped library and is not offered an update
- [ ] A <previous> copy is offered <version> and updates
- [ ] SHA256SUMS.txt for every file
- [ ] Installer folder: installers/<version>/<platform> (organize_installers.py)

## 5. GitHub

- [ ] Release commit pushed through the public mirror (public_push.sh, never main to origin directly)
- [ ] `python scripts/release/release.py publish ...` runs the sweep first; it must pass (an override needs `--allow-stale-version "<reason>"` and is logged)
- [ ] GitHub release betterspice-v<version> with every file, the notes and the checksums (`release.py add` merges with the package list)
- [ ] The release email goes out once
- [ ] Repo description and topics still right

## 6. Website

- [ ] Voice check: `node tools/voice/check.mjs website` gives 0 hits (with `BS_SITE_SRC` set to a staging copy; deploy.sh check and live run it too)
- [ ] After the live deploy from a staging copy, the staging copy goes back into the site source, so the source matches what is live
- [ ] Release banner "BetterSPICE <version> is out" on every page, through the chrome script (sync_chrome.py), and the version badge in the nav
- [ ] Footer, home note with the release date, JSON-LD softwareVersion on every page that has it
- [ ] Home page "What's new in <version>", features page, comparison and article pages: tool version and dated facts
- [ ] Model, datasheet and example counts everywhere, including the badge SVGs (assets/brand)
- [ ] Download cards: real file names, sizes and checksums; no placeholder left (TBD, DATE)
- [ ] "Already installed?" patch links and sizes
- [ ] Tutorials and articles: the tool version in the structured data; dated measurements stay dated
- [ ] Calculator pages rebuilt from the <version> source ("built from the BetterSPICE <version> source")
- [ ] Online manual synced from the new PDF: sidebar title, the search index version, the web PDF under its size limit
- [ ] Banner images: og images, social previews, launch-post pictures, e-mail header: any that show a version or a count are redrawn (images cannot be grepped, so open each one)
- [ ] Update feed (/update/latest.json and its signature) points <previous> at <version>
- [ ] llms.txt, sitemap and the staged screenshots folder (removed before deploy)
- [ ] `deploy.sh check`, then `deploy.sh live` (it runs the sweep first and refuses while it fails)
- [ ] The live site reloaded with a warm cache, matching the mockup; every download link resolves

## 7. Web app

- [ ] Redeployed from the release commit with a fresh WASM (`release.py web`)
- [ ] Opens as <version>, Simulate runs, share links open

## 8. Report Worker

- [ ] Migrations applied on the remote database, if the release has new ones
- [ ] Worker deployed, the receiver restarted, a test report arrives with its pictures

## 9. After the release

- [ ] Tell the catalog session that the package is built, so it can go on
- [ ] Tracker items closed with proof; the release closed
- [ ] Memory and state notes updated; per-agent build folders deleted
- [ ] Anything not blocking is written down with its owner

## 10. End: the sweep again

- [ ] `python tools/release/version_sweep.py --from <previous> --to <version> --site <the folder that was deployed>`: PASS
- [ ] Any `--allow-stale-version` used is listed with its reason in `.claude/version-sweep-override.log` and was agreed
- [ ] The next release starts with `version_sweep.py --checklist <next>`
