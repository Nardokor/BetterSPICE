# App text inventory (`tools/text/`)

These scripts list every piece of text a user can see in the app. The list is the starting point for the full review and rewrite of app text in 1.2.0 (plan items T1 to T7).

| File | What it does |
|---|---|
| `inventory.mjs` | Reads `ui/src` as a syntax tree (Babel, TypeScript and JSX) and the Rust diagnostics (`Diag::error`, `warning`, `info`, `new`) and writes one row per string: id, file, line, surface (button, tooltip, toast, diag message...), the text and where it shows, with the one-word labels of label tables (`KIND_LABEL`, `TYPE_NAME`). Output goes to `inventory.csv` and `inventory.json` in the folder given with `--out`. Tests, dev-only blocks, `console` calls and vendor model text are left out. |
| `en-pack.mjs` | Writes the English language pack `ui/public/lang/en.json` from the inventory: every text the app shows, keyed by itself (not the symbol docs, the dev page, the agent bridge's answers or formulas) and the part category names from `catalog/taxonomy.json`, and `where.json` (each text's file, place and line). The app counts each pack against it, and a translator copies it. `--check` lists the app texts it lacks (a test runs it, so a new text fails until en.json is written again). |
| `pack-check.mjs` | Checks a language pack against `en.json`: `node tools/text/pack-check.mjs <pack.json>` prints its coverage and how many texts are missing, extra or have wrong fills. `--list missing`, `--list extra` or `--list fills` prints those texts, `--json` all of it. `--app` counts an extra text that the app's source or data still holds as `kept`, not extra. Exit 1 on a wrong fill. |
| `still-shown.mjs` | Finds which texts of a pack are still in the app although `en.json` lacks them (example titles, report headings, brand names, tooltips with their key). The language gate keeps those translations and drops only the texts that are gone. |
| `test-plant.mjs` | Plants one string of each surface type in a temporary copy and checks that the inventory finds every one and that the left-out places stay out. |
| `inventory-summary.md` | The counts per area and surface and the 30 longest strings from the last run. |
