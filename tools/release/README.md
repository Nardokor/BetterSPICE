# Release tools (`tools/release/`)

What makes sure a release changes every place that names the version or a figure that moves with a release.

| File | What it does |
|---|---|
| `version_sweep.py` | The release version sweep. `--from OLD --to NEW` (defaults: the release tag before NEW, and the workspace version) lists every whole-version mention of OLD in the tracked files, the packaging files (checked by field), the website source, the website tools, the chrome script and every `--site DIR`, plus figures from `facts.json` that changed. A mention not covered by `version-allow.txt` is printed as file:line and the text, and the exit code is 1. `--json` for tools, `--report` never fails, `--show-allowed` lists the explained ones, `--selftest` plants a stale version in a doc, a site page and a package file and checks each is caught, `--facts-update` stores the current figures, `--checklist X.Y.Z` writes the checklist for a release. |
| `version-allow.txt` | The explained mentions: file glob, regex and a reason per line, with `{V}` for the version being swept. Dated measurements, "from X" feature notes, source comments, release notes of older versions and test data are history. Anything that says what is current is not allowed. |
| `facts.json` | The figures that change with a release, per release: models, datasheet records and their split, corrected models, unverified models, examples. The sweep reads the old release's figures from here and the new ones from the catalog. |
| `site/` | The website's release tools: stage the version, date, sizes, model pages and online manual on a staging copy, and fill the download sizes and the update feed from the release folder. See `site/README.md`. |
| `tracker_check.py` | Release gate: refuses while a tracker item of the version is open. Every build script and `release.py publish` run it. |
| `lang_gate.py` | Release gate: refuses while a shipped language pack misses a text, has one that is nowhere in the app any more, or is made for another version, or en.json is stale. `update` gets the packs ready and lists the texts to translate, `merge` puts the translations in. Every build script, `release.py publish` and the web app deploy run it. |
| `test_lang_gate.py` | Tests of `lang_gate.py`. |
| `CHECKLIST.md` | The checklist for any release, with `<version>` and `<previous>` where the numbers go. `version_sweep.py --checklist` copies it to `projects/audit-tracker/RELEASE-<version>.md`. |
| `README-FIGURES.md` | Every figure of the root README that a release changes, with the command that gives it. |

The gates: `scripts/release/release.py publish` runs the sweep before it uploads, and `the design mockup live` runs it before it publishes the site. Both stop while it fails. `publish --dry-run` runs the same checks and uploads nothing. `--allow-stale-version "<reason>"` goes on and writes the reason to `.claude/version-sweep-override.log`. The tier file `tools/test/tiers.d/p18-version-sweep.json` runs the self test and the sweep in report mode in the prerelease tier.
