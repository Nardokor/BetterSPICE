#!/usr/bin/env node
// Source-reading test lint (item N2): no new test may read a TypeScript or Rust source file as text.
//
// Scope: tests in ui/tests (ui/tests/**/*.mjs, *.js, *.cjs) and the crates' integration tests
// (crates/*/tests/**/*.rs), plus the local JavaScript helpers those tests import (a test that calls
// tools/voice/texts.mjs to read source counts as reading it).  A read of a .ts, .tsx, .mts, .cts or .rs product
// source file (ui/src, ui/vite*.ts, src-tauri/src, crates/*/src, crates/*/build.rs, fuzz/, tools/) fails the lint
// unless the test file is on the allow list (tools/test/source_reads_allowlist.json).  Data and fixture reads are
// not source reads: .json/.css/.html/.md/.bsc/.lib/.asy/.wasm files, files under fixtures/ and data/ or under a
// tests/ or examples/ folder, and measured or generated output (ui/dist, target) never fail.
//
// The scan is static: it reads the test files, not the product.  It knows the direct file reads (readFileSync,
// readFile, createReadStream, openSync/open, readdirSync/readdir in JavaScript; read_to_string, read, File::open,
// read_dir, include_str!/include_bytes! in Rust), local helper functions that wrap a read, literal arrays in a
// loop or .map, and directory walks over a source folder.  It does not follow a path computed at run time from a
// non-literal argument; the self test (tools/test/source_reads_selftest.mjs) pins the cases it must catch and the
// data reads it must not.
//
//   node tools/test/source_reads_lint.mjs             scan the repository; exit 0 when every read is allow-listed
//   node tools/test/source_reads_lint.mjs --verbose   also print the allow list entry that covers each read
//   node tools/test/source_reads_lint.mjs --list      print the allow list without scanning
//
// The allow list is path + reason per test file (the 8 deliberate policy scans, the docs-consistency scans, the
// cross-language template/data readers and the source reads kept by item 3.7 for components or cross-language
// text).  A new read target in an allow-listed test fails; a stale allow-list entry fails; a read in any other
// test fails.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const DEFAULT_ROOT = path.resolve(HERE, '..', '..');
export const DEFAULT_ALLOWLIST = path.join(HERE, 'source_reads_allowlist.json');

// ---------------------------------------------------------------- paths and source classification
const toPosix = p => p.replace(/\\/g, '/');
const SOURCE_EXT = /\.(?:ts|tsx|mts|cts|rs)$/;
const JS_EXT = /\.(?:mjs|js|cjs)$/;
const SOURCE_ROOTS = ['ui/', 'crates/', 'src-tauri/', 'fuzz/', 'tools/'];
// A source file or folder never lies in one of these data, test, documentation or build folders.  Folders such
// as ui/src/panels/library and ui/src/panels/examples ARE source: the top-level library/, examples/ and parts/
// trees are data, not any folder with that name.
const TOP_DATA = new Set(['library', 'examples', 'parts', 'verification', 'docs', 'proposals', 'vendor']);
const ANY_DATA = new Set(['tests', 'fixtures', 'data', 'node_modules', 'target', 'dist', 'dist-web', 'public']);

function relOf(root, abs) {
  const r = path.relative(root, abs);
  if (!r) return '.';
  if (r.startsWith('..') || path.isAbsolute(r)) return null;
  return toPosix(r);
}

function sourceSegments(rel) {
  const segs = rel.split('/');
  if (TOP_DATA.has(segs[0])) return null;
  if (segs.some(s => ANY_DATA.has(s))) return null;
  if (rel === 'ui/src/engine/wasm/pkg' || rel.startsWith('ui/src/engine/wasm/pkg/')) return null;
  return segs;
}

function isSourcePath(rel) {
  if (!rel || rel === '.' || rel.startsWith('..') || !SOURCE_EXT.test(rel)) return false;
  if (!sourceSegments(rel)) return false;
  return SOURCE_ROOTS.some(r => rel.startsWith(r));
}

function isSourceDir(rel) {
  if (rel === '.') return true;
  if (!rel || rel.startsWith('..')) return false;
  if (!sourceSegments(rel)) return false;
  return SOURCE_ROOTS.some(r => rel === r.slice(0, -1) || rel.startsWith(r) || r.startsWith(rel + '/'));
}

const dirSourceCache = new Map();
function dirHasSource(root, rel) {
  if (rel === '.') return true;
  if (!isSourceDir(rel)) return false;
  const key = root + '|' + rel;
  if (dirSourceCache.has(key)) return dirSourceCache.get(key);
  const abs = path.join(root, rel);
  let found = false;
  const stack = [abs];
  let files = 0;
  while (stack.length && !found && files < 20000) {
    const d = stack.pop();
    let entries;
    try { entries = fs.readdirSync(d, { withFileTypes: true }); } catch { continue; }
    for (const e of entries) {
      if (['node_modules', 'target', '.git', 'dist', 'dist-web'].includes(e.name)) continue;
      const p = path.join(d, e.name);
      const r = relOf(root, p);
      if (r === null) continue;
      if (e.isDirectory()) {
        if (isSourceDir(r)) stack.push(p);
      } else {
        files++;
        if (isSourcePath(r)) { found = true; break; }
      }
    }
  }
  dirSourceCache.set(key, found);
  return found;
}

// Resolve a path candidate from the file's folder: try the folder and each parent up to the repository root.
// Existing paths win; when nothing exists (a planted read of a missing file) this file's ancestor path that
// lands in a source folder is taken, the shortest first, which drops the nonsense ancestor resolutions.
function candidateRels(root, fileDir, candidate) {
  const out = [];
  const push = abs => {
    const r = relOf(root, abs);
    if (r !== null && r !== '.' && !out.includes(r)) out.push(r);
  };
  const cand = toPosix(String(candidate));
  if (path.isAbsolute(cand) || /^[A-Za-z]:\//.test(cand)) {
    push(path.resolve(cand));
    return out;
  }
  // A path that names a repo folder already ("ui/src/...", "crates/...") is tried from the repo root first.
  if (SOURCE_ROOTS.some(r => cand === r.slice(0, -1) || cand.startsWith(r))) push(path.resolve(root, cand));
  let dir = path.resolve(fileDir);
  for (;;) {
    push(path.resolve(dir, cand));
    if (path.resolve(dir) === path.resolve(root)) break;
    const up = path.dirname(dir);
    if (up === dir) break;
    dir = up;
  }
  return out;
}

function scoreCandidate(r) {
  const segs = r.split('/').length;
  const inTests = /(?:^|\/)tests(?:\/|$)/.test(r);
  return (inTests ? 1000 : 0) + segs;
}

function classifyRels(rels, root) {
  // If any ancestor resolution names a path that exists, only those count.  This stops a data read such as
  // "../../examples/foo.ts" from being re-read as a missing "crates/examples/foo.ts" under a source root.
  const existing = rels.filter(r => fs.existsSync(path.join(root, r)));
  const pool0 = existing.length ? existing : rels;
  const source = pool0.filter(r => isSourcePath(r) || (isSourceDir(r) && dirHasSource(root, r)));
  if (!source.length) return [];
  const withExist = source.filter(r => fs.existsSync(path.join(root, r)));
  const pool = withExist.length ? withExist : source;
  const min = Math.min(...pool.map(scoreCandidate));
  return pool.filter(r => scoreCandidate(r) === min);
}

function resolveLiteral(root, fileDir, literal) {
  return classifyRels(candidateRels(root, fileDir, literal), root);
}

// ---------------------------------------------------------------- comment stripping (keeps offsets and newlines)
function lineAt(text, index) {
  let n = 1;
  for (let i = 0; i < index && i < text.length; i++) if (text[i] === '\n') n++;
  return n;
}

