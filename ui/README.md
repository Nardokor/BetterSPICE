# UI app (`ui/`)

This is the BetterSPICE user interface: a Preact and TypeScript app built with Vite. One source tree gives four builds. The desktop app loads the main build (`dist/`) inside Tauri (`src-tauri/`). The plain browser build runs the same page against the WASM engine. The hosted web app is the main build with the web catalog (`vite-web.ts`, written to `dist-web/`): our generic model data for every source, never vendor model text. The viewer (`viewer.html`, `src/viewer/`) is a small read-only page for share links, built to `dist-viewer/` and also as one single HTML file. The engine runs as WebAssembly built from `crates/bs-wasm` (`src/engine/wasm/pkg/`), with a TypeScript fallback engine in `src/engine/js`. The code is described in [src/README.md](src/README.md). The machine and toolchain setup for building is in [GETTING_STARTED.md](../docs/GETTING_STARTED.md), the design in [ARCHITECTURE.md](../docs/ARCHITECTURE.md) and the release builds in [RELEASING.md](../docs/RELEASING.md).

Commands, from this folder (`npm install` first):

    npm run dev            # Vite dev server on http://localhost:5173 (port fixed)
    npm run typecheck      # tsc --noEmit
    npm run build          # typecheck, viewer build, single-file viewer, then the main build into dist/
    npm run build:viewer   # the viewer into dist-viewer/ and the single file
    npm run build:web      # the hosted web app into dist-web/
    npm run preview        # serve dist/ on port 4173
    npm run tauri dev      # the desktop app around the dev server

The `predev`, `prebuild` and `prebuild:*` scripts run `scripts/ensure-wasm.mjs`, which rebuilds the WASM package when an engine source is newer. Tests are in `tests/` (`node --test tests/<name>.test.mjs`) and the larger runs are started by `tools/test/ui_tests.py`. `vite.config.ts` selects the build by `--mode`: no mode is the main build, `viewer` and `single` are the viewer builds, and `web` is the hosted app.

## Files

| File | What it does |
|---|---|
| `.env.web` | Sets `VITE_BS_WEB=1` for the hosted web build mode. |
| `index.html` | The main page: startup splash, the `#app` root and the entry script `src/main.tsx`. |
| `package-lock.json` | The locked npm dependency tree. |
| `package.json` | The package manifest: scripts (`dev`, `build`, `build:web`, `build:viewer`, `typecheck`, `tauri`) and dependencies (Preact, Preact signals, Tauri API, Vite, TypeScript, `puppeteer-core`). |
| `tsconfig.json` | TypeScript settings: ES2022, strict, Preact JSX, the `@/` alias for `src/`, includes `src` only. |
| `mcp-app.html` | The page of the MCP App view, with the entry script `src/viewer/mcp/main.tsx` (see `src/viewer/mcp/README.md`). |
| `viewer.html` | The page of the read-only viewer, with the circuit placeholder and the entry script `src/viewer/main.tsx`. |
| `vite-web.ts` | The Vite plugin of the hosted web build: builds the web catalog (every source's catalog rows and our generic model data, no vendor model text), drops vendor model text from the examples and writes the notices page. |
| `vite.config.ts` | The Vite configuration with one config per mode (main, viewer, single, web), including plugins that stub desktop-only modules in the viewer and inline the engine and fonts in the single file. |

## Folders

| Folder | What it holds |
|---|---|
| `public/` | Static files copied into the build: catalog, examples, guide, fonts, brand images, the browser host page and the favicon. |
| `src/` | The application source (see the README there). |
| `tests/` | The UI node tests and their fixtures. |
