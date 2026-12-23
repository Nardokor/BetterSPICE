// Checks a language pack against the English baseline (ui/public/lang/en.json): which texts it is missing, which it has
// that the app no longer shows (extra), and the texts whose {x} fills do not match the English.
//
//   node tools/text/pack-check.mjs <pack.json> [--en ui/public/lang/en.json] [--list missing|extra|kept|fills] [--app] [--json]
//
// Prints the counts and the coverage. --list prints every text of that kind, one per line. --json prints the whole
// result. --app looks each extra text up in the app's source and data (still-shown.mjs): one still there moves to
// `kept`, so extra holds only the texts that are gone. Exit code 1 when a text's fills do not match, else 0. A text in {x} needs as many {x} as the English. A text in
// {1} {2}... may put them in any order and leave out a fill ("is" or "are"), but not name one the English lacks.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { stillShown } from './still-shown.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..', '..');

/** The texts of a pack file: { key: value } without the _ keys, white space collapsed as the app does. */
export function packTexts(file) {
  const j = JSON.parse(fs.readFileSync(file, 'utf8').replace(/^﻿/, ''));
  if (!j || typeof j !== 'object' || Array.isArray(j)) throw new Error(`${file} is not a JSON object.`);
  const m = new Map();
  for (const [k, v] of Object.entries(j)) {
    if (k.startsWith('_') || typeof v !== 'string') continue;
    const key = k.replace(/\s+/g, ' ').trim();
    if (key) m.set(key, v.trim());
  }
  return m;
}

const fills = s => (s.match(/\{x\}/g) || []).length;
const numbered = s => (s.match(/\{[1-9]\}/g) || []).map(x => +x[1]);

/** Compare a pack with the baseline. */
export function checkPack(pack, en) {
  const missing = [], extra = [], empty = [], badFills = [];
  for (const k of en.keys()) { const v = pack.get(k); if (v === undefined) missing.push(k); else if (!v) empty.push(k); }
  for (const [k, v] of pack) {
    if (!en.has(k)) extra.push(k);
    if (!v) continue;
    const n = fills(k), nums = numbered(v);
    const ok = nums.length ? nums.every(i => i <= n) && fills(v) === 0 : fills(v) === n;
    if (!ok) badFills.push(k);
  }
  const done = en.size - missing.length - empty.length;
  return { total: en.size, done, coverage: en.size ? Math.round(1000 * done / en.size) / 10 : 100, missing, extra, empty, badFills };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args.splice(i, 2)[1] : d; };
  const enFile = opt('--en', path.join(repo, 'ui', 'public', 'lang', 'en.json'));
  const list = opt('--list', null);
  const asJson = args.includes('--json');
  const file = args.find(a => !a.startsWith('--'));
  if (!file) { console.error('Usage: node tools/text/pack-check.mjs <pack.json> [--en en.json] [--list missing|extra|kept|fills] [--app] [--json]'); process.exit(2); }
  const r = checkPack(packTexts(file), packTexts(enFile));
  if (args.includes('--app') || list === 'kept') {
    const still = stillShown(r.extra);
    r.kept = r.extra.filter(k => still.has(k));
    r.extra = r.extra.filter(k => !still.has(k));
  }
  if (asJson) console.log(JSON.stringify(r, null, 1));
  else if (list) for (const k of { missing: r.missing, extra: r.extra, kept: r.kept, fills: r.badFills, empty: r.empty }[list] ?? []) console.log(k);
  else console.log(`${path.basename(file)}: ${r.done} of ${r.total} texts (${r.coverage} %), missing ${r.missing.length}, empty ${r.empty.length}, extra ${r.extra.length}${r.kept ? `, still in the app ${r.kept.length}` : ''}, wrong fills ${r.badFills.length}`);
  process.exit(r.badFills.length ? 1 : 0);
}