function stripJsComments(src) {
  const out = src.split('');
  const blank = (a, b) => { for (let k = a; k < b && k < out.length; k++) if (out[k] !== '\n' && out[k] !== '\r') out[k] = ' '; };
  let i = 0;
  const n = src.length;
  let prevSig = '';
  let prevWord = '';
  const regexAfter = (ch, word) => !ch || '([{,;:=!&|?+-*%<>~^'.includes(ch)
    || ['return', 'typeof', 'void', 'delete', 'in', 'of', 'new', 'case', 'throw', 'else', 'do', 'yield', 'await'].includes(word);
  while (i < n) {
    const c = src[i], d = src[i + 1];
    if (c === '/' && d === '/') {
      let j = i + 2;
      while (j < n && src[j] !== '\n') j++;
      blank(i, j); i = j; continue;
    }
    if (c === '/' && d === '*') {
      let j = i + 2;
      while (j < n && !(src[j] === '*' && src[j + 1] === '/')) j++;
      j = Math.min(n, j + 2);
      blank(i, j); i = j; continue;
    }
    if (c === "'" || c === '"') {
      let j = i + 1;
      while (j < n) {
        if (src[j] === '\\') { j += 2; continue; }
        if (src[j] === c) { j++; break; }
        if (src[j] === '\n') break;
        j++;
      }
      i = j; prevSig = c; prevWord = ''; continue;
    }
    if (c === '`') {
      let j = i + 1, depth = 0;
      while (j < n) {
        if (src[j] === '\\') { j += 2; continue; }
        if (src[j] === '`' && depth === 0) { j++; break; }
        if (src[j] === '$' && src[j + 1] === '{') { depth++; j += 2; continue; }
        if (src[j] === '}' && depth > 0) { depth--; j++; continue; }
        j++;
      }
      i = j; prevSig = '`'; prevWord = ''; continue;
    }
    if (c === '/' && regexAfter(prevSig, prevWord)) {
      let j = i + 1, cls = false;
      while (j < n) {
        if (src[j] === '\\') { j += 2; continue; }
        if (src[j] === '[') cls = true;
        else if (src[j] === ']') cls = false;
        else if (src[j] === '/' && !cls) { j++; while (j < n && /[a-z]/i.test(src[j])) j++; break; }
        else if (src[j] === '\n') break;
        j++;
      }
      i = j; prevSig = '/'; prevWord = ''; continue;
    }
    if (!/\s/.test(c)) {
      if (/[\w$]/.test(c)) {
        let j = i;
        while (j < n && /[\w$]/.test(src[j])) j++;
        prevWord = src.slice(i, j); prevSig = src[j - 1]; i = j; continue;
      }
      prevSig = c; prevWord = ''; i++; continue;
    }
    i++;
  }
  return out.join('');
}

function stripRustComments(src) {
  const out = src.split('');
  const blank = (a, b) => { for (let k = a; k < b && k < out.length; k++) if (out[k] !== '\n' && out[k] !== '\r') out[k] = ' '; };
  let i = 0;
  const n = src.length;
  while (i < n) {
    const c = src[i], d = src[i + 1];
    if (c === '/' && d === '/') {
      let j = i + 2;
      while (j < n && src[j] !== '\n') j++;
      blank(i, j); i = j; continue;
    }
    if (c === '/' && d === '*') {
      let j = i + 2, depth = 1;
      while (j < n && depth) {
        if (src[j] === '/' && src[j + 1] === '*') { depth++; j += 2; }
        else if (src[j] === '*' && src[j + 1] === '/') { depth--; j += 2; }
        else j++;
      }
      blank(i, j); i = j; continue;
    }
    const prev = i > 0 ? src[i - 1] : '';
    if (!/[\w]/.test(prev) && (c === 'r' || (c === 'b' && src[i + 1] === 'r'))) {
      let j = i + (c === 'b' ? 2 : 1), hashes = 0;
      while (src[j] === '#') { hashes++; j++; }
      if (src[j] === '"') {
        j++;
        const end = '"' + '#'.repeat(hashes);
        while (j < n && !src.startsWith(end, j)) j++;
        i = Math.min(n, j + end.length); continue;
      }
    }
    if (c === '"') {
      let j = i + 1;
      while (j < n) {
        if (src[j] === '\\') { j += 2; continue; }
        if (src[j] === '"') { j++; break; }
        j++;
      }
      i = j; continue;
    }
    if (c === "'") {
      if (src[i + 1] === '\\') {
        let j = i + 3;
        while (j < n && src[j] !== "'" && j < i + 12) j++;
        if (src[j] === "'") { i = j + 1; continue; }
      } else if (src[i + 2] === "'" && src[i + 1] !== '\n') {
        i += 3; continue;
      }
      i++; continue;
    }
    i++;
  }
  return out.join('');
}

// ---------------------------------------------------------------- string literals in an expression (JS and Rust)
function jsLiterals(expr) {
  const out = [];
  for (let i = 0; i < expr.length; i++) {
    const c = expr[i];
    if (c === '/') {
      const n = skipRegex(expr, i);
      if (n) { i += n - 1; continue; }
    }
    if (c === "'" || c === '"') {
      let j = i + 1, s = '';
      while (j < expr.length) {
        if (expr[j] === '\\') {
          const e = expr[j + 1];
          s += e === 'n' ? '\n' : e === 't' ? '\t' : e === 'r' ? '\r' : (e ?? '');
          j += 2; continue;
        }
        if (expr[j] === c) { j++; break; }
        s += expr[j]; j++;
      }
      out.push({ value: s, start: i, end: j });
      i = j - 1;
    } else if (c === '`') {
      let j = i + 1, s = '', dyn = false;
      while (j < expr.length) {
        if (expr[j] === '\\') { s += expr[j + 1] ?? ''; j += 2; continue; }
        if (expr[j] === '`') { j++; break; }
        if (expr[j] === '$' && expr[j + 1] === '{') { dyn = true; break; }
        s += expr[j]; j++;
      }
      if (!dyn) out.push({ value: s, start: i, end: j });
      i = j - 1;
    }
  }
  return out;
}

function rustLiterals(expr) {
  const out = [];
  for (let i = 0; i < expr.length; i++) {
    const c = expr[i];
    const prev = i > 0 ? expr[i - 1] : '';
    if (!/[\w]/.test(prev) && (c === 'r' || (c === 'b' && expr[i + 1] === 'r'))) {
      let j = i + (c === 'b' ? 2 : 1), hashes = 0;
      while (expr[j] === '#') { hashes++; j++; }
      if (expr[j] === '"') {
        j++;
        const end = '"' + '#'.repeat(hashes);
        const s = expr.slice(j, expr.indexOf(end, j));
        const e = expr.indexOf(end, j);
        if (e >= 0) { out.push({ value: s, start: i, end: e + end.length }); i = e + end.length - 1; continue; }
      }
    }
    if (c === '"') {
      let j = i + 1, s = '';
      while (j < expr.length) {
        if (expr[j] === '\\') {
          const e = expr[j + 1];
          s += e === 'n' ? '\n' : e === 't' ? '\t' : e === 'r' ? '\r' : (e ?? '');
          j += 2; continue;
        }
        if (expr[j] === '"') { j++; break; }
        s += expr[j]; j++;
      }
      out.push({ value: s, start: i, end: j });
      i = j - 1;
    }
  }
  return out;
}

// ---------------------------------------------------------------- balanced expression helpers
// Whether a `/` at `i` starts a regular expression literal (rather than a division), from the previous token.
function isRegexStart(code, i) {
  let j = i - 1;
  while (j >= 0 && /\s/.test(code[j])) j--;
  if (j < 0) return true;
  const c = code[j];
  if ('([{,;:=!&|?+-*%<>~^'.includes(c)) return true;
  if (/[\w$]/.test(c)) {
    let k = j;
    while (k >= 0 && /[\w$]/.test(code[k])) k--;
    return ['return', 'typeof', 'void', 'delete', 'in', 'of', 'new', 'case', 'throw', 'else', 'do', 'yield', 'await'].includes(code.slice(k + 1, j + 1));
  }
  return false;
}

// How many characters a regex literal at `i` spans (including its flags), or 0 when it is a division.
function skipRegex(code, i) {
  if (code[i] !== '/' || code[i + 1] === '/' || code[i + 1] === '*') return 0;
  if (!isRegexStart(code, i)) return 0;
  let j = i + 1, cls = false;
  while (j < code.length) {
    if (code[j] === '\\') { j += 2; continue; }
    if (code[j] === '[') cls = true;
    else if (code[j] === ']') cls = false;
    else if (code[j] === '/' && !cls) { j++; while (j < code.length && /[a-z]/i.test(code[j])) j++; return j - i; }
    else if (code[j] === '\n') return 0;
    j++;
  }
  return 0;
}

