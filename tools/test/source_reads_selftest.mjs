#!/usr/bin/env node
// Self test of the source-reading test lint (tools/test/source_reads_lint.mjs, item N2).
//
// Builds a small tree in a temporary folder with planted source reads (direct, aliased, through a helper, through a
// loop, through a directory walk, a Rust read and a Rust include_str!), data/fixture reads, a comment that only
// mentions a source path, and allow-listed reads.  Runs the real lint command against it and asserts:
//   - every planted source read fails, with the target and the rule (no silent miss);
//   - data, fixture, example, JSON, CSS, Markdown and WASM reads fail nothing (no false positives);
//   - allow-listed tests pass; a stale allow-list entry fails; an allow-list entry that does not cover the target fails.
//
//   node tools/test/source_reads_selftest.mjs
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const LINT = path.join(HERE, 'source_reads_lint.mjs');

function write(root, rel, text) {
  const p = path.join(root, rel);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, text);
}

function makeTree(root) {
  // Product source (the lint's targets): .ts and .tsx under ui/src, .rs under src-tauri and crates.
  write(root, 'ui/src/app.ts', 'export const app = 1;\n');
  write(root, 'ui/src/App.tsx', 'export const App = () => null;\n');
  write(root, 'ui/src/shell/Updates.tsx', 'export const Updates = () => null;\n');
  write(root, 'ui/src/state/ui.ts', "export const THEMES = [{ id: 'dark', label: 'Dark', base: 'dark' }];\n");
  write(root, 'src-tauri/src/lib.rs', 'pub fn ping() {}\n');
  write(root, 'crates/foo/src/lib.rs', 'pub fn add(a: i32, b: i32) -> i32 { a + b }\n');
  // Data, fixtures, examples, docs, styles, JSON and the generated WASM package: never source reads.
  write(root, 'ui/tests/fixtures/in.ts', 'export const fixture = 1;\n');
  write(root, 'ui/tests/fixtures/data.json', '{"ok":true}\n');
  write(root, 'examples/foo.ts', 'export const example = 1;\n');
  write(root, 'ui/src/styles/tokens.css', ':root { --x: 1; }\n');
  write(root, 'ui/src/panels/library/placement.json', '{"rows":[]}\n');
  write(root, 'ui/src/engine/wasm/pkg/bs_wasm_bg.wasm', 'not-a-real-wasm');
  write(root, 'ui/public/catalog.json', '{"models":[]}\n');
  write(root, 'Cargo.toml', '[workspace]\nversion = "0.0.1"\n');
  write(root, 'docs/GUIDE.md', '# guide\n');
  write(root, 'crates/foo/tests/fixtures/table.ts', 'export const t = 1;\n');
  write(root, 'tests/fixtures/values.json', '{"a":1}\n');

  // ---- planted source reads (each must FAIL)
  write(root, 'ui/tests/planted-direct.test.mjs',
    "import fs from 'node:fs';\nexport const text = fs.readFileSync(new URL('../src/app.ts', import.meta.url), 'utf8');\n");
  write(root, 'ui/tests/planted-alias.test.mjs',
    "import { readFileSync as slurp } from 'node:fs';\nexport const text = slurp(new URL('../src/app.ts', import.meta.url), 'utf8');\n");
  write(root, 'ui/tests/planted-tsx.test.mjs',
    "import { readFileSync } from 'node:fs';\nexport const text = readFileSync(new URL('../src/App.tsx', import.meta.url), 'utf8');\n");
  write(root, 'ui/tests/planted-helper.test.mjs',
    "import fs from 'node:fs';\nconst src = f => fs.readFileSync(new URL('../src/' + f, import.meta.url), 'utf8');\nexport const text = src('shell/Updates.tsx');\n");
  write(root, 'ui/tests/planted-loop.test.mjs',
    "import fs from 'node:fs';\nconst files = ['../src/app.ts', '../src/App.tsx'];\nfor (const f of files) fs.readFileSync(new URL(f, import.meta.url), 'utf8');\n");
  write(root, 'ui/tests/planted-walk.test.mjs',
    "import fs from 'node:fs';\nimport path from 'node:path';\nimport { fileURLToPath } from 'node:url';\n" +
    "const here = path.dirname(fileURLToPath(import.meta.url));\nconst SRC = path.join(here, '..', 'src');\n" +
    "(function walk(d) {\n  for (const e of fs.readdirSync(d, { withFileTypes: true })) {\n    const p = path.join(d, e.name);\n" +
    "    if (e.isDirectory()) walk(p);\n    else if (/\\.(tsx?|json)$/.test(e.name)) fs.readFileSync(p, 'utf8');\n  }\n})(SRC);\n");
  write(root, 'ui/tests/planted-rust.test.mjs',
    "import fs from 'node:fs';\nexport const text = fs.readFileSync(new URL('../../src-tauri/src/lib.rs', import.meta.url), 'utf8');\n");
  write(root, 'ui/tests/planted-via.test.mjs', "import './helper-reads-source.mjs';\n");
  write(root, 'ui/tests/helper-reads-source.mjs',
    "import fs from 'node:fs';\nexport const text = fs.readFileSync(new URL('../src/app.ts', import.meta.url), 'utf8');\n");
  write(root, 'crates/foo/tests/planted.rs',
    "#[test]\nfn planted() {\n    let _ = std::fs::read_to_string(std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../../ui/src/app.ts\")).unwrap();\n}\n");
  write(root, 'crates/foo/tests/planted-include.rs',
    "#[test]\nfn planted() {\n    let _ = include_str!(\"../../../ui/src/App.tsx\");\n}\n");

  // ---- data/fixture reads and a comment that only mentions a source path (must PASS)
  write(root, 'ui/tests/data-only.test.mjs',
    "import fs from 'node:fs';\nimport path from 'node:path';\nimport { fileURLToPath } from 'node:url';\n" +
    "const here = path.dirname(fileURLToPath(import.meta.url));\nconst root = path.join(here, '..', '..');\n" +
    "for (const f of ['fixtures/in.ts', 'fixtures/data.json']) fs.readFileSync(path.join(here, f), 'utf8');\n" +
    "fs.readFileSync(path.join(root, 'examples', 'foo.ts'), 'utf8');\n" +
    "fs.readFileSync(path.join(root, 'ui', 'src', 'styles', 'tokens.css'), 'utf8');\n" +
    "fs.readFileSync(path.join(root, 'ui', 'src', 'panels', 'library', 'placement.json'), 'utf8');\n" +
    "fs.readFileSync(path.join(root, 'ui', 'src', 'engine', 'wasm', 'pkg', 'bs_wasm_bg.wasm'));\n" +
    "fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8');\n" +
    "fs.readFileSync(path.join(root, 'docs', 'GUIDE.md'), 'utf8');\n" +
    "fs.readFileSync(path.join(root, 'ui', 'public', 'catalog.json'), 'utf8');\n");
  write(root, 'ui/tests/comment-only.test.mjs',
    "// fs.readFileSync(new URL('../src/app.ts', import.meta.url), 'utf8');\n" +
    "export const note = 'ui/src/app.ts is not read here';\nexport const re = /ui\\/src\\/app\\.ts/;\n");
  write(root, 'crates/foo/tests/data.rs',
    "#[test]\nfn data() {\n    let a = include_str!(\"fixtures/table.ts\");\n" +
    "    let b = std::fs::read_to_string(std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../../examples/foo.ts\")).unwrap();\n" +
    "    let _ = (a, b);\n}\n");

  // ---- tests that stay when the planted files are removed and are allow-listed in the green run
  write(root, 'ui/tests/allowed.test.mjs',
    "import fs from 'node:fs';\nexport const text = fs.readFileSync(new URL('../src/app.ts', import.meta.url), 'utf8');\n");
  write(root, 'ui/tests/walk-ok.test.mjs',
    "import fs from 'node:fs';\nimport path from 'node:path';\nimport { fileURLToPath } from 'node:url';\n" +
    "const here = path.dirname(fileURLToPath(import.meta.url));\nconst SRC = path.join(here, '..', 'src');\n" +
    "(function walk(d) {\n  for (const e of fs.readdirSync(d, { withFileTypes: true })) {\n    const p = path.join(d, e.name);\n" +
    "    if (e.isDirectory()) walk(p);\n    else if (/\\.(tsx?|json)$/.test(e.name)) fs.readFileSync(p, 'utf8');\n  }\n})(SRC);\n");
  write(root, 'crates/foo/tests/allowed.rs',
    "#[test]\nfn allowed() {\n    let _ = std::fs::read_to_string(std::path::Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../../ui/src/app.ts\")).unwrap();\n}\n");
}

