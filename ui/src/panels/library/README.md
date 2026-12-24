# Parts library panel (`ui/src/panels/library/`)

The left library panel. `Library.tsx` has search, vendor chips, the taxonomy tree (families and sub-groups with symbol tiles and vendor models), and virtualized flat results (`VirtualList.tsx`). `catalog.ts` loads the model catalog from the shards in `ui/public/catalog/` (`categories.json`, then `models-<kind>[-n].json`), and `taxonomy.ts`, `categories.ts`, `groups.ts` and `kindsplit.ts` decide where each part is listed. Placement is in `place.ts` (click, keyboard, drag). Models carry stored extras that the library loads lazily: live-view fits (`fits.ts`), equivalents of vendor subcircuits (`equivs.ts`, `watchEquivs.ts`), key figures (`keyfigures.ts`, `figureStore.ts`) and datasheet check results (`dsCheckStore.ts`, `datasheetMismatch.ts`). `shell/App.tsx` mounts `Library` and calls `watchModelNotices` and `watchEquivs`. Tests: the `ui/tests` files named for the pure modules, for example `aliases.test.mjs` and `keyfigures.test.mjs`, run with `node --test`.

## Files

| File | What it does |
|---|---|
| `DatasheetCheck.tsx` | The "Checked against datasheet" mark and its details. |
| `generic.ts` | Which models and parts run on our generic model, with the stored error. |
| `kinds.ts` | The catalog kinds and the device type each one places. |
| `GenericTag.tsx` | The Generic tag of a list row and of the part panel. |
| `DatasheetNote.tsx` | The plain-language note for a model that differs from its own vendor's datasheet. |
| `KeyFiguresView.tsx` | The Key figures of a vendor model, each with its unit and source. |
| `Library.tsx` | The library panel: search, chips, taxonomy tree, virtualized results, placing. |
| `MyParts.tsx` | The My parts family: parts and symbols the user or an agent saved. |
| `VirtualList.tsx` | Virtualized list for tens of thousands of rows. |
| `aliases.ts` | Old catalog ids mapped to the id that now stands for the same part. |
| `catalog.ts` | The model catalog: loading, search folding and normalising (`models`, `foldSearch`). |
| `categories.ts` | Library categories and symbol variants. |
| `datasheet-figures.json` | Datasheet figures for the Key figures section, keyed by part number. |
| `datasheet-mismatch.json` | Where a vendor model differs from the same vendor's datasheet. |
| `datasheetMismatch.ts` | Reads that mismatch data for a model. |
| `dsCheckStore.ts` | Stored results of the datasheet check for catalog models. |
| `equivs.ts` | Live-view equivalents of vendor subcircuits, loaded per catalog kind. |
| `neededPins.ts` | The pins a vendor part's symbol must not leave out, and Simulate's message that names them |
| `figureStore.ts` | Stored bench results the Key figures read at run time. |
| `fits.ts` | Live-view parameters fitted or mapped per catalog model. |
| `groups.ts` | Vendor models per library sub-group: each model belongs to one group. |
| `key-figures.json` | Which key figures each catalog kind has. Also read by `crates/bs-models`. |
| `keyfigures.ts` | Key figures of a vendor model: values, units and what they mean. |
| `kindsplit.ts` | Part-number rules that split one catalog kind over several library groups. |
| `library.css` | Styles of the library panel. |
| `modelNotices.ts` | Notices for the open sheet: retired models, models with no live-view fit. |
| `noticeText.ts` | The wording of those notices. |
| `palette.ts` | Library entries offered in the command palette (`searchPaletteExtras`). |
| `partname.ts` | Finds vendor models from a plain part number. Same rules as `crates/bs-models/src/partname.rs`. |
| `pinclean.ts` | Cleans pin names of catalog subcircuits that carry a comment on the `.subckt` line. |
| `origin.ts` | Names where a catalog entry's model file comes from. A dsfix or audit file reads "corrected from datasheet". |
| `pinroles.ts` | Maps a catalog entry's pin names onto a BetterSPICE device's pins. The generic IC box pinout (resistor networks: partners left and right, the shared node at the bottom). |
| `place.ts` | Placing from the library by click, keyboard or drag, the Recent list and value-aware search. |
| `placement.json` | Placement data shared with `crates/bs-cli/src/placement.rs`. |
| `symbols.tsx` | Library symbol drawings in a 46 by 32 view box. |
| `taxkeys.ts` | Place hotkeys suggested by the taxonomy, registered when the key is free. |
| `taxonomy.ts` | The library taxonomy from `ui/public/catalog/taxonomy.json`, with the built-in categories as fallback. |
| `watchEquivs.ts` | Attaches the catalog's live-view equivalent to vendor subcircuit parts that carry none. |
