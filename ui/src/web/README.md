# Hosted web app features (`ui/src/web/`)

Code for the hosted web app, the browser build made with `npm run build:web` in `ui/`. `mode.ts` has the switch `IS_WEB_APP` (set by `VITE_BS_WEB=1`). `main.tsx` starts `updateNotice.ts`, `openLink.ts`, `files.ts` and `userModelsStart.ts` only when it is on, so the desktop build never loads them. The folder covers file handles and the File System Access API (`files.ts`, `handleStore.ts`, `tabHandles.ts`, `support.ts`), share links (`openLink.ts`, `shortLink.ts`, `myLinks.ts`), the version check (`updateNotice.ts`, `versionCheck.ts`) and "My models", the user's own SPICE model files kept in this browser (`userModels*.ts`, `UserModelsUi.tsx`, `modelParse.ts`, `vendorModels.ts`). `claude/` is the Connect Claude pairing. Tests are the `ui/tests/web-*` files, run with `node --test ui/tests/<name>.test.mjs`.

## Files

| File | What it does |
|---|---|
| `UserModelsUi.tsx` | The "My models" section of the library panel. |
| `files.ts` | Open, Save and Save As with file handles in browsers that have the File System Access API. |
| `handleStore.ts` | Stores the file handles of opened and saved files, newest first, for the recent list. |
| `mode.ts` | `IS_WEB_APP`: true only in the build made with `build:web`. |
| `modelParse.ts` | Reads a SPICE model file for its `.SUBCKT` and `.MODEL` names, parameters and encryption. |
| `myLinks.ts` | The short links this browser made, with their delete keys, kept in `localStorage`. |
| `openLink.ts` | Opens a short or long share link in the full editor in a new tab. |
| `shortLink.ts` | Makes short share links through the worker (`POST /api/s`) and reads them back. |
| `support.ts` | What the web app can do with files in this browser, with no imports beyond `mode.ts`. |
| `tabHandles.ts` | Which open tab is bound to which file handle. |
| `updateNotice.ts` | Tells an open tab when a newer build is published or a file of its build is gone. |
| `userModelCards.ts` | Turns a "My models" entry into a part on the sheet and says what the web app can support. |
| `userModels.css` | Styles of "My models". |
| `userModels.ts` | Stores the user's model files in this browser (IndexedDB), nothing uploaded. |
| `userModelsStart.ts` | Start-up of "My models": reads stored files, checks model folders, adds menu commands. |
| `ownGeneric.ts` | Whether a part carries our own generic model data. The web build and the page share it. |
| `vendorModels.ts` | Handles a circuit that names a model the web catalog does not ship, or an encrypted model with no live generic stand-in (desktop only). |
| `versionCheck.ts` | Plain functions for the update check: the deployed `version.json`, and `isLoadFailure`, which tells a file that did not load from an error of the code. |

## Folders

| Folder | What it holds |
|---|---|
| `claude/` | Connect Claude: pairing this tab with Claude. |
