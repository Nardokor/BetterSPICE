// Writes the English language pack ui/public/lang/en.json from the text inventory (inventory.mjs): every text a user
// can see, keyed by itself. It is the baseline: the app counts each pack against it, and a translator copies it and
// replaces the values. {x} stands for a part the app fills in.
//
//   node tools/text/en-pack.mjs [--out ui/public/lang/en.json] [--version 1.3.0]
//   node tools/text/en-pack.mjs --check     lists the app texts en.json lacks (exit 1) and the texts it holds that the
//                                           app no longer has. Run en-pack.mjs again to take them in.
// Beside en.json, where.json says where each text shows, for Languages > Edit texts:
//   { places: ["Toolbar.tsx · shell / SimulateGroup", ...], at: [index into places, one per text of en.json in order],
//     line: [its line in that file, one per text] }
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { isText } from './still-shown.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..', '..');
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
const OUT = path.resolve(opt('--out', path.join(repo, 'ui', 'public', 'lang', 'en.json')));
const VERSION = opt('--version', JSON.parse(fs.readFileSync(path.join(repo, 'ui', 'package.json'), 'utf8')).version);

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'bs-en-pack-'));
try {
  execFileSync(process.execPath, [path.join(here, 'inventory.mjs'), '--out', tmp, '--summary', path.join(tmp, 'summary.md')], { stdio: 'ignore' });
  // not shown in the app: the symbol docs generator, the dev page, and the agent bridge's answers (MCP only)
  const NOT_UI = /(^|\/)(editor\/symbols\/symdoc\.ts|editor\/dev\.tsx|agent\/bridge\.ts|agent\/simSummary\.ts)$/;
  const rows = JSON.parse(fs.readFileSync(path.join(tmp, 'inventory.json'), 'utf8')).filter(r => !NOT_UI.test(r.file));
  // the part categories (Place menu, library) come from data, not from code
  // (chip: the short name on the library's filter buttons, chipName in ui/src/panels/library/Library.tsx)
  const TAX = 'ui/public/catalog/taxonomy.json', chip = l => l.replace(/ and .*$/, '').split(/[,(]/)[0].trim();
  for (const f of JSON.parse(fs.readFileSync(path.join(repo, TAX), 'utf8')).families) {
    for (const text of [f.label, f.summary, ...f.subcategories.flatMap(c => [c.label, chip(c.label)])]) if (text) rows.push({ file: TAX, line: 0, text: text.replace(/\s+/g, ' ').trim(), shows: 'panels/library / Categories' });
  }
  const texts = [...new Set(rows.map(r => r.text).filter(isText))].sort((a, b) => a.localeCompare(b, 'en'));
  const pack = { _language_native: 'English', _language_english: 'English', _code: 'en', _author: 'BetterSPICE', _version: VERSION };
  for (const t of texts) pack[t] = t;
  if (args.includes('--check')) {
    const had = new Set(Object.keys(JSON.parse(fs.readFileSync(OUT, 'utf8'))).filter(k => !k.startsWith('_')));
    const now = new Set(texts), added = texts.filter(t => !had.has(t)), gone = [...had].filter(t => !now.has(t));
    for (const t of added) console.log('new  ' + t);
    for (const t of gone) console.log('gone ' + t);
    console.log(`${path.relative(repo, OUT)}: ${added.length} new, ${gone.length} gone${added.length || gone.length ? '. Run node tools/text/en-pack.mjs' : ''}`);
    process.exitCode = added.length ? 1 : 0;
  } else {
    fs.mkdirSync(path.dirname(OUT), { recursive: true });
    fs.writeFileSync(OUT, JSON.stringify(pack, null, 1) + '\n');
    // a text used in several places gets the most visible one: the app's frame (toolbar, timebase, analysis tabs, status
    // bar), then the shell, the panels, the rest
    const score = f => /\/(Toolbar|Timebase|AnalysisTabs|AnalysisView|StatusBar)\.tsx$|panels\/analysis\/fields\.ts$/.test(f) ? 0
      : /\/shell\//.test(f) ? 1 : /\/panels\//.test(f) ? 2 : 3;
    const first = new Map(), firstLine = new Map(), best = new Map();
    for (const r of rows) {
      const sc = score(r.file);
      if (best.has(r.text) && best.get(r.text) <= sc) continue;
      best.set(r.text, sc); first.set(r.text, `${r.file.split('/').pop()} · ${r.shows}`); firstLine.set(r.text, r.line ?? 0);
    }
    const places = [...new Set(texts.map(t => first.get(t)))], ix = new Map(places.map((p, i) => [p, i]));
    fs.writeFileSync(path.join(path.dirname(OUT), 'where.json'), JSON.stringify({ places, at: texts.map(t => ix.get(first.get(t))), line: texts.map(t => firstLine.get(t)) }) + '\n');
    console.log(`${texts.length} texts -> ${path.relative(repo, OUT)}`);
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