// Index of the closing bracket matching the opener at `open`, skipping strings, templates and regex literals.
function matchBracket(code, open) {
  const pairs = { '(': ')', '[': ']', '{': '}' };
  const stack = [pairs[code[open]]];
  let i = open + 1;
  while (i < code.length) {
    const c = code[i];
    if (c === "'" || c === '"') {
      let j = i + 1;
      while (j < code.length) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === c || code[j] === '\n') break;
        j++;
      }
      i = j + 1; continue;
    }
    if (c === '`') {
      let j = i + 1, depth = 0;
      while (j < code.length) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === '`' && depth === 0) { j++; break; }
        if (code[j] === '$' && code[j + 1] === '{') { depth++; j += 2; continue; }
        if (code[j] === '}' && depth > 0) { depth--; j++; continue; }
        j++;
      }
      i = j; continue;
    }
    if (c === '/') {
      const n = skipRegex(code, i);
      if (n) { i += n; continue; }
    }
    if (c === '(' || c === '[' || c === '{') stack.push(pairs[c]);
    else if (c === ')' || c === ']' || c === '}') {
      if (stack.pop() !== c) return -1;
      if (!stack.length) return i;
    }
    i++;
  }
  return -1;
}

// Split a list of arguments at top-level commas. Returns [{start, end, text}] absolute indices in `code`.
function splitArgs(code, open) {
  const close = matchBracket(code, open);
  if (close < 0) return { close: -1, args: [] };
  const args = [];
  let start = open + 1, i = open + 1;
  let depth = 0;
  const push = end => {
    let a = start, b = end;
    while (a < b && /\s/.test(code[a])) a++;
    while (b > a && /\s/.test(code[b - 1])) b--;
    if (b > a) args.push({ start: a, end: b, text: code.slice(a, b) });
  };
  while (i < close) {
    const c = code[i];
    if (c === "'" || c === '"') {
      let j = i + 1;
      while (j < close) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === c || code[j] === '\n') break;
        j++;
      }
      i = j + 1; continue;
    }
    if (c === '`') {
      let j = i + 1, d = 0;
      while (j < close) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === '`' && d === 0) { j++; break; }
        if (code[j] === '$' && code[j + 1] === '{') { d++; j += 2; continue; }
        if (code[j] === '}' && d > 0) { d--; j++; continue; }
        j++;
      }
      i = j; continue;
    }
    if (c === '/') {
      const n = skipRegex(code, i);
      if (n) { i += n; continue; }
    }
    if (c === '(' || c === '[' || c === '{') depth++;
    else if (c === ')' || c === ']' || c === '}') depth--;
    else if (c === ',' && depth === 0) { push(i); start = i + 1; }
    i++;
  }
  push(close);
  return { close, args };
}

function trimOuter(expr) {
  let s = expr.trim();
  for (;;) {
    if (s.startsWith('(') && matchBracket(s, 0) === s.length - 1) s = s.slice(1, -1).trim();
    else break;
  }
  return s;
}

function splitTop(expr, op) {
  const out = [];
  let depth = 0, start = 0, i = 0;
  while (i < expr.length) {
    const c = expr[i];
    if (c === "'" || c === '"') {
      let j = i + 1;
      while (j < expr.length) {
        if (expr[j] === '\\') { j += 2; continue; }
        if (expr[j] === c || expr[j] === '\n') break;
        j++;
      }
      i = j + 1; continue;
    }
    if (c === '`') {
      let j = i + 1, d = 0;
      while (j < expr.length) {
        if (expr[j] === '\\') { j += 2; continue; }
        if (expr[j] === '`' && d === 0) { j++; break; }
        if (expr[j] === '$' && expr[j + 1] === '{') { d++; j += 2; continue; }
        if (expr[j] === '}' && d > 0) { d--; j++; continue; }
        j++;
      }
      i = j; continue;
    }
    if (c === '(' || c === '[' || c === '{') depth++;
    else if (c === ')' || c === ']' || c === '}') depth--;
    else if (depth === 0 && expr.startsWith(op, i)) {
      out.push(expr.slice(start, i));
      i += op.length; start = i; continue;
    }
    i++;
  }
  out.push(expr.slice(start));
  return out;
}

// ---------------------------------------------------------------- JavaScript path evaluation
function makeJsCtx(root, file) {
  const fileDir = path.dirname(file);
  return { root, file, fileDir, consts: new Map() };
}

function evalJsExpr(expr, ctx, depth = 0) {
  if (depth > 8) return null;
  let s = trimOuter(expr);
  if (!s) return null;
  // a whole string or template literal
  if ((s.startsWith("'") && s.endsWith("'")) || (s.startsWith('"') && s.endsWith('"'))) {
    const lits = jsLiterals(s);
    return lits.length === 1 && lits[0].start === 0 && lits[0].end === s.length ? lits[0].value : null;
  }
  if (s.startsWith('`') && s.endsWith('`')) {
    const lits = jsLiterals(s);
    return lits.length === 1 && lits[0].start === 0 && lits[0].end === s.length ? lits[0].value : null;
  }
  if (s === 'import.meta.url') return pathToFileURL(ctx.file).href;
  if (s === 'here' || s === '__dirname') return ctx.fileDir;
  if (s === 'process.cwd()') return ctx.root;
  const plus = splitTop(s, '+');
  if (plus.length > 1) {
    const vals = plus.map(x => evalJsExpr(x, ctx, depth + 1));
    if (vals.some(v => v === null)) return null;
    return vals.join('');
  }
  let m = /^fileURLToPath\s*\(([\s\S]*)\)$/.exec(s);
  if (m) {
    const v = evalJsExpr(m[1], ctx, depth + 1);
    if (v === null) return null;
    if (v.startsWith('file:')) { try { return fileURLToPath(v); } catch { return null; } }
    return path.isAbsolute(v) ? v : null;
  }
  m = /^new\s+URL\s*\(([\s\S]*)\)$/.exec(s);
  if (m) {
    const { args } = splitArgs('(' + m[1] + ')', 0);
    if (args.length < 1 || args.length > 2) return null;
    const a = evalJsExpr(args[0].text, ctx, depth + 1);
    if (a === null) return null;
    let base;
    if (args.length === 2) {
      const b = evalJsExpr(args[1].text, ctx, depth + 1);
      if (b === null) return null;
      base = /^[a-z][a-z0-9+.-]*:/i.test(b) ? b : pathToFileURL(path.isAbsolute(b) ? b : path.resolve(ctx.root, b)).href;
    } else base = pathToFileURL(ctx.file).href;
    try { return fileURLToPath(new URL(a, base)); } catch { return null; }
  }
  m = /^path\.(join|resolve)\s*\(([\s\S]*)\)$/.exec(s);
  if (m) {
    const { args } = splitArgs('(' + m[2] + ')', 0);
    const vals = args.map(a => evalJsExpr(a.text, ctx, depth + 1));
    if (!vals.length || vals.some(v => v === null)) return null;
    if (m[1] === 'join') return path.join(...vals);
    return path.resolve(...(path.isAbsolute(vals[0]) ? vals : [ctx.root, ...vals]));
  }
  m = /^path\.dirname\s*\(([\s\S]*)\)$/.exec(s);
  if (m) {
    const v = evalJsExpr(m[1], ctx, depth + 1);
    return v === null ? null : path.dirname(v);
  }
  if (/^[A-Za-z_$][\w$]*$/.test(s)) {
    if (ctx.consts.has(s)) return ctx.consts.get(s);
    return null;
  }
  return null;
}

