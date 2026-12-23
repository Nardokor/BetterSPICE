// Inventory of every piece of text a user can see in the BetterSPICE app (tracker T1).
//
//   node tools/text/inventory.mjs [--src <ui/src dir>] [--crates <crates dir>] [--out <dir>] [--summary <file>] [--no-rust]
//
// TSX/TS side: parsed with @babel/parser, a full TypeScript+JSX parser (the UI has TypeScript 7, which has no in-process API). No regex over source. Rust side: a small tokenizer that skips
// comments, handles string and raw-string literals, and reads the arguments of the Diag constructors.
// Writes inventory.csv + inventory.json to --out (default D:/BetterSPICE-temp/agents/IT1) and a compact markdown summary.
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..', '..');
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const SRC = path.resolve(opt('--src', path.join(repo, 'ui', 'src')));
const CRATES = path.resolve(opt('--crates', path.join(repo, 'crates')));
const OUT = path.resolve(opt('--out', 'D:/BetterSPICE-temp/agents/IT1'));
const SUMMARY = path.resolve(opt('--summary', path.join(here, 'inventory-summary.md')));
const DO_RUST = !args.includes('--no-rust');

const req = createRequire(path.join(repo, 'ui', 'package.json'));
const { parse } = req('@babel/parser');

// ---------- what is left out ----------
const EXCLUDE_DIR = new Set(['node_modules', 'dist', '__tests__', 'tests', 'test', 'e2e', 'stories', 'calc-site', '__mocks__', 'fixtures']);
const EXCLUDE_FILE = /(\.test\.|\.spec\.|\.stories\.|\.d\.ts$|testHooks\.ts$|[\\/]editor[\\/]dev\.tsx?$)/;
const walk = (dir, exts, out = []) => {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) { if (!EXCLUDE_DIR.has(e.name)) walk(p, exts, out); }
    else if (exts.some(x => e.name.endsWith(x)) && !EXCLUDE_FILE.test(p)) out.push(p);
  }
  return out;
};

// ---------- TS side ----------
// The UI's installed `typescript` is 7.x (the native compiler: no in-process createSourceFile; its AST API is marked
// unstable and talks to a child process). The parser that is installed and stable is @babel/parser (a full TypeScript + JSX
// parser, the same one the Vite React plugin uses), so the walk is over a real syntax tree, never regex over source.
const TEXT_ATTRS = { title: 'tooltip', 'aria-label': 'aria-label', placeholder: 'placeholder', alt: 'alt', label: 'label', tooltip: 'tooltip', tip: 'tooltip', 'data-tip': 'tooltip', 'aria-description': 'aria-label', summary: 'body', hint: 'hint', caption: 'label', heading: 'heading', text: 'body', message: 'body', description: 'body' };
// keys of object literals whose string values are shown to the user
const TEXT_KEYS = { label: 'label', title: 'heading', tooltip: 'tooltip', tip: 'tooltip', hint: 'hint', desc: 'body', description: 'body', text: 'body', body: 'body', summary: 'body', message: 'body', msg: 'body', placeholder: 'placeholder', caption: 'label', heading: 'heading', subtitle: 'heading', help: 'body', note: 'body', notes: 'body', detail: 'body', details: 'body', empty: 'empty-state', fix: 'diag-fix', warning: 'body', error: 'error', name: 'label', short: 'label', blurb: 'body', intro: 'body', lead: 'body', why: 'body', how: 'body', explain: 'body', explanation: 'body', question: 'body', answer: 'body', prompt: 'body', cta: 'button', button: 'button', action: 'button' };
const IDLIKE_KEYS = new Set(['name', 'text', 'message', 'msg', 'prompt', 'action', 'button', 'error', 'warning', 'fix', 'short', 'help', 'detail', 'details', 'lead', 'how', 'why', 'note']);
const CALLS = { showToast: 'toast', toast: 'toast', notify: 'toast', setStatus: 'status', setNotice: 'status', setBanner: 'status', confirm: 'dialog', alert: 'dialog', prompt: 'dialog', askConfirm: 'dialog', confirmDialog: 'dialog', showMessage: 'dialog', showError: 'error', reportError: 'error', pushDiag: 'diag-message' };
const JSX_SURFACE = { button: 'button', a: 'link', h1: 'heading', h2: 'heading', h3: 'heading', h4: 'heading', h5: 'heading', h6: 'heading', label: 'label', legend: 'heading', summary: 'heading', option: 'option', th: 'table-head', td: 'table-cell', title: 'heading', text: 'svg-text', tspan: 'svg-text', figcaption: 'label' };
const SKIP_ATTRS = new Set(['className', 'class', 'id', 'key', 'ref', 'style', 'href', 'src', 'type', 'role', 'name', 'value', 'for', 'htmlFor', 'd', 'fill', 'stroke', 'viewBox', 'transform', 'points', 'xmlns', 'target', 'rel', 'inputMode', 'pattern', 'autoComplete', 'width', 'height', 'x', 'y']);
const SELECTOR_CALLS = new Set(['querySelector', 'querySelectorAll', 'closest', 'matches', 'getAttribute', 'setAttribute', 'removeAttribute', 'hasAttribute', 'getElementById', 'add', 'remove', 'toggle', 'contains', 'addEventListener', 'removeEventListener', 'getItem', 'setItem', 'removeItem', 'getComputedStyle', 'getPropertyValue', 'setProperty', 'emit', 'on', 'off', 'fetch', 'import', 'require', 'invoke', 'postMessage', 'indexOf', 'includes', 'startsWith', 'endsWith', 'test', 'exec', 'match', 'split', 'join', 'replace', 'replaceAll', 'RegExp', 'dispatchEvent', 'CustomEvent', 'Event', 'localeCompare', 'createElement', 'createElementNS', 'matchMedia', 'open', 'has', 'get', 'set', 'delete', 'padStart', 'padEnd', 'repeat']);

