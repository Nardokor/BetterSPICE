// Is a text a pack holds, and en.json lacks, still in the app? The inventory does not see every text the app shows: report
// and table words, example titles, brand names, composed tooltips. A pack that translates one of those keeps it. Only a
// text found nowhere in the app's source and data is gone.
//
//   isText(t)         text, not markup or a formula (en-pack.mjs uses it too)
//   stillShown(keys)  the keys that are in ui/src, the Rust crates, the desktop shell, the catalog's names, the examples
//                     index or the in-app guide. One or two words must be a whole string there ("Crystals" is not found in
//                     "Crystals and resonators"), a longer text may be part of one. A tooltip with its key ("Rotate
//                     (Space)") counts by its words. A text with {x} needs all its pieces in one file.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

// formulas and code samples ('-"Vin"*"Iin"', 'Pin("PA5", Pin.OUT)'): a quoted name next to an operator, no words
const formula = t => /"[^"]+"\s*[-+*\/^]|[-+*\/^(]\s*"[^"]+"/.test(t) && !/[A-Za-z]{3,} [A-Za-z]{3,}/.test(t.replace(/"[^"]*"/g, ''));
/** Not text: markup from SVG and HTML templates, symbol pin maps ("IN:l OUT:r GND:b"), JSON templates for agents and
 *  guide anchors ("drawing#Labels"), and _ keys (a pack's own fields). */
export const isText = t => /[A-Za-z]{2}/.test(t) && !t.startsWith('_') && !/^"_/.test(t) && !/^\s*</.test(t) && !/^([^\s:]+:[lrtb])( [^\s:]+:[lrtb])*$/.test(t)
  && !/^\{ ?"/.test(t) && !/^[a-z]+#\S/.test(t) && !formula(t);

const SKIP = new Set(['node_modules', 'pkg', 'target', 'tests', 'test', '__tests__', 'calc-site', 'examples', 'benches']);
function sources() {
  const out = [];
  const walk = (d, re) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) { if (!SKIP.has(e.name)) walk(p, re); } else if (re.test(e.name)) out.push(p); } };
  for (const [d, re] of [['ui/src', /\.(tsx?|json|html)$/], ['crates', /\.rs$/], ['src-tauri/src', /\.rs$/]]) if (fs.existsSync(path.join(repo, d))) walk(path.join(repo, d), re);
  for (const f of ['ui/index.html', 'ui/public/catalog/taxonomy.json', 'ui/public/catalog/categories.json', 'ui/public/guide/guide.json', 'examples/index.json']) if (fs.existsSync(path.join(repo, f))) out.push(path.join(repo, f));
  return out;
}
const ENT = { amp: '&', lt: '<', gt: '>', quot: '"', nbsp: ' ' };
const plain = s => s.replace(/\\u\{?([0-9a-fA-F]{4})\}?/g, (_, h) => String.fromCharCode(parseInt(h, 16))).replace(/\\(?:\r?\n\s*)/g, '').replace(/\\(["'`])/g, '$1')
  .replace(/&(amp|lt|gt|quot|nbsp);/g, (_, e) => ENT[e]).replace(/\s+/g, ' ');

/** A string starts and ends at a quote, a tag or a template part. */
const EDGE = '"\'`><}{';
const HEAD = 4;
const CHORD = / \((?:(?:Ctrl|Shift|Alt)\+)*(?:[^\s()]|F\d{1,2}|Esc|Space|Del|Enter|Tab|Home|End|PageUp|PageDown)\)$/;

export function stillShown(keys, texts = sources().map(f => plain(fs.readFileSync(f, 'utf8')))) {
  const whole = new Map(), cut = [];
  for (const k of keys) {
    if (!isText(k)) continue;
    if (k.includes('{x}')) cut.push(k);
    else { const w = k.replace(CHORD, ''); (whole.get(w) ?? whole.set(w, []).get(w)).push(k); }
  }
  // the wanted strings by their first letters, so the text is read once
  const byHead = new Map(), short = [];
  for (const w of whole.keys()) { if (w.length < HEAD) short.push(w); else { const h = w.slice(0, HEAD); (byHead.get(h) ?? byHead.set(h, []).get(h)).push(w); } }
  const found = new Set();
  const ends = (t, i) => i >= t.length || EDGE.includes(t[i]) || (t[i] === ' ' && EDGE.includes(t[i + 1] ?? '"'));
  for (const t of texts) {
    for (let i = 0; i < t.length; i++) {
      if (!EDGE.includes(t[i])) continue;
      const at = t[i + 1] === ' ' ? i + 2 : i + 1;
      for (const w of byHead.get(t.slice(at, at + HEAD)) ?? []) if (!found.has(w) && t.startsWith(w, at) && ends(t, at + w.length)) found.add(w);
      for (const w of short) if (!found.has(w) && t.startsWith(w, at) && ends(t, at + w.length)) found.add(w);
    }
  }
  const long = [...whole.keys()].filter(w => !found.has(w) && w.split(' ').length > 2);
  for (const t of texts) for (const w of long) if (!found.has(w) && t.includes(w)) found.add(w);
  const out = new Set();
  for (const w of found) for (const k of whole.get(w)) out.add(k);
  const parts = new Map(cut.map(k => [k, k.split('{x}').map(s => s.trim()).filter(s => /[A-Za-z]{2}/.test(s)).sort((a, b) => b.length - a.length)]));
  for (const t of texts) for (const k of cut) if (!out.has(k) && parts.get(k).length && parts.get(k).every(p => t.includes(p))) out.add(k);
  return out;
}