// Static path-valued assignments (const SRC = ..., root = path.join(...), here = ...). File order, 3 passes so a
// later constant can use an earlier one.
function readJsRhs(code, eq) {
  let i = eq + 1;
  let depth = 0;
  while (i < code.length) {
    const c = code[i];
    if (c === "'" || c === '"') {
      let j = i + 1;
      while (j < code.length) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === c || code[j] === '\n') break;
        j++;
      }
      i = j + 1; continue;
    }
    if (c === '`') {
      let j = i + 1, d = 0;
      while (j < code.length) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === '`' && d === 0) { j++; break; }
        if (code[j] === '$' && code[j + 1] === '{') { d++; j += 2; continue; }
        if (code[j] === '}' && d > 0) { d--; j++; continue; }
        j++;
      }
      i = j; continue;
    }
    if (c === '/') {
      const n = skipRegex(code, i);
      if (n) { i += n; continue; }
    }
    if (c === '(' || c === '[' || c === '{') depth++;
    else if (c === ')' || c === ']' || c === '}') { if (depth === 0) break; depth--; }
    else if (depth === 0 && (c === ';' || c === ',' || c === '\n')) break;
    i++;
  }
  return code.slice(eq + 1, i).trim();
}

function collectJsConsts(code, ctx) {
  const cands = [];
  const addMatch = (m, name) => {
    const eq = m.index + m[0].length - 1;
    const rhs = readJsRhs(code, eq);
    if (!rhs || rhs.length > 400) return;
    if (/=>|\bfunction\b|readFile|readdir|createServer|\bawait\b|\bimport\s*\(/.test(rhs)) return;
    if (!/(?:^path\.(?:join|resolve|dirname)\b|^new\s+URL\b|^fileURLToPath\b|^['"`]|^[A-Za-z_$][\w$]*$|^import\.meta\.url$|^process\.cwd\(\))/.test(rhs)) return;
    cands.push({ name, rhs, index: m.index });
  };
  let m;
  const decl = /\b(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=(?!=)/g;
  while ((m = decl.exec(code))) addMatch(m, m[1]);
  const multi = /(?:^|[,;{(])\s*([A-Za-z_$][\w$]*)\s*=(?!=)/g;
  while ((m = multi.exec(code))) {
    const ch = code[m.index];
    if (ch === ',' || ch === ';' || ch === '{' || ch === '(' || m.index === 0) addMatch(m, m[1]);
  }
  cands.sort((a, b) => a.index - b.index);
  for (let pass = 0; pass < 4; pass++) {
    for (const c of cands) {
      if (ctx.consts.has(c.name)) continue;
      const v = evalJsExpr(c.rhs, ctx);
      if (v !== null && (path.isAbsolute(v) || /^[A-Za-z]:[\\/]/.test(v))) ctx.consts.set(c.name, v);
    }
  }
}

// ---------------------------------------------------------------- JavaScript functions and loop bindings
function collectJsFunctions(code) {
  const funcs = [];
  // function NAME(params) { ... } (also generators and anonymous)
  const fre = /\bfunction\s*(\*)?\s*([A-Za-z_$][\w$]*)?\s*\(/g;
  let m;
  while ((m = fre.exec(code))) {
    const pOpen = m.index + m[0].length - 1;
    const close = matchBracket(code, pOpen);
    if (close < 0) continue;
    let b = close + 1;
    while (b < code.length && /\s/.test(code[b])) b++;
    if (code[b] !== '{') continue;
    const bEnd = matchBracket(code, b);
    if (bEnd < 0) continue;
    const params = splitArgs(code, pOpen).args.map(a => a.text.replace(/=.*$/s, '').trim()).map(x => x.replace(/^\.\.\./, '').trim()).filter(Boolean);
    // IIFE call after the body: })(arg)
    let after = bEnd + 1;
    while (after < code.length && /\s/.test(code[after])) after++;
    let iifeArgs = null;
    if (code[after] === ')') {
      after++;
      while (after < code.length && /\s/.test(code[after])) after++;
      if (code[after] === '(') iifeArgs = splitArgs(code, after);
    }
    funcs.push({ name: m[2] || '', params, defStart: m.index, bodyStart: b, bodyEnd: bEnd, afterBody: bEnd + 1, iifeArgs, line: lineAt(code, m.index), kind: 'decl' });
  }
  // const NAME = (params) => { ... } or => expr
  const are = /(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?(?:\(([^)]*)\)|([A-Za-z_$][\w$]*))\s*=>\s*/g;
  while ((m = are.exec(code))) {
    const params = (m[2] ?? m[3] ?? '').split(',').map(x => x.replace(/=.*$/s, '').trim()).filter(Boolean);
    let b = m.index + m[0].length;
    let bodyStart = b, bodyEnd;
    if (code[b] === '{') { bodyEnd = matchBracket(code, b); if (bodyEnd < 0) continue; }
    else {
      // expression body: to the end of the statement/line at depth 0
      let i = b, depth = 0;
      while (i < code.length) {
        const c = code[i];
        if (c === "'" || c === '"') {
          let j = i + 1;
          while (j < code.length) {
            if (code[j] === '\\') { j += 2; continue; }
            if (code[j] === c || code[j] === '\n') break;
            j++;
          }
          i = j + 1; continue;
        }
        if (c === '/') {
          const n = skipRegex(code, i);
          if (n) { i += n; continue; }
        }
        if (c === '(' || c === '[' || c === '{') depth++;
        else if (c === ')' || c === ']' || c === '}') depth--;
        else if (depth === 0 && (c === ';' || c === '\n')) break;
        i++;
      }
      bodyEnd = i;
    }
    funcs.push({ name: m[1], params, defStart: m.index, bodyStart, bodyEnd, afterBody: bodyEnd + 1, iifeArgs: null, line: lineAt(code, m.index), kind: 'arrow' });
  }
  return funcs;
}

// Literal string arrays that a loop or .map iterates. Returns Map<var, string[]>.
function collectJsLoops(code) {
  const bind = new Map();
  const add = (v, lits) => {
    if (!v || !lits.length) return;
    if (!bind.has(v)) bind.set(v, []);
    for (const l of lits) if (!bind.get(v).includes(l)) bind.get(v).push(l);
  };
  const arrLits = expr => jsLiterals(expr).map(x => x.value).filter(x => x.length > 0);
  const arrays = new Map();
  const are = /(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*\[([\s\S]*?)\]\s*;/g;
  let m;
  while ((m = are.exec(code))) arrays.set(m[1], arrLits(m[2]));
  const litOf = expr => {
    const t = expr.trim();
    if (t.startsWith('[')) return arrLits(t);
    if (/^[A-Za-z_$][\w$]*$/.test(t)) return arrays.get(t) ?? [];
    return [];
  };
  const fre = /\bfor\s*\(\s*(?:const|let|var)?\s*([A-Za-z_$][\w$]*)\s+of\s+/g;
  while ((m = fre.exec(code))) {
    const open = code.indexOf('(', m.index);
    const close = matchBracket(code, open);
    if (close < 0) continue;
    const inner = code.slice(open + 1, close);
    const om = /\bof\s+([\s\S]+)$/.exec(inner.replace(/^(?:const|let|var)\s+/, ''));
    if (om) add(m[1], litOf(om[1]));
  }
  const mre = /(\[[^\]]*\]|[A-Za-z_$][\w$]*)\s*\.\s*(?:map|forEach)\s*\(\s*(?:async\s*)?(?:\(([^)]*)\)|([A-Za-z_$][\w$]*))\s*=>/g;
  while ((m = mre.exec(code))) {
    const par = (m[2] ?? m[3] ?? '').split(',')[0].trim();
    if (/^[A-Za-z_$][\w$]*$/.test(par)) add(par, litOf(m[1]));
  }
  return bind;
}

// The expression before a parameter/variable inside a path argument (path.join args, new URL's first argument,
// a binary + left side, or path.join(SRC, f)).  Returns an absolute path prefix or null.
function prefixBeforeVar(arg, varName, ctx) {
  const vre = new RegExp('\\b' + varName.replace(/[$]/g, '\\$') + '\\b');
  const m = vre.exec(arg);
  if (!m) return null;
  const before = arg.slice(0, m.index);
  // path.join(...) or path.resolve(...): take the arguments before the variable
  const pm = /^(?:\(\s*)?path\.(?:join|resolve)\s*\(/.exec(arg.trim());
  if (pm) {
    const idx = arg.indexOf('(');
    const { args } = splitArgs(arg, idx);
    const vals = [];
    for (const a of args) {
      if (vre.test(a.text)) break;
      const v = evalJsExpr(a.text, ctx);
      if (v === null) break;
      vals.push(v);
    }
    if (!vals.length) return ctx.fileDir;
    const joined = path.join(...vals);
    return path.isAbsolute(joined) ? joined : path.resolve(ctx.root, joined);
  }
  // new URL(...): take the first argument before the variable
  const nm = /new\s+URL\s*\(/.exec(arg);
  if (nm) {
    const idx = arg.indexOf('(', nm.index);
    const { args } = splitArgs(arg, idx);
    if (!args.length) return null;
    const first = args[0].text;
    const fm = vre.exec(first);
    if (!fm) return null;
    const left = first.slice(0, fm.index).replace(/\+\s*$/, '').trim();
    const v = evalJsExpr(left, ctx);
    if (v === null) return null;
    return path.isAbsolute(v) ? v : path.resolve(ctx.fileDir, v.replace(/\/$/, ''));
  }
  // a + b or (prefix expression) + var
  const trimmed = before.replace(/[\s+]+$/, '').trim();
  if (!trimmed) return null;
  const v = evalJsExpr(trimmed, ctx);
  if (v === null) return null;
  if (path.isAbsolute(v) || /^[A-Za-z]:[\\/]/.test(v)) return v;
  return path.resolve(ctx.fileDir, v);
}

// Calls `cb(callStart, callIndex, argsResult)` for every `NAME(...)` call outside a property access; handles
// spread calls (`[...read(...)]`) and skips `function NAME(` definitions and `obj.NAME(`.
function forEachCall(code, name, cb) {
  const esc = name.replace(/[$]/g, '\\$');
  const cre = new RegExp('(^|[^\\w$])(\\.\\.\\.)?' + esc + '\\s*\\(', 'g');
  let cm;
  while ((cm = cre.exec(code))) {
    if (cm[1] === '.' && !cm[2]) continue; // obj.name(
    const nameStart = cm.index + cm[1].length + (cm[2] ? 3 : 0);
    if (/\bfunction\s*\*?\s*$/.test(code.slice(Math.max(0, nameStart - 14), nameStart))) continue;
    const open = code.indexOf('(', nameStart + name.length);
    if (open < 0) continue;
    const ca = splitArgs(code, open);
    if (ca.close < 0) continue;
    cb(nameStart, open, ca);
  }
}

// ---------------------------------------------------------------- JavaScript import graph
function findRelativeImports(code) {
  const out = [];
  const patterns = [
    /\b(?:import|export)\b[^'"`;]*?\bfrom\s*['"]([^'"]+)['"]/g,
    /\bimport\s*['"]([^'"]+)['"]/g,
    /\bimport\s*\(\s*['"]([^'"]+)['"]\s*\)/g,
    /\brequire\s*\(\s*['"]([^'"]+)['"]\s*\)/g,
  ];
  for (const re of patterns) {
    let m;
    while ((m = re.exec(code))) out.push({ spec: m[1], index: m.index });
  }
  return out;
}

function resolveJsImport(root, fromFile, spec) {
  if (!spec.startsWith('.')) return null;
  const base = path.resolve(path.dirname(fromFile), spec);
  const cands = [base, base + '.mjs', base + '.js', base + '.cjs', path.join(base, 'index.mjs'), path.join(base, 'index.js')];
  for (const c of cands) {
    if (fs.existsSync(c) && fs.statSync(c).isFile() && JS_EXT.test(c)) return c;
  }
  return null;
}

// ---------------------------------------------------------------- JS file analysis
const READ_APIS = ['readFileSync', 'readFile', 'createReadStream', 'openSync', 'open', 'readdirSync', 'readdir'];

// Local names bound to a read API: import { readFileSync as slurp }, const slurp = fs.readFileSync,
// const { readFile: slurp } = fs.
function readAliases(code) {
  const map = new Map();
  const apis = READ_APIS.join('|');
  for (const m of code.matchAll(/\bimport\s*\{([^}]*)\}\s*from\s*['"](?:node:)?fs(?:\/promises)?['"]/g)) {
    for (const part of m[1].split(',')) {
      const mm = new RegExp('^\\s*(' + apis + ')(?:\\s+as\\s+([A-Za-z_$][\\w$]*))?\\s*$').exec(part);
      if (mm && mm[2]) map.set(mm[2], mm[1]);
    }
  }
  for (const m of code.matchAll(/\b(?:const|let|var)\s*\{([^}]*)\}\s*=\s*(?:await\s+)?(?:fs|require\(\s*['"](?:node:)?fs['"]\s*\)|import\(\s*['"](?:node:)?fs['"]\s*\))/g)) {
    for (const part of m[1].split(',')) {
      const mm = new RegExp('^\\s*(' + apis + ')\\s*:\\s*([A-Za-z_$][\\w$]*)\\s*$').exec(part);
      if (mm) map.set(mm[2], mm[1]);
    }
  }
  for (const m of code.matchAll(new RegExp('\\b(?:const|let|var)\\s+([A-Za-z_$][\\w$]*)\\s*=\\s*(?:fs\\.(?:promises\\.)?)?(' + apis + ')\\b(?!\\s*\\()', 'g'))) {
    map.set(m[1], m[2]);
  }
  return map;
}

function readCallRegex(aliases) {
  const names = [...READ_APIS, ...(aliases ? aliases.keys() : [])].map(n => n.replace(/[$]/g, '\\$'));
  return new RegExp('\\b(' + names.join('|') + ')\\s*\\(', 'g');
}

function scanJsFile(root, file, opts = {}) {
  const raw = fs.readFileSync(file, 'utf8');
  const code = stripJsComments(raw);
  const ctx = makeJsCtx(root, file);
  collectJsConsts(code, ctx);
  const findings = [];
  const add = (index, target, kind, detail = '') => {
    const t = kind === 'dir-scan' && !target.endsWith('/') ? target + '/' : target;
    findings.push({ test: relOf(root, file), line: lineAt(raw, index), target: t, kind, detail });
  };
  const addResolved = (index, rels, kind = 'file-read', detail = '') => {
    for (const r of rels) {
      if (isSourcePath(r)) add(index, r, kind, detail);
      else if (isSourceDir(r) && dirHasSource(root, r)) add(index, r, 'dir-scan', detail);
    }
  };
  const loops = collectJsLoops(code);
  const funcs = collectJsFunctions(code);
  const aliases = readAliases(code);
  const canon = n => aliases.get(n) ?? n;
  const readCalls = [];
  const rre = readCallRegex(aliases);
  let m;
  while ((m = rre.exec(code))) {
    const open = m.index + m[0].length - 1;
    const close = matchBracket(code, open);
    if (close < 0) continue;
    const { args } = splitArgs(code, open);
    if (!args.length) continue;
    readCalls.push({ api: canon(m[1]), index: m.index, line: lineAt(raw, m.index), arg: args[0].text, argStart: args[0].start, args });
  }

  // 1. Direct reads whose path expression evaluates statically (constants, here, path.join, new URL).
  for (const rc of readCalls) {
    if (rc.api === 'readdirSync' || rc.api === 'readdir') {
      const v = evalJsExpr(rc.arg, ctx);
      if (v !== null) {
        const rels = path.isAbsolute(v) || /^[A-Za-z]:[\\/]/.test(v)
          ? [relOf(root, v)].filter(Boolean)
          : resolveLiteral(root, ctx.fileDir, v);
        addResolved(rc.index, rels, 'dir-scan');
      }
      continue;
    }
    const v = evalJsExpr(rc.arg, ctx);
    if (v !== null) {
      if (path.isAbsolute(v) || /^[A-Za-z]:[\\/]/.test(v)) {
        const r = relOf(root, v);
        if (r) addResolved(rc.index, [r]);
      } else {
        addResolved(rc.index, resolveLiteral(root, ctx.fileDir, v));
      }
    }
  }

  // 2. Local helper functions that wrap a read: const src = f => fs.readFileSync(new URL('../src/' + f, ...)).
  const helperFindings = [];
  for (const f of funcs) {
    if (!f.name || !f.params.length) continue;
    const body = code.slice(f.bodyStart, f.bodyEnd + 1);
    const rre2 = readCallRegex(aliases);
    let rm;
    let handled = false;
    while ((rm = rre2.exec(body))) {
      const api = canon(rm[1]);
      if (api === 'readdirSync' || api === 'readdir') continue; // directory walks are handled below
      const openAbs = f.bodyStart + rm.index + rm[0].length - 1;
      const { args } = splitArgs(code, openAbs);
      if (!args.length) continue;
      const arg = args[0].text;
      const paramIdx = f.params.findIndex(p => /^[A-Za-z_$][\w$]*$/.test(p) && new RegExp('\\b' + p.replace(/[$]/g, '\\$') + '\\b').test(arg));
      if (paramIdx < 0) continue;
      handled = true;
      const prefix = prefixBeforeVar(arg, f.params[paramIdx], ctx);
      // calls NAME(...) outside the definition
      forEachCall(code, f.name, (callStart, _open, ca) => {
        if (callStart >= f.defStart && callStart <= f.bodyEnd) return;
        const a = ca.args[paramIdx];
        if (!a) return;
        const av = evalJsExpr(a.text, ctx);
        let values = [];
        if (av !== null) values = [av];
        else {
          const lit = jsLiterals(a.text);
          if (lit.length === 1 && lit[0].start === 0 && lit[0].end === a.text.length) values = [lit[0].value];
          else {
            for (const [v, lits] of loops) {
              if (!new RegExp('\\b' + v.replace(/[$]/g, '\\$') + '\\b').test(a.text)) continue;
              for (const l of lits) values.push(l);
            }
          }
        }
        for (const val of values) {
          let abs;
          if (path.isAbsolute(val) || /^[A-Za-z]:[\\/]/.test(val)) abs = path.resolve(val);
          else abs = path.resolve(prefix ?? ctx.fileDir, val);
          const rel = relOf(root, abs);
          if (rel) {
            if (isSourcePath(rel)) helperFindings.push({ index: callStart, target: rel, kind: 'file-read' });
            else if (isSourceDir(rel) && dirHasSource(root, rel)) helperFindings.push({ index: callStart, target: rel + '/', kind: 'dir-scan' });
          }
        }
      });
    }
    if (handled) continue;
  }
  for (const h of helperFindings) add(h.index, h.target, h.kind, 'helper');

  // 3. Reads inside a loop or .map over a literal array: for (const f of [...]) read(f), [..].map(f => read(... f)).
  //    A read inside a helper whose parameter is the loop variable belongs to step 2, not here.
  const insideParam = (index, name) => funcs.some(fn => fn.bodyStart <= index && index <= fn.bodyEnd && fn.params.includes(name));
  for (const rc of readCalls) {
    const v = evalJsExpr(rc.arg, ctx);
    if (v !== null) continue;
    for (const [name, lits] of loops) {
      if (!new RegExp('\\b' + name.replace(/[$]/g, '\\$') + '\\b').test(rc.arg)) continue;
      if (insideParam(rc.index, name)) continue;
      const prefix = prefixBeforeVar(rc.arg, name, ctx);
      for (const l of lits) {
        const abs = path.isAbsolute(l) || /^[A-Za-z]:[\\/]/.test(l) ? path.resolve(l) : path.resolve(prefix ?? ctx.fileDir, l);
        const rel = relOf(root, abs);
        if (!rel) continue;
        if (isSourcePath(rel)) add(rc.index, rel, 'file-read', 'loop');
        else if (isSourceDir(rel) && dirHasSource(root, rel)) add(rc.index, rel + '/', 'dir-scan', 'loop');
      }
    }
  }

  // 4. Directory walks over a source folder.  A function that calls readdirSync/readdir, called (or an IIFE
  //    called) with a source folder, and with a TypeScript/Rust filter or a file read in sight, is a scan.
  const extEvidence = text => /\.(?:tsx?|mts|cts|rs)\b|tsx\?|ts\|tsx|tsx\?\|/.test(text);
  for (const f of funcs) {
    const body = code.slice(f.bodyStart, f.bodyEnd + 1);
    if (!/\breaddirSync\s*\(|\breaddir\s*\(/.test(body)) continue;
    if (!f.name && !f.iifeArgs) continue;
    // calls of a named function, plus an IIFE's own argument list
    const calls = [];
    if (f.iifeArgs && f.iifeArgs.args.length) {
      calls.push({ start: f.bodyEnd, args: f.iifeArgs.args, text: code.slice(f.bodyEnd, f.iifeArgs.close + 1) });
    }
    if (f.name) {
      forEachCall(code, f.name, (callStart, open, ca) => {
        if (callStart >= f.defStart && callStart <= f.bodyEnd) return;
        calls.push({ start: callStart, args: ca.args, text: code.slice(callStart, ca.close + 1) });
      });
    }
    for (const call of calls) {
      if (!call.args.length) continue;
      const first = call.args[0].text;
      const v = evalJsExpr(first, ctx);
      let rels = [];
      if (v !== null) {
        rels = path.isAbsolute(v) || /^[A-Za-z]:[\\/]/.test(v) ? [relOf(root, v)].filter(Boolean) : resolveLiteral(root, ctx.fileDir, v);
      } else {
        const lits = jsLiterals(first);
        if (lits.length) rels = resolveLiteral(root, ctx.fileDir, lits.map(x => x.value).join('/'));
      }
      const srcRels = rels.filter(r => isSourceDir(r) && dirHasSource(root, r));
      if (!srcRels.length) continue;
      // evidence: a .ts/.tsx/.rs filter or readFileSync in the walk body, call or the function that holds it
      const header = code.slice(f.defStart, f.bodyStart + 1);
      const enclosing = enclosingJsFunction(code, funcs, f.defStart);
      if (!extEvidence(body + header + call.text + enclosing)) continue;
      for (const r of srcRels.slice(0, 1)) {
        add(f.iifeArgs && call.start === f.bodyEnd ? f.bodyStart : call.start, r, 'dir-scan', 'walk');
      }
    }
  }
  // 5. Tests that import a JavaScript helper that reads source (tools/voice/texts.mjs and the like).
  //    sourceReadersOf() walks the imports itself (with a visited set), so a helper cycle cannot recurse for ever.
  if (!opts.noVia) {
    const imports = findRelativeImports(code);
    const via = new Map(); // reader rel -> import line
    for (const imp of imports) {
      const mod = resolveJsImport(root, file, imp.spec);
      if (!mod) continue;
      for (const reader of sourceReadersOf(root, mod, new Set())) {
        if (!via.has(reader)) via.set(reader, lineAt(raw, imp.index));
      }
    }
    for (const [reader, line] of via) add(line, 'via:' + reader, 'via-module', 'via');
  }

  // de-duplicate identical (line, target, kind)
  const seen = new Set();
  return findings.filter(f => {
    const k = f.line + '|' + f.target + '|' + f.kind;
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

function enclosingJsFunction(code, funcs, index) {
  let best = null;
  for (const f of funcs) {
    if (f.bodyStart <= index && index <= f.bodyEnd) {
      if (!best || (f.bodyEnd - f.bodyStart) < (best.bodyEnd - best.bodyStart)) best = f;
    }
  }
  if (!best) return '';
  let start = best.defStart;
  // the arrow assignment starts at `const NAME =`; include a little before the definition for default params
  return code.slice(Math.max(0, start - 80), best.bodyStart + 1);
}

// The source-reading JavaScript helpers reachable from a file (for a test that calls tools/voice/texts.mjs).
const readerCache = new Map();
function sourceReadersOf(root, file, seen) {
  const rel = relOf(root, file);
  if (rel === null || seen.has(rel)) return new Set();
  seen.add(rel);
  const key = root + '|' + rel;
  if (readerCache.has(key)) return readerCache.get(key);
  const readers = new Set();
  let findings = [];
  try { findings = scanJsFile(root, file, { module: true, noVia: true }); } catch { findings = []; }
  if (findings.some(f => f.kind === 'file-read' || f.kind === 'dir-scan')) readers.add(rel);
  let code = '';
  try { code = stripJsComments(fs.readFileSync(file, 'utf8')); } catch { /* unreadable */ }
  for (const imp of findRelativeImports(code)) {
    const mod = resolveJsImport(root, file, imp.spec);
    if (!mod) continue;
    for (const r of sourceReadersOf(root, mod, seen)) readers.add(r);
  }
  readerCache.set(key, readers);
  return readers;
}

// ---------------------------------------------------------------- Rust analysis
function readRustRhs(code, eq) {
  let i = eq + 1, depth = 0;
  while (i < code.length) {
    const c = code[i];
    if (c === '"') {
      let j = i + 1;
      while (j < code.length) {
        if (code[j] === '\\') { j += 2; continue; }
        if (code[j] === '"') { j++; break; }
        j++;
      }
      i = j; continue;
    }
    if (c === '(' || c === '[' || c === '{') depth++;
    else if (c === ')' || c === ']' || c === '}') { if (depth === 0) break; depth--; }
    else if (depth === 0 && c === ';') break;
    i++;
  }
  return code.slice(eq + 1, i).trim();
}

function collectRustBindings(code) {
  const out = [];
  const re = /\b(?:let|const)\s+(?:mut\s+)?([A-Za-z_]\w*)\s*(?::[^=;]+)?=\s*/g;
  let m;
  while ((m = re.exec(code))) {
    const eq = m.index + m[0].length - 1;
    const rhs = readRustRhs(code, eq);
    if (rhs && rhs.length <= 500) out.push({ name: m[1], rhs, index: m.index });
  }
  return out;
}

function lookupRustBinding(bindings, name, before) {
  let best = null;
  for (const b of bindings) {
    if (b.name !== name) continue;
    if (b.index < before && (!best || b.index > best.index)) best = b;
  }
  return best ?? bindings.find(b => b.name === name) ?? null;
}

function expandRust(text, bindings, before, depth = 0, seen = new Set()) {
  if (depth > 3) return text;
  // Replace identifiers outside string literals only (a binding named `src` must not rewrite "ui/src/...").
  let out = '';
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    if (c === '"') {
      let j = i + 1;
      while (j < text.length) {
        if (text[j] === '\\') { j += 2; continue; }
        if (text[j] === '"') { j++; break; }
        j++;
      }
      out += text.slice(i, j); i = j; continue;
    }
    if (/[A-Za-z_]/.test(c)) {
      let j = i;
      while (j < text.length && /[A-Za-z0-9_]/.test(text[j])) j++;
      const word = text.slice(i, j);
      const b = lookupRustBinding(bindings, word, before);
      if (b && b.rhs !== word && !seen.has(word)) {
        const next = new Set(seen); next.add(word);
        out += expandRust(b.rhs, bindings, b.index, depth + 1, next);
      } else out += word;
      i = j; continue;
    }
    out += c; i++;
  }
  return out;
}

function sourceInPlaceholderLiteral(lit) {
  // format!("{}/../../ui/src/panels/inspector/mculang.ts", ...) and the like
  const m = /((?:ui|crates|src-tauri|fuzz|tools)\/[A-Za-z0-9_.\-\/]*\.(?:tsx?|mts|cts|rs))\b/.exec(lit);
  if (m) return m[1];
  const d = /(?:^|\/)(\.\.\/)*((?:ui|crates|src-tauri|fuzz|tools)\/[A-Za-z0-9_.\-\/]+?)(?:"|$)/.exec(lit);
  return d ? d[2] : null;
}

function rustFunctions(code) {
  const out = [];
  const re = /\bfn\s+([A-Za-z_]\w*)\s*(?:<[^>]*>)?\s*\(/g;
  let m;
  while ((m = re.exec(code))) {
    const pOpen = m.index + m[0].length - 1;
    const pClose = matchBracket(code, pOpen);
    if (pClose < 0) continue;
    let b = pClose + 1;
    while (b < code.length && /\s/.test(code[b])) b++;
    // optional -> ReturnType
    if (code.startsWith('->', b)) {
      while (b < code.length && code[b] !== '{' && code[b] !== ';') b++;
    }
    if (code[b] !== '{') continue;
    const bEnd = matchBracket(code, b);
    if (bEnd < 0) continue;
    const params = splitArgs(code, pOpen).args.map(a => a.text.split(':')[0].trim()).filter(Boolean);
    out.push({ name: m[1], params, defStart: m.index, bodyStart: b, bodyEnd: bEnd, line: lineAt(code, m.index) });
  }
  return out;
}

function scanRustFile(root, file) {
  const raw = fs.readFileSync(file, 'utf8');
  const code = stripRustComments(raw);
  const fileDir = path.dirname(file);
  const findings = [];
  const add = (index, target, kind, detail = '') => {
    const t = kind === 'dir-scan' && !target.endsWith('/') ? target + '/' : target;
    findings.push({ test: relOf(root, file), line: lineAt(raw, index), target: t, kind, detail });
  };
  const addResolved = (index, rels, kind = 'file-read', detail = '') => {
    for (const r of rels) {
      if (isSourcePath(r)) add(index, r, kind, detail);
      else if (isSourceDir(r) && dirHasSource(root, r)) add(index, r, 'dir-scan', detail);
    }
  };
  const bindings = collectRustBindings(code);
  // A directory literal only counts when it names a source tree; "../.." and "local-tests.txt" are not a source read.
  const dirHint = lit => /(?:^|\/)(?:ui\/src|src-tauri\/src|crates(?:\/[^/"]+)?(?:\/src)?|fuzz|tools)(?:\/|$)/.test(lit);
  const addLiteral = (index, lit, kind) => {
    const ph = sourceInPlaceholderLiteral(lit);
    const targets = [];
    if (ph) targets.push(ph);
    if (kind === 'file-read') {
      for (const r of resolveLiteral(root, fileDir, lit)) if (isSourcePath(r)) targets.push(r);
      for (const t of targets) if (isSourcePath(t)) add(index, t, 'file-read', 'literal');
    } else {
      for (const r of resolveLiteral(root, fileDir, lit)) {
        if (isSourceDir(r) && dirHasSource(root, r) && (dirHint(lit) || dirHint(r))) targets.push(r);
      }
      for (const t of targets) {
        if (isSourcePath(t)) add(index, t, 'file-read', 'literal');
        else if (isSourceDir(t) && dirHasSource(root, t) && dirHint(lit)) add(index, t, 'dir-scan', 'literal');
      }
    }
  };
  const calls = [];
  // include_str!/include_bytes!
  let m;
  const icre = /\b(include_str|include_bytes)!\s*\(\s*(?:"((?:[^"\\]|\\.)*)")/g;
  while ((m = icre.exec(code))) {
    calls.push({ kind: m[1], index: m.index, literal: m[2], arg: '"' + m[2] + '"' });
  }
  const fsre = /(?:\b(?:std::fs::|fs::)?(read_to_string|read_dir|read)\s*\(|\bFile::open\s*\()/g;
  while ((m = fsre.exec(code))) {
    const open = code.indexOf('(', m.index);
    const { args, close } = splitArgs(code, open);
    if (close < 0 || !args.length) continue;
    calls.push({ kind: m[1] ?? 'File::open', index: m.index, arg: args[0].text });
  }
  for (const c of calls) {
    if (c.literal !== undefined) {
      for (const r of resolveLiteral(root, fileDir, c.literal)) addResolved(c.index, [r]);
      continue;
    }
    const expanded = expandRust(c.arg, bindings, c.index);
    const lits = rustLiterals(expanded);
    const kind = c.kind === 'read_dir' ? 'dir-scan' : 'file-read';
    for (const l of lits) addLiteral(c.index, l.value, kind);
    // joined consecutive literals: Path::new(..).join("ui").join("src") and concat!("a", "b") split the path
    if (lits.length > 1) {
      const joined = lits.map(l => l.value).join('/');
      if (lits.every(l => l.value !== '' && !/\s/.test(l.value) && !l.value.startsWith('{'))) addLiteral(c.index, joined, kind);
    }
  }
  // Rust helper functions that read a source folder + a file name (ui_file("devparams-x.ts")).
  const funcs = rustFunctions(code);
  for (const f of funcs) {
    if (!f.params.length) continue;
    const body = code.slice(f.bodyStart, f.bodyEnd + 1);
    if (!/\bread_to_string\b|\bfs::read\b|\bFile::open\b|\bread\s*\(/.test(body)) continue;
    const bodyBindings = collectRustBindings(body);
    let dirAbs = null;
    for (const b of bodyBindings) {
      for (const l of rustLiterals(expandRust(b.rhs, bindings, f.bodyStart + 1))) {
        for (const r of resolveLiteral(root, fileDir, l.value)) {
          if (isSourceDir(r) && dirHasSource(root, r)) { dirAbs = path.join(root, r); break; }
        }
        if (dirAbs) break;
      }
      if (dirAbs) break;
    }
    if (!dirAbs) continue;
    const cre = new RegExp('\\b' + f.name + '\\s*\\(', 'g');
    let cm;
    while ((cm = cre.exec(code))) {
      if (cm.index >= f.defStart && cm.index <= f.bodyEnd) continue;
      const open = code.indexOf('(', cm.index);
      const ca = splitArgs(code, open);
      if (ca.close < 0 || !ca.args.length) continue;
      const a = ca.args[0].text;
      const av = evalRustLiteralOrBinding(a, bindings, cm.index);
      if (av !== null) {
        const abs = path.resolve(dirAbs, av);
        const r = relOf(root, abs);
        if (r && isSourcePath(r)) add(cm.index, r, 'file-read', 'helper');
      }
    }
  }
  const seen = new Set();
  return findings.filter(f => {
    const k = f.line + '|' + f.target + '|' + f.kind;
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

function evalRustLiteralOrBinding(arg, bindings, before) {
  const expanded = expandRust(arg, bindings, before);
  const lits = rustLiterals(expanded);
  if (lits.length === 1) return lits[0].value;
  return null;
}

// ---------------------------------------------------------------- test file discovery
function testFiles(root) {
  const out = [];
  const uiTests = path.join(root, 'ui', 'tests');
  const walk = (dir) => {
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      if (e.isDirectory()) {
        if (['fixtures', 'node_modules', 'pkg'].includes(e.name)) continue;
        walk(path.join(dir, e.name));
      } else if (JS_EXT.test(e.name)) out.push(path.join(dir, e.name));
    }
  };
  walk(uiTests);
  const cratesDir = path.join(root, 'crates');
  let crates = [];
  try { crates = fs.readdirSync(cratesDir, { withFileTypes: true }).filter(e => e.isDirectory()).map(e => e.name); } catch { /* none */ }
  for (const crate of crates) {
    const testsDir = path.join(cratesDir, crate, 'tests');
    if (!fs.existsSync(testsDir)) continue;
    const walkRs = (dir) => {
      let entries;
      try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
      for (const e of entries) {
        if (e.isDirectory()) {
          if (['fixtures', 'data', 'circuits', 'corpus', 'projects'].includes(e.name)) continue;
          walkRs(path.join(dir, e.name));
        } else if (e.name.endsWith('.rs')) out.push(path.join(dir, e.name));
      }
    };
    walkRs(testsDir);
  }
  return out.sort((a, b) => toPosix(a).localeCompare(toPosix(b)));
}

export function scan(root, opts = {}) {
  const findings = [];
  for (const file of testFiles(root)) {
    try {
      if (file.endsWith('.rs')) findings.push(...scanRustFile(root, file));
      else findings.push(...scanJsFile(root, file));
    } catch (e) {
      findings.push({ test: relOf(root, file), line: 0, target: '', kind: 'error', detail: String(e && e.message || e) });
    }
  }
  // de-duplicate and sort
  const seen = new Set();
  const uniq = findings.filter(f => {
    const k = f.test + '|' + f.line + '|' + f.target + '|' + f.kind;
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
  uniq.sort((a, b) => a.test.localeCompare(b.test) || a.line - b.line || a.target.localeCompare(b.target));
  const allow = opts.allowlist ?? loadAllowlist(opts.allowlistPath ?? DEFAULT_ALLOWLIST);
  return { findings: uniq, allow, root };
}

export function loadAllowlist(file = DEFAULT_ALLOWLIST) {
  const data = JSON.parse(fs.readFileSync(file, 'utf8'));
  return data.allow ?? [];
}

function stripSlash(s) { return s.replace(/\/+$/, ''); }

export function targetMatches(entryTarget, finding) {
  if (finding.kind === 'via-module') return entryTarget === finding.target;
  const a = stripSlash(entryTarget);
  const f = stripSlash(finding.target);
  if (!a || !f) return false;
  if (entryTarget.endsWith('/')) {
    if (finding.kind === 'dir-scan') return f === a || f.startsWith(a + '/');
    return f === a || f.startsWith(a + '/');
  }
  if (finding.kind === 'dir-scan') return a === f || a.startsWith(f + '/');
  return a === f;
}

export function judge(root, opts = {}) {
  const { findings, allow } = scan(root, opts);
  const byTest = new Map();
  for (const f of findings) {
    if (!byTest.has(f.test)) byTest.set(f.test, []);
    byTest.get(f.test).push(f);
  }
  const problems = [];
  const matched = new Set();
  const covered = [];
  for (const f of findings) {
    const entry = allow.find(e => e.test === f.test);
    if (!entry) { problems.push({ type: 'unlisted-test', finding: f }); continue; }
    const hit = (entry.targets ?? []).find(t => targetMatches(t, f));
    if (!hit) { problems.push({ type: 'unlisted-target', finding: f, entry }); continue; }
    matched.add(entry.test);
    covered.push({ finding: f, entry, via: hit });
  }
  const stale = allow.filter(e => !byTest.has(e.test));
  const unusedTargets = [];
  for (const e of allow) {
    if (!byTest.has(e.test)) continue;
    const fs_ = byTest.get(e.test);
    for (const t of e.targets ?? []) {
      if (!fs_.some(f => targetMatches(t, f))) unusedTargets.push({ entry: e, target: t });
    }
  }
  return { findings, allow, byTest, problems, stale, unusedTargets, covered };
}

function printList(allow) {
  for (const e of allow) {
    console.log(`${e.kind.padEnd(8)} ${e.test}  ->  ${(e.targets ?? []).join(', ')}`);
    console.log(`         ${e.why}`);
  }
  console.log(`${allow.length} allow-list entries`);
}

export function main(argv = process.argv.slice(2)) {
  const rootArg = argv.indexOf('--root');
  const root = rootArg >= 0 ? path.resolve(argv[rootArg + 1]) : DEFAULT_ROOT;
  const allowArg = argv.indexOf('--allowlist');
  const allowlistPath = allowArg >= 0 ? path.resolve(argv[allowArg + 1]) : DEFAULT_ALLOWLIST;
  const verbose = argv.includes('--verbose');
  const allow = loadAllowlist(allowlistPath);
  if (argv.includes('--list')) { printList(allow); return 0; }
  const result = judge(root, { allowlistPath });
  console.log(`source-read lint: ${result.findings.length} source read(s) in ${result.byTest.size} test file(s); ${result.allow.length} allow-list entries`);
  let bad = 0;
  for (const c of result.covered) {
    const f = c.finding;
    console.log(`ok   ${f.test}:${f.line}  reads ${f.target}${verbose ? `  [${c.entry.kind}: ${c.entry.why}]` : ''}`);
  }
  for (const p of result.problems) {
    bad++;
    const f = p.finding;
    if (f.kind === 'error') { console.log(`FAIL ${f.test}: ${f.detail}`); continue; }
    if (p.type === 'unlisted-test') console.log(`FAIL ${f.test}:${f.line} reads ${f.target} (${f.kind}); the test is not on the allow list`);
    else console.log(`FAIL ${f.test}:${f.line} reads ${f.target} (${f.kind}); ${p.entry.test} is allow-listed for ${(p.entry.targets ?? []).join(', ') || 'no target'}`);
  }
  for (const e of result.stale) {
    bad++;
    console.log(`FAIL allow list: ${e.test} reads no source file any more (remove it or update the entry)`);
  }
  for (const u of result.unusedTargets) {
    console.log(`note allow list: ${u.entry.test} lists ${u.target} but no read targets it`);
  }
  if (bad) {
    console.log(`source-read lint: FAIL (${result.problems.length} read(s) not allow-listed, ${result.stale.length} stale allow-list entr${result.stale.length === 1 ? 'y' : 'ies'})`);
    return 1;
  }
  console.log(`source-read lint: OK (${result.covered.length} read(s) allow-listed, 0 not allow-listed, 0 stale)`);
  return 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main();
}