function runLint(root, allow, label) {
  const allowFile = path.join(root, `allow-${label}.json`);
  fs.writeFileSync(allowFile, JSON.stringify({ version: 1, allow }, null, 1));
  const r = spawnSync(process.execPath, [LINT, '--root', root, '--allowlist', allowFile], { encoding: 'utf8', timeout: 90000 });
  return { status: r.status, out: (r.stdout ?? '') + (r.stderr ?? ''), err: r.error };
}

let checks = 0;
const problems = [];
function expect(cond, msg, out) {
  checks++;
  if (!cond) problems.push({ msg, out: out ?? '' });
}

function removePlanted(root) {
  for (const rel of [
    'ui/tests/planted-direct.test.mjs', 'ui/tests/planted-alias.test.mjs', 'ui/tests/planted-tsx.test.mjs',
    'ui/tests/planted-helper.test.mjs', 'ui/tests/planted-loop.test.mjs', 'ui/tests/planted-walk.test.mjs',
    'ui/tests/planted-rust.test.mjs', 'ui/tests/planted-via.test.mjs', 'ui/tests/helper-reads-source.mjs',
    'crates/foo/tests/planted.rs', 'crates/foo/tests/planted-include.rs',
  ]) fs.rmSync(path.join(root, rel), { force: true });
}

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-source-reads-'));
try {
  makeTree(root);

  // A. Nothing allow-listed: every planted source read fails, every data read passes.
  const a = runLint(root, [], 'empty');
  expect(a.status === 1, 'A: empty allow list must exit 1', a.out);
  const planted = [
    ['ui/tests/planted-direct.test.mjs', 'ui/src/app.ts'],
    ['ui/tests/planted-alias.test.mjs', 'ui/src/app.ts'],
    ['ui/tests/planted-tsx.test.mjs', 'ui/src/App.tsx'],
    ['ui/tests/planted-helper.test.mjs', 'ui/src/shell/Updates.tsx'],
    ['ui/tests/planted-loop.test.mjs', 'ui/src/app.ts'],
    ['ui/tests/planted-walk.test.mjs', 'ui/src/'],
    ['ui/tests/planted-rust.test.mjs', 'src-tauri/src/lib.rs'],
    ['ui/tests/planted-via.test.mjs', 'via:ui/tests/helper-reads-source.mjs'],
    ['crates/foo/tests/planted.rs', 'ui/src/app.ts'],
    ['crates/foo/tests/planted-include.rs', 'ui/src/App.tsx'],
  ];
  for (const [file, target] of planted) {
    expect(a.out.includes(`FAIL ${file}:`) && a.out.includes(`reads ${target}`), `A: ${file} must fail for ${target}`, a.out);
  }
  expect(a.out.includes('FAIL ui/tests/helper-reads-source.mjs:'), 'A: helper module that reads source must fail too', a.out);
  for (const clean of ['ui/tests/data-only.test.mjs', 'ui/tests/comment-only.test.mjs', 'crates/foo/tests/data.rs']) {
    expect(!a.out.includes(clean), `A: ${clean} reads only data and must not be flagged`, a.out);
  }

  // B. Remove the planted readers; allow-list the three remaining readers: green.
  removePlanted(root);
  const allow = [
    { test: 'ui/tests/allowed.test.mjs', kind: 'keep', why: 'self-test fixture', targets: ['ui/src/app.ts'] },
    { test: 'ui/tests/walk-ok.test.mjs', kind: 'scan', why: 'self-test fixture', targets: ['ui/src/'] },
    { test: 'crates/foo/tests/allowed.rs', kind: 'keep', why: 'self-test fixture', targets: ['ui/src/app.ts'] },
  ];
  const b = runLint(root, allow, 'ok');
  expect(b.status === 0, 'B: allow-listed reads must exit 0', b.out);
  expect(b.out.includes('source-read lint: OK'), 'B: summary must say OK', b.out);
  for (const file of ['ui/tests/allowed.test.mjs', 'ui/tests/walk-ok.test.mjs', 'crates/foo/tests/allowed.rs']) {
    expect(b.out.includes(`ok   ${file}:`), `B: ${file} must pass as allow-listed`, b.out);
  }
  expect(/ok\s+ui\/tests\/walk-ok\.test\.mjs:\d+\s+reads ui\/src\//.test(b.out), 'B: the directory-walk read of ui/src must be allow-listed', b.out);
  for (const clean of ['ui/tests/data-only.test.mjs', 'ui/tests/comment-only.test.mjs', 'crates/foo/tests/data.rs']) {
    expect(!b.out.includes(clean), `B: ${clean} must still not be flagged`, b.out);
  }

  // C. A stale allow-list entry fails.
  const c = runLint(root, [...allow, { test: 'ui/tests/stale.test.mjs', kind: 'scan', why: 'self-test fixture', targets: ['ui/src/app.ts'] }], 'stale');
  expect(c.status === 1 && c.out.includes('FAIL allow list: ui/tests/stale.test.mjs reads no source file any more'), 'C: a stale allow-list entry must fail', c.out);

  // D. An allow-list entry that names the wrong target does not cover the read.
  const d = runLint(root, [
    { test: 'ui/tests/allowed.test.mjs', kind: 'keep', why: 'self-test fixture', targets: ['ui/src/App.tsx'] },
    allow[1], allow[2],
  ], 'wrong');
  expect(d.status === 1 && d.out.includes('FAIL ui/tests/allowed.test.mjs:') && d.out.includes('allow-listed for ui/src/App.tsx'), 'D: an uncovered target must fail', d.out);

  // E. --list prints the allow list; the generated fixtures still pass a second green run.
  const eFile = path.join(root, 'allow-list.json');
  fs.writeFileSync(eFile, JSON.stringify({ version: 1, allow }, null, 1));
  const e = spawnSync(process.execPath, [LINT, '--root', root, '--allowlist', eFile, '--list'], { encoding: 'utf8', timeout: 90000 });
  expect(e.status === 0 && (e.stdout ?? '').includes('3 allow-list entries'), 'E: --list must print the entries', (e.stdout ?? '') + (e.stderr ?? ''));
} finally {
  try { fs.rmSync(root, { recursive: true, force: true }); } catch { /* temp folder left behind */ }
}

if (problems.length) {
  for (const p of problems) {
    console.error(`FAIL ${p.msg}`);
    if (p.out) console.error(p.out.split('\n').slice(0, 40).map(l => '  | ' + l).join('\n'));
  }
  console.error(`source-reads selftest: FAIL (${problems.length} of ${checks} checks)`);
  process.exit(1);
}
console.log(`source-reads selftest: OK (${checks} checks)`);