const norm = s => s.replace(/\s+/g, ' ').trim();
const hasLetters = s => /[A-Za-zÀ-ɏͰ-Ͽ]{2}/.test(s) || /^[A-Za-z]$/.test(s.trim());
const idLike = s => (/^[a-z0-9_]+([.:/_-][a-z0-9_]+)*$/.test(s) && /[._:/-]/.test(s)) || (/^[a-z][a-z0-9]*$/.test(s) && s.length > 12) || /^[a-z]+[A-Z]\w*$/.test(s);
const cssLike = s => /^[.#[][\w-]/.test(s) || (/[;{]\s*$/.test(s) && !/\{x\}$/.test(s)) || /^\s*[\w-]+\s*:\s*[^ ]+;/.test(s) || /^(\d|-)[\d.]*(px|em|rem|%|s|ms)?$/.test(s) || /^#[0-9a-f]{3,8}$/i.test(s) || (/^[Mm][\d\s.,-]+[A-Za-z]/.test(s) && !/[a-z]{3}/.test(s));
const jsxSurf = t => Object.hasOwn(JSX_SURFACE, t) ? JSX_SURFACE[t] : undefined;
const isStrNode = x => x && (x.type === 'StringLiteral' || x.type === 'TemplateLiteral');
const isStrConcat = x => isStrNode(x) || (x && x.type === 'BinaryExpression' && x.operator === '+' && (isStrConcat(x.left) || isStrConcat(x.right)));
const unwrap = n => { while (n && ['ParenthesizedExpression', 'TSAsExpression', 'TSNonNullExpression', 'TSSatisfiesExpression', 'TSTypeAssertion'].includes(n.type)) n = n.expression; return n; };

const usedNodes = [];
/** The static text(s) of an expression: string literals, templates ({x} for every ${...}), a + b chains, a ? b : c. */
function texts(n) {
  n = unwrap(n);
  if (!n) return [];
  switch (n.type) {
    case 'StringLiteral': usedNodes.push(n); return [n.value];
    case 'TemplateLiteral': { usedNodes.push(n); let s = ''; n.quasis.forEach((q, i) => { s += q.value.cooked ?? q.value.raw; if (i < n.expressions.length) s += '{x}'; }); return [s]; }
    case 'ConditionalExpression': return [...texts(n.consequent), ...texts(n.alternate)];
    case 'BinaryExpression': {
      if (n.operator !== '+' || !isStrConcat(n)) return [];
      const a = texts(n.left), b = texts(n.right);
      const A = a.length ? a : ['{x}'], B = b.length ? b : ['{x}'];
      if (A.length * B.length > 8) return [...a, ...b];
      const out = []; for (const x of A) for (const y of B) out.push(x + y); return out;
    }
    case 'LogicalExpression': return [...texts(n.left), ...texts(n.right)];
    case 'ArrayExpression': return n.elements.flatMap(texts);
    default: return [];
  }
}
const calleeName = c => { const e = c.callee; return e.type === 'Identifier' ? e.name : e.type === 'MemberExpression' && !e.computed && e.property.type === 'Identifier' ? e.property.name : ''; };
const calleeRoot = c => { let e = c.callee; while (e.type === 'MemberExpression') e = e.object; return e.type === 'Identifier' ? e.name : ''; };
const jsxName = n => n.type === 'JSXIdentifier' ? n.name : n.type === 'JSXMemberExpression' ? jsxName(n.object) + '.' + n.property.name : n.type === 'JSXNamespacedName' ? n.namespace.name + ':' + n.name.name : '';
const attrName = a => jsxName(a.name);

function areaOf(relInSrc) {
  const parts = relInSrc.split('/');
  if (parts.length === 1) return 'app';
  if (parts[0] === 'panels' && parts.length > 2) return `panels/${parts[1]}`;
  return parts[0];
}

function scanTs(file, rows) {
  const code = fs.readFileSync(file, 'utf8');
  const ast = parse(code, { sourceType: 'module', plugins: ['typescript', 'jsx', 'decorators-legacy'], errorRecovery: true, sourceFilename: file });
  const rel = path.relative(path.dirname(SRC), file).replace(/\\/g, '/');
  const area = areaOf(path.relative(SRC, file).replace(/\\/g, '/'));
  const seen = new Set();
  const menuFile = /MenuBar|commands\.ts|coreCommands|Palette/.test(file);
  const parents = new Map();
  const whereOf = n => {
    for (let p = n; p; p = parents.get(p)) {
      if ((p.type === 'FunctionDeclaration' || p.type === 'ClassDeclaration') && p.id && /^[A-Z]/.test(p.id.name)) return p.id.name;
      if (p.type === 'VariableDeclarator' && p.id.type === 'Identifier' && /^[A-Z]/.test(p.id.name)) return p.id.name;
    }
    for (let p = n; p; p = parents.get(p)) {
      if ((p.type === 'FunctionDeclaration' || p.type === 'VariableDeclarator') && (p.id?.name)) return p.id.name;
      if ((p.type === 'ClassMethod' || p.type === 'ObjectMethod') && p.key?.name) return p.key.name;
    }
    return path.basename(file).replace(/\.tsx?$/, '');
  };
  const add = (n, surface, text, extra = {}) => {
    const t = norm(text);
    if (!t || !hasLetters(t)) return;
    rows.push({ file: rel, line: n.loc.start.line, surface, text: t, shows: `${area} / ${whereOf(n)}`, area, side: 'ui', ...extra });
  };
  const children = n => { const out = []; for (const k of Object.keys(n)) { if (k === 'loc' || k === 'leadingComments' || k === 'trailingComments' || k === 'innerComments' || k === 'extra') continue; const v = n[k]; if (Array.isArray(v)) { for (const c of v) if (c && typeof c.type === 'string') out.push(c); } else if (v && typeof v.type === 'string') out.push(v); } return out; };
  const link = (n, p) => { parents.set(n, p); for (const c of children(n)) link(c, n); };
  link(ast.program, null);
  const consume = n => { if (n) { seen.add(n); for (const c of children(n)) consume(c); } };
  const isDevGuard = n => n.type === 'IfStatement' && /import\.meta\.env\.DEV|__DEV__|\bDEBUG\b/.test(code.slice(n.test.start, n.test.end)) && !code.slice(n.test.start, n.test.end).trimStart().startsWith('!');
  const ancestorClass = n => {
    for (let p = parents.get(n); p; p = parents.get(p)) {
      if (p.type === 'JSXElement') {
        for (const a of p.openingElement.attributes) {
          if (a.type === 'JSXAttribute' && (attrName(a) === 'className' || attrName(a) === 'class') && a.value) return code.slice(a.value.start, a.value.end);
        }
      }
    }
    return '';
  };
  const refine = (surface, n) => {
    const cls = surface === 'body' || surface === 'heading' || surface === 'button' ? ancestorClass(n) : '';
    if (surface !== 'button' && /\bempty\b|empty-|-empty|nodata|no-data/i.test(cls)) return 'empty-state';
    if (/statusbar|status-bar|\bstatus\b/i.test(cls) || /StatusBar/.test(file)) return 'status-bar';
    if (/menu|\bdrop\b|\bmbtn\b/i.test(cls) || (menuFile && surface === 'button')) return surface === 'button' ? 'menu' : surface;
    if (surface === 'body' && /\bhint\b|\bhelp\b/i.test(cls)) return 'hint';
    if (surface === 'body' && /\bbanner\b|\bnotice\b/i.test(cls)) return 'banner';
    if (surface === 'heading' && /\bmodal\b|\bdialog\b/i.test(cls)) return 'dialog';
    return surface;
  };
  const T = x => { usedNodes.length = 0; const r = texts(x); for (const u of usedNodes) seen.add(u); return r; };
  const strLike = x => x && (x.type === 'StringLiteral' || (x.type === 'TemplateLiteral'));

  const visit = n => {
    if (isDevGuard(n)) { consume(n.consequent); if (n.alternate) visit(n.alternate); return; }
    if (n.type === 'ImportDeclaration' || n.type === 'ExportAllDeclaration' || (n.type === 'ExportNamedDeclaration' && n.source) || /^TS/.test(n.type) && n.type !== 'TSAsExpression' && n.type !== 'TSNonNullExpression' && n.type !== 'TSSatisfiesExpression' && n.type !== 'TSTypeAssertion') { consume(n); return; }
    if (n.type === 'SwitchCase') { consume(n.test); for (const c of n.consequent) visit(c); return; }
    if (n.type === 'CallExpression' || n.type === 'OptionalCallExpression') {
      const name = calleeName(n), root = calleeRoot(n);
      if (/^(console|logger)$/.test(root)) { consume(n); return; }
      if (Object.hasOwn(CALLS, name) && root !== 'Math') {
        const a0 = n.arguments[0];
        for (const t of T(a0)) add(a0, CALLS[name], t);
      } else if (SELECTOR_CALLS.has(name)) {
        for (const a of n.arguments) if (a.type === 'StringLiteral') seen.add(a);
      }
    }
    if (n.type === 'NewExpression' && n.callee.type === 'Identifier' && n.callee.name === 'Error' && n.arguments.length) {
      const a0 = n.arguments[0];
      for (const t of T(a0)) add(a0, 'error', t);
    }
    if (n.type === 'JSXText') {
      const t = n.value.replace(/\s+/g, ' ').trim();
      if (t && hasLetters(t)) {
        let tag = '';
        const p = parents.get(n); if (p && p.type === 'JSXElement') tag = jsxName(p.openingElement.name);
        add(n, refine(jsxSurf(tag) ?? 'body', n), t, tag ? { tag } : {});
      }
      return;
    }
    if (n.type === 'JSXExpressionContainer' && n.expression.type !== 'JSXEmptyExpression') {
      const par = parents.get(n);
      if (par && (par.type === 'JSXElement' || par.type === 'JSXFragment')) {
        const e = unwrap(n.expression);
        if (['StringLiteral', 'TemplateLiteral', 'ConditionalExpression', 'BinaryExpression', 'LogicalExpression'].includes(e.type)) {
          const tag = par.type === 'JSXElement' ? jsxName(par.openingElement.name) : '';
          for (const t of T(e)) add(e, refine(jsxSurf(tag) ?? 'body', n), t, tag ? { tag } : {});
        }
      }
    }
    if (n.type === 'JSXAttribute') {
      const nm = attrName(n);
      const v = n.value;
      if (v && Object.hasOwn(TEXT_ATTRS, nm)) {
        const e = v.type === 'JSXExpressionContainer' ? v.expression : v;
        for (const t of T(e)) add(e, TEXT_ATTRS[nm], t, { prop: nm });
      } else if (v && (SKIP_ATTRS.has(nm) || /^data-/.test(nm))) consume(v);
    }
    if ((n.type === 'ObjectProperty') && !n.computed && (n.key.type === 'Identifier' || n.key.type === 'StringLiteral')) {
      const key = n.key.name ?? n.key.value;
      const sk = Object.hasOwn(TEXT_KEYS, key) ? TEXT_KEYS[key] : undefined;
      if (sk && !seen.has(n.value)) {
        for (const t of T(n.value)) {
          const s = norm(t);
          if (!s || !hasLetters(s) || cssLike(s)) continue;
          if (IDLIKE_KEYS.has(key) ? idLike(s) : (/^[a-z][a-z0-9_]*([._:/-][a-z0-9_]+)+$/.test(s))) continue;
          const inMenu = sk === 'label' && (menuFile || parents.get(n).properties.some(q => q.type === 'ObjectProperty' && q.key.name === 'menuPath'));
          add(n.value, inMenu ? 'menu' : sk, t, { key });
        }
      }
      // one-word labels in a label table (KIND_LABEL = { noise: 'Noise', pz: 'Pole-zero' }): the prose fallback needs
      // two words, so these are read here
      const obj = parents.get(n), decl = obj && parents.get(obj);
      if (!sk && obj?.type === 'ObjectExpression' && decl?.type === 'VariableDeclarator' && decl.id.type === 'Identifier'
        && /^[A-Z_]*(LABELS?|NAMES?|TITLES?)$/.test(decl.id.name) && n.value.type === 'StringLiteral' && /^[A-Z][\w-]*$/.test(n.value.value)
        && !/^[A-Z0-9_]+$/.test(n.value.value)) {
        add(n.value, 'label', n.value.value, { key });
        seen.add(n.value);
      }
    }
    // the menu bar's and the view switch's one-word names (MENUS = ['File', ...], MODES = [['split', 'Split'], ...])
    if (n.type === 'VariableDeclarator' && n.id.type === 'Identifier' && /^(MENUS|MODES)$/.test(n.id.name) && unwrap(n.init)?.type === 'ArrayExpression') {
      for (const e of unwrap(n.init).elements) {
        const v = e?.type === 'ArrayExpression' ? e.elements[e.elements.length - 1] : e;
        if (v?.type === 'StringLiteral' && /^[A-Z][a-z]+$/.test(v.value)) { add(v, 'menu', v.value); seen.add(v); }
      }
    }
    // fallback: prose in any other string literal (2+ words, sentence-like)
    if ((n.type === 'StringLiteral' || n.type === 'TemplateLiteral') && !seen.has(n)) {
      const p = parents.get(n);
      let skip = false;
      if (p.type === 'BinaryExpression' && ['===', '!==', '==', '!='].includes(p.operator)) skip = true;
      if (p.type === 'MemberExpression' && p.computed || p.type === 'JSXAttribute' || p.type === 'TaggedTemplateExpression' || p.type === 'ObjectProperty' && p.key === n || p.type === 'ObjectProperty' && p.computed || p.type === 'ImportDeclaration' || p.type === 'ClassProperty' && p.key === n) skip = true;
      if (!skip) {
        for (const t of T(n)) {
          const s = norm(t);
          if (!/\S+\s+\S+/.test(s) || !/[A-Za-z]{3}/.test(s)) continue;
          if (cssLike(s) || /=>|\bfunction\b|^\s*(const|let|var|return|import)\b/.test(s)) continue;
          if (/^[a-z][\w-]*(\s+[\w.-]+)*:\s*[\w#.(-]/.test(s) && !/[.!?]$/.test(s)) continue;
          if (s.split(' ').every(w => /^[A-Z0-9_]+$/.test(w))) continue; // a list of pin names
          if (!/^[A-Z{(·‘"'“`<]/.test(s) && !/[.!?:]$/.test(s)) continue;
          add(n, 'prose', t);
        }
        consume(n);
      }
    }
    for (const c of children(n)) visit(c);
  };
  visit(ast.program);
}

// ---------- Rust side ----------
function rustTokens(src) {
  const toks = []; let i = 0, line = 1; const n = src.length;
  while (i < n) {
    const c = src[i];
    if (c === '\n') { line++; i++; continue; }
    if (/\s/.test(c)) { i++; continue; }
    if (c === '/' && src[i + 1] === '/') { while (i < n && src[i] !== '\n') i++; continue; }
    if (c === '/' && src[i + 1] === '*') { let d = 1; i += 2; while (i < n && d) { if (src[i] === '\n') line++; if (src[i] === '/' && src[i + 1] === '*') { d++; i += 2; } else if (src[i] === '*' && src[i + 1] === '/') { d--; i += 2; } else i++; } continue; }
    const rm = /^b?r(#*)"/.exec(src.slice(i, i + 12));
    if (rm && (i === 0 || !/\w/.test(src[i - 1]))) {
      const close = '"' + rm[1]; const start = i + rm[0].length; const end = src.indexOf(close, start);
      const v = src.slice(start, end < 0 ? n : end); const l = line; line += (v.match(/\n/g) || []).length; i = (end < 0 ? n : end + close.length); toks.push({ t: 'str', v, line: l }); continue;
    }
    if (c === '"' || (c === 'b' && src[i + 1] === '"')) {
      if (c === 'b') i++;
      i++; let v = ''; const l = line;
      while (i < n && src[i] !== '"') {
        if (src[i] === '\\') {
          const e = src[i + 1];
          if (e === '\n' || e === '\r') { i += 2; if (e === '\r' && src[i] === '\n') i++; line++; while (i < n && /\s/.test(src[i])) { if (src[i] === '\n') line++; i++; } continue; }
          if (e === 'n') v += '\n'; else if (e === 't') v += '\t';
          else if (e === 'u') { const m = /^\\u\{([0-9a-fA-F]+)\}/.exec(src.slice(i, i + 12)); if (m) { v += String.fromCodePoint(parseInt(m[1], 16)); i += m[0].length; continue; } }
          else if (e === 'x') { v += String.fromCharCode(parseInt(src.slice(i + 2, i + 4), 16)); i += 4; continue; }
          else v += e;
          i += 2; continue;
        }
        if (src[i] === '\n') line++;
        v += src[i++];
      }
      i++; toks.push({ t: 'str', v, line: l }); continue;
    }
    if (c === "'") {
      const m = /^'(\\[^']*|[^\\'])'/.exec(src.slice(i, i + 14));
      if (m) { i += m[0].length; toks.push({ t: 'chr', line }); continue; }
      i++; continue;
    }
    if (/[A-Za-z_]/.test(c)) { let j = i; while (j < n && /\w/.test(src[j])) j++; toks.push({ t: 'id', v: src.slice(i, j), line }); i = j; continue; }
    if (/\d/.test(c)) { let j = i; while (j < n && /[\w.]/.test(src[j])) j++; toks.push({ t: 'num', line }); i = j; continue; }
    toks.push({ t: 'p', v: c, line }); i++;
  }
  return toks;
}
const isP = (t, v) => t && t.t === 'p' && t.v === v;
function skipTestBlocks(toks) {
  const out = []; let i = 0;
  const skipItem = j => {
    while (j < toks.length && !isP(toks[j], '{') && !isP(toks[j], ';')) j++;
    if (isP(toks[j], '{')) { let d = 0; for (; j < toks.length; j++) { if (isP(toks[j], '{')) d++; else if (isP(toks[j], '}')) { d--; if (!d) { j++; break; } } } } else j++;
    return j;
  };
  while (i < toks.length) {
    const t = toks[i];
    if (isP(t, '#') && isP(toks[i + 1], '[') && toks[i + 2]?.v === 'cfg' && isP(toks[i + 3], '(') && toks[i + 4]?.v === 'test' && isP(toks[i + 5], ')')) {
      let j = i; while (j < toks.length && !isP(toks[j], ']')) j++;
      i = skipItem(j + 1); continue;
    }
    if (isP(t, '#') && isP(toks[i + 1], '[') && toks[i + 2]?.v === 'test' && isP(toks[i + 3], ']')) { i = skipItem(i + 4); continue; }
    out.push(t); i++;
  }
  return out;
}
function splitArgs(toks, open) {
  const args = [[]]; let d = 0, j = open;
  for (; j < toks.length; j++) {
    const t = toks[j];
    if (t.t === 'p' && '([{'.includes(t.v)) { d++; if (d === 1) continue; }
    else if (t.t === 'p' && ')]}'.includes(t.v)) { d--; if (d === 0) break; }
    else if (t.t === 'p' && t.v === ',' && d === 1) { args.push([]); continue; }
    args[args.length - 1].push(t);
  }
  if (args.length && !args[args.length - 1].length) args.pop();
  return { args, end: j };
}
/** The user-visible text of one constructor argument: the first literal of format!(..) / String::from(..), all branches of an if/match. */
function argText(a) {
  const strs = a.filter(t => t.t === 'str');
  if (!strs.length) return null;
  const has = v => a.some(t => t.t === 'id' && t.v === v);
  if (has('if') || has('match')) return strs.map(s => s.v).join(' | ');
  if (has('concat') && !has('format')) return strs.map(s => s.v).join('');
  return strs[0].v;
}
const argCode = a => { const s = a.find(t => t.t === 'str'); if (s) return s.v; const ids = a.filter(t => t.t === 'id').map(t => t.v); return ids.length ? ids[ids.length - 1] : ''; };
const DIAG_CTORS = new Set(['error', 'warning', 'info', 'new']);
const holes = s => s.replace(/\{[^{}]*\}/g, '{x}');

function scanRust(file, rows) {
  const toks = skipTestBlocks(rustTokens(fs.readFileSync(file, 'utf8')));
  const rel = path.relative(path.dirname(CRATES), file).replace(/\\/g, '/');
  const crate = path.relative(CRATES, file).split(/[\\/]/)[0];
  let enclosing = '';
  for (let i = 0; i < toks.length; i++) {
    const t = toks[i];
    if (t.t === 'id' && t.v === 'fn' && toks[i + 1]?.t === 'id') enclosing = toks[i + 1].v;
    if (t.t === 'id' && t.v === 'Diag' && isP(toks[i + 1], ':') && isP(toks[i + 2], ':') && toks[i + 3]?.t === 'id' && DIAG_CTORS.has(toks[i + 3].v) && isP(toks[i + 4], '(')) {
      const ctor = toks[i + 3].v;
      const { args, end } = splitArgs(toks, i + 4);
      let sev, code, msgA, fixA;
      if (ctor === 'new') { sev = (args[0] || []).filter(x => x.t === 'id').pop()?.v?.toLowerCase(); code = argCode(args[1] || []); msgA = args[2]; fixA = null; }
      else { sev = ctor === 'warning' ? 'warning' : ctor === 'info' ? 'info' : 'error'; code = argCode(args[0] || []); msgA = args[1]; fixA = args[2]; }
      const m = msgA ? argText(msgA) : null, f = fixA ? argText(fixA) : null;
      const base = { file: rel, shows: `${crate} / ${enclosing || 'module'}`, area: crate, side: 'rust', code: code.replace(/^.*::/, ''), severity: sev || '' };
      const mline = msgA?.find(x => x.t === 'str')?.line ?? t.line;
      if (msgA) rows.push({ ...base, line: mline, surface: 'diag-message', text: m !== null ? norm(holes(m)) : '{x}', ...(m === null ? { dynamic: true } : {}) });
      if (fixA) rows.push({ ...base, line: fixA.find(x => x.t === 'str')?.line ?? t.line, surface: 'diag-fix', text: f !== null ? norm(holes(f)) : '{x}', ...(f === null ? { dynamic: true } : {}) });
      i = end;
    }
  }
}

// ---------- run ----------
const rows = [];
let nTs = 0, nRs = 0;
for (const f of walk(SRC, ['.ts', '.tsx']).sort()) { scanTs(f, rows); nTs++; }
if (DO_RUST && fs.existsSync(CRATES)) {
  const RS_SKIP = new Set(['tests', 'examples', 'benches', 'target', 'node_modules']);
  const rwalk = (d, out = []) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) { if (!RS_SKIP.has(e.name)) rwalk(p, out); } else if (e.name.endsWith('.rs') && !/(^|_)tests?\.rs$|^build\.rs$/.test(e.name)) out.push(p); } return out; };
  for (const f of rwalk(CRATES).sort()) { scanRust(f, rows); nRs++; }
}
const key = r => `${r.file}:${r.line}:${r.surface}:${r.text}`;
const uniq = new Map(); for (const r of rows) if (!uniq.has(key(r))) uniq.set(key(r), r);
const list = [...uniq.values()].sort((a, b) => (a.file < b.file ? -1 : a.file > b.file ? 1 : a.line - b.line));
list.forEach((r, i) => { r.id = 'T' + String(i + 1).padStart(5, '0'); });
const cols = ['id', 'file', 'line', 'surface', 'text', 'shows'];
const q = v => { v = String(v ?? ''); return /[",\n]/.test(v) ? '"' + v.replace(/"/g, '""') + '"' : v; };
fs.mkdirSync(OUT, { recursive: true });
fs.writeFileSync(path.join(OUT, 'inventory.json'), JSON.stringify(list.map(r => ({ id: r.id, file: r.file, line: r.line, surface: r.surface, text: r.text, shows: r.shows, area: r.area, side: r.side, ...(r.code ? { code: r.code, severity: r.severity } : {}), ...(r.prop ? { prop: r.prop } : {}), ...(r.key ? { key: r.key } : {}), ...(r.tag ? { tag: r.tag } : {}), ...(r.dynamic ? { dynamic: true } : {}) })), null, 1));
fs.writeFileSync(path.join(OUT, 'inventory.csv'), '\ufeff' + cols.join(',') + '\n' + list.map(r => cols.map(c => q(r[c])).join(',')).join('\n') + '\n');

const by = {}, bySurf = {};
for (const r of list) { (by[r.area] ??= { n: 0 }).n++; by[r.area][r.surface] = (by[r.area][r.surface] || 0) + 1; bySurf[r.surface] = (bySurf[r.surface] || 0) + 1; }
const surfaces = Object.entries(bySurf).sort((a, b) => b[1] - a[1]).map(e => e[0]);
let md = `# Text inventory summary\n\nGenerated by \`tools/text/inventory.mjs\`: ${list.length} strings from ${nTs} UI files and ${nRs} Rust files. The full lists (inventory.csv and inventory.json) are written outside the repo.\n\n## Per surface\n\n| surface | count |\n|---|---|\n` + surfaces.map(s => `| ${s} | ${bySurf[s]} |`).join('\n') + `\n\n## Per area and surface\n\n| area | total | ` + surfaces.join(' | ') + ' |\n|---|---|' + surfaces.map(() => '---').join('|') + '|\n';
for (const [a, v] of Object.entries(by).sort((x, y) => y[1].n - x[1].n)) md += `| ${a} | ${v.n} | ` + surfaces.map(s => v[s] || '').join(' | ') + ' |\n';
md += `\n## The 30 longest strings\n\n`;
const mdq = s => s.replace(/\|/g, '\\|').replace(/\n/g, ' ');
list.slice().sort((a, b) => b.text.length - a.text.length).slice(0, 30).forEach((r, i) => { md += `${i + 1}. \`${r.id}\` ${r.file}:${r.line} (${r.surface}, ${r.text.length} chars): ${mdq(r.text.length > 400 ? r.text.slice(0, 400) + '...' : r.text)}\n`; });
fs.writeFileSync(SUMMARY, md);
console.log(`${list.length} strings (${nTs} ts/tsx files, ${nRs} rust files) -> ${OUT}`);
