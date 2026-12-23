// Builds the WASM engine package if it is missing or older than the engine sources.
// Runs automatically before `npm run dev` / `npm run build` in ui/.
import { existsSync, statSync, readdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const pkg = join(root, 'ui', 'src', 'engine', 'wasm', 'pkg', 'bs_wasm_bg.wasm');
const newest = dir => readdirSync(dir, { withFileTypes: true }).reduce((m, e) => {
  const p = join(dir, e.name);
  return Math.max(m, e.isDirectory() ? newest(p) : statSync(p).mtimeMs);
}, 0);
const srcTime = Math.max(...['bs-engine', 'bs-wasm', 'bs-parts', 'bs-import', 'bs-cols', 'pxfm-fma'].map(c => join(root, 'crates', c, 'src')).filter(existsSync).map(newest),
  // the package carries the version (a Faust export names it) and the dependencies: a version step builds it again
  ...['Cargo.toml', 'Cargo.lock'].map(f => statSync(join(root, f)).mtimeMs));
if (existsSync(pkg) && statSync(pkg).mtimeMs >= srcTime) process.exit(0);
console.log('[ensure-wasm] building the WASM engine (crates/bs-engine changed or package missing)...');
const isWin = process.platform === 'win32';
const r = isWin
  ? spawnSync('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', join(root, 'scripts', 'build-wasm.ps1')], { stdio: 'inherit', cwd: root })
  : spawnSync('bash', [join(root, 'scripts', 'build-wasm.sh')], { stdio: 'inherit', cwd: root });
if (r.status !== 0) {
  const stale = existsSync(pkg);
  console.error(`[ensure-wasm] WASM build failed. ${stale ? 'The UI keeps the OLD engine package (older than the engine sources)' : 'There is no engine package: the UI falls back to the slower JS engine'}. Fix: run scripts/build-wasm.ps1 and read its error.`);
  // `npm run build` (the desktop release, `tauri build`) must not ship a stale or missing engine without anyone
  // noticing; `npm run dev` goes on so the UI can still be worked on. BSPICE_ALLOW_STALE_WASM=1 overrides.
  if (process.env.npm_lifecycle_event === 'prebuild' && process.env.BSPICE_ALLOW_STALE_WASM !== '1') {
    console.error('[ensure-wasm] stopping the build. Set BSPICE_ALLOW_STALE_WASM=1 to build with the current package anyway.');
    process.exit(1);
  }
}
