// Shared helpers for the user manual (tools/manual/build.mjs and tools/manual/content/*.mjs).
// Layout: A4, dark cover and part openers, white body pages, Barlow
// only, one orange accent used as a shape (bars, rules, pins), hairline tables, no shadows, radii 0 or 2 px, every
// colour a token on :root.
import { writeFileSync, readFileSync, existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const here = path.dirname(fileURLToPath(import.meta.url));

/** writeFileSync that tries again for up to 3 s: on Windows a file watcher or the virus scanner can hold a file it just saw
 *  change for a moment, and the write then fails with UNKNOWN / EBUSY / EPERM. */
export function writeSure(file, data) {
  for (let i = 0; ; i++) {
    try { return writeFileSync(file, data); }
    catch (e) { if (i >= 30 || !/UNKNOWN|EBUSY|EPERM|EACCES/.test(e.code ?? '')) throw e; Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100); }
  }
}
export const root = path.resolve(here, '../..');
export const outDir = path.join(root, 'docs', 'manual');
export const imgDir = path.join(outDir, 'img');
export const meta = existsSync(path.join(imgDir, 'meta.json')) ? JSON.parse(readFileSync(path.join(imgDir, 'meta.json'), 'utf8')) : {};
// the Barlow .woff2 and .ttf files: the `manual_fonts` folder in the git-ignored local-tests.txt at the repo root
export const FONTDIR = (() => {
  try {
    const l = readFileSync(path.join(root, 'local-tests.txt'), 'utf8').split(/\r?\n/).find(x => x.split('=')[0].trim() === 'manual_fonts');
    return l ? l.slice(l.indexOf('=') + 1).trim().replace(/\\/g, '/') : '';
  } catch { return ''; }
})();

export const esc = s => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const plain = s => String(s).replace(/<[^>]+>/g, '').replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&').replace(/\s+/g, ' ').trim();
const attr = s => esc(s).replace(/"/g, '&quot;');

// ------------------------------------------------------------------ figures
// Figures are numbered per chapter ("Figure 11.3"), so adding a picture never renumbers the book.
let figN = 0, chapNum = '';
export const resetFigures = (num = '') => { figN = 0; chapNum = String(num).replace(/^0/, ''); };
const nextFig = () => `Figure ${chapNum ? chapNum + '.' : ''}${++figN}`;
export const has = name => existsSync(path.join(imgDir, name + '.jpg'));
/** Crops requested by fig(..., { crop }) during assembly; build.mjs writes them to img/crop before rendering. */
export const CROPS = new Map();
const cropFile = (name, [x, y, w, h]) => {
  const file = `crop/${name}__${x}_${y}_${w}_${h}.jpg`;
  const t = meta.taken?.[name] ?? { w: 1600, h: 1000 };
  CROPS.set(file, { src: name + '.jpg', box: [x, y, w, h], frame: [t.w, t.h] });
  return file;
};
/**
 * A figure. opts: { alt, crop: [x, y, w, h] in the screenshot's CSS pixels, width: printed width in mm }.
 * A crop is printed at about 0.21 mm per CSS pixel (11 px UI text prints at 6.5 pt) up to the column width.
 * cls: '' (full width), 'narrow', 'menu', 'half', 'col' (prose column only).
 */
// Default crops (CSS pixels of the 1600 x 1000 capture): the region the text is about, so UI text prints legibly.
// Full-window shots stay only as maps (window, window-light, the cover). Re-check these after a re-capture.
const AREA = [280, 84, 1000, 890], CANVAS = [280, 84, 1000, 654], DOCK = [280, 738, 1000, 236];
const DIALOG_MODEL = [205, 115, 1190, 890], DIALOG_WIZ = [60, 48, 1480, 955], DIALOG_SYM = [120, 68, 1360, 935];
export const CROP = {
  'analysis-tran': AREA, 'analysis-ac': AREA, 'analysis-dc': AREA, 'analysis-op': AREA, 'analysis-step': AREA, 'analysis-step-ac': AREA, 'analysis-fft': AREA,
  'analysis-cursors': AREA, 'analysis-goto': AREA, 'analysis-edited': [280, 84, 1000, 580], 'analysis-notrun': [280, 84, 1000, 580], 'simulate-f5': AREA, 'split-crossprobe': AREA, 'live-run': AREA, logic: AREA, 'ai-presence': AREA,
  hierarchy: CANVAS, 'bode-dock': DOCK, 'fft-dock': DOCK,
  'model-library': DIALOG_MODEL, 'model-quick': DIALOG_MODEL, 'model-advanced': DIALOG_MODEL, 'model-params-search': DIALOG_MODEL, 'model-preview': DIALOG_MODEL,
  'wizard-1': DIALOG_WIZ, 'wizard-3': DIALOG_WIZ, 'wizard-4': DIALOG_WIZ, 'wizard-5': DIALOG_WIZ, 'wizard-6': DIALOG_WIZ, 'wizard-7': DIALOG_WIZ,
  'symbol-editor': DIALOG_SYM, 'symbol-pins': DIALOG_SYM, 'console-code': [280, 84, 1320, 890],
  placing: [290, 250, 960, 280], 'voltage-colours': [290, 250, 990, 330], 'context-menu': [700, 280, 600, 450], 'scope-menu': [740, 620, 480, 375],
  overview: [700, 400, 580, 340], palette: [470, 130, 640, 600], examples: [280, 84, 800, 880], 'my-parts': [0, 84, 280, 890],
  'import-report': [380, 280, 830, 440], 'import-cir': [390, 180, 820, 640], 'import-multisim': [390, 120, 820, 760], 'import-altium': [390, 120, 820, 760], 'bypass-canvas': [400, 360, 520, 340], 'analysis-step-corners': AREA, 'analysis-step-temp': AREA, 'export-image': [300, 170, 1000, 660], about: [530, 305, 540, 390], 'export-netlist': [180, 120, 1240, 760],
  'tol-ac': [0, 0, 1000, 740], 'tol-worst': [0, 0, 1000, 760], 'meas-ac': [0, 0, 1000, 890], 'fit-y': [0, 180, 1000, 244], 'console-filter': [280, 185, 1000, 239], 'diag-tab': [280, 185, 1000, 239],
  'key-figures': DIALOG_MODEL, 'share-dialog': [470, 265, 660, 475], 'long-run-notice': [0, 0, 1000, 230],
  'mcu-blink-run': AREA, 'mcu-uart-run': AREA, 'mcu-warn-float': AREA, 'mcu-warn-i2c': AREA, 'insp-presets': [1280, 84, 320, 640],
};
export const fig = (name, caption, cls = '', opts = {}) => {
  if (opts.crop === undefined && CROP[name]) opts = { ...opts, crop: CROP[name] };
  // a dialog captured on its own (setup-*): printed at the usual 0.21 mm per CSS pixel, from the size the capture recorded
  if (/^setup-/.test(name) && opts.width === undefined && meta.taken?.[name]) opts = { ...opts, width: Math.min(174, Math.max(70, Math.round(meta.taken[name].w * 0.21))) };
  if (opts.crop === false) opts = { ...opts, crop: undefined };
  if (!has(name)) return `<div class="adm caution"><span class="sig">Missing</span> Picture ${esc(name)}. Run tools/manual/capture.mjs.</div>`;
  const src = opts.crop ? cropFile(name, opts.crop) : name + '.jpg';
  const w = opts.width ?? (opts.crop ? Math.min(174, Math.max(70, Math.round(opts.crop[2] * 0.21))) : null);
  const alt = (opts.alt ?? plain(caption)).slice(0, 155);
  return `<figure class="${cls}"${w ? ` style="max-width:${w}mm"` : ''}><img src="img/${src}" alt="${attr(alt)}"><figcaption><span class="fn">${nextFig()}</span><span>${caption}</span></figcaption></figure>`;
};
export const pair = (a, ca, b, cb, oa = {}, ob = {}) => `<div class="g2">${fig(a, ca, 'half', oa)}${fig(b, cb, 'half', ob)}</div>`;
/** A figure with numbered pins. marks: HTML of <span class="pin" style="left:..%;top:..%">n</span>. */
export const callout = (img, marks, caption, opts = {}) => {
  const src = opts.crop ? cropFile(img, opts.crop) : img + '.jpg';
  const w = opts.width ?? (opts.crop ? Math.min(174, Math.max(70, Math.round(opts.crop[2] * 0.21))) : null);
  return `<figure${w ? ` style="max-width:${w}mm"` : ''}><div class="callout"><img src="img/${src}" alt="${attr((opts.alt ?? plain(caption)).slice(0, 155))}">${marks}</div><figcaption><span class="fn">${nextFig()}</span><span>${caption}</span></figcaption></figure>`;
};
/** Pins for callout(): [[n, xPercent, yPercent], ...]. */
export const pins = list => list.map(([n, x, y]) => `<span class="pin" style="left:${x}%;top:${y}%">${n}</span>`).join('');
export const pin = n => `<span class="pin inline">${n}</span>`;

// ------------------------------------------------------------------ text blocks
export const tbl = (head, rows, cls = '', caption = '') => `<table class="${[cls, rows.length <= 6 ? 'keep' : ''].filter(Boolean).join(' ')}">${caption ? `<caption>${caption}</caption>` : ''}<thead><tr>${head.map(h => `<th scope="col">${h}</th>`).join('')}</tr></thead><tbody>${rows.map(r => `<tr>${r.map(c => `<td>${c ?? ''}</td>`).join('')}</tr>`).join('')}</tbody></table>`;
/** Mouse and touch gestures look like actions, never like key caps. */
const GESTURE = /click|drag|wheel|pinch|scroll|middle|hover|tap/i;
/** A key or a chord: "Ctrl+Shift+S", alternatives separated by " / ". Gestures are passed to act(). */
export const k = s => String(s).split(' / ').map(x => {
  if (GESTURE.test(x)) return act(x);
  const parts = x === '+' ? ['+'] : x.split(/\+(?=.)/);
  return `<span class="chord">${parts.map(p => `<kbd>${esc(p)}</kbd>`).join('<span class="plus">+</span>')}</span>`;
}).join(' or ');
/** A mouse gesture: Right-click, Double-click, Drag from a pin. */
export const act = s => `<span class="act">${esc(s)}</span>`;
/** A menu path: m('File', 'Save as') prints File › Save as. */
export const m = (...p) => `<span class="menu">${p.map(x => `<b>${x}</b>`).join('<span class="sep">›</span>')}</span>`;
/** Callouts. level: note (worth noticing), tip (saves time), caution (wrong result or lost work), warning (hardware). */
export const adm = (level, title, body) => `<div class="adm ${level}"><span class="sig">${level}</span>${title ? `<span class="t">${title}</span> ` : ''}${body}</div>`;
export const note = (title, body) => adm('note', title, body);
export const tip = (title, body) => adm('tip', title, body);
export const caution = (title, body) => adm('caution', title, body);
/** "You should see" line inside a step. */
export const see = s => `<span class="see"><span class="lbl">You should see</span><span>${s}</span></span>`;
/** "If you see" recovery line inside a step. */
export const ifsee = (what, fix) => `<span class="ifsee"><span class="lbl">If you see</span><span><b>${what}</b> ${fix}</span></span>`;
export const steps = items => `<ol class="steps">${items.map(i => `<li>${i}</li>`).join('')}</ol>`;
export const bullets = items => `<ul class="bul">${items.map(i => `<li>${i}</li>`).join('')}</ul>`;
export const code = s => `<pre class="code">${esc(String(s).replace(/^\n+|\s+$/g, ''))}</pre>`;
/** A table of "If your screen does not match" rows: [[what you see, what to do], ...]. */
export const recover = (rows, title = 'If your screen does not match') => `<div class="recover"><div class="rh">${title}</div>${tbl(['If you see', 'Do this'], rows, 'rec')}</div>`;
/** A worked example: a title, the steps, and what you should see. */
export const example = (title, stepsList, result) => `<div class="ex"><div class="exhead">Try it</div><div class="extitle">${title}</div>${steps(stepsList)}${result ? `<p class="exres"><span class="lbl">You should see</span>${result}</p>` : ''}</div>`;
/**
 * A task page (Part How do I...?): a goal title, one line on the result, a "Before you start" line, numbered steps,
 * the result, "If it does not work" rows and "See also" links.
 */
export const task = (title, { goal, before, steps: st, result, ifNot, seeAlso, extra = '' }) => `<div class="task">
<h3>${title}</h3>
${goal ? `<p class="goal">${goal}</p>` : ''}
${before ? `<p class="before"><span class="lbl">Before you start</span>${before}</p>` : ''}
${st ? steps(st) : ''}
${result ? `<p class="result"><span class="lbl">Result</span>${result}</p>` : ''}
${extra}
${ifNot?.length ? `<div class="ifnot"><div class="rh">If it does not work</div>${tbl(['If you see', 'Do this'], ifNot, 'rec')}</div>` : ''}
${seeAlso ? `<p class="seealso"><span class="lbl">See also</span>${seeAlso}</p>` : ''}
</div>`;
const PKEY = 'Key: the name in the circuit file, in a parameter step (<code>R1.r</code>) and for AI agents. Range: a value outside it is refused with <code>E_PARAM</code>. Value comes from: where you can set it. The All parameters tab and agents can set every parameter.';
/** Parameter table: rows of [label, key, unit, default, range, source, meaning] (any may be empty), with a column key under it. */
export const params = rows => tbl(['Parameter', 'Key', 'Unit', 'Default', 'Range', 'Value comes from', 'What it does'],
  rows.map(([l, key, u, d, r, src, mm]) => [`<b>${l}</b>`, key ? `<code class="pk">${esc(key)}</code>` : '', u ?? '', d ?? '', r ?? '', src ?? '', mm ?? '']), 'params') + `<p class="tkey">${PKEY}</p>`;
/** Field table for a dialog: rows of [field, type or choices, default, what it does]. */
export const fields = rows => tbl(['Field', 'Values', 'Default', 'What it does'], rows.map(([f, v, d, mm]) => [`<b>${f}</b>`, v ?? '', d ?? '', mm ?? '']), 'fields');
/** A cross-reference to a chapter key, or "key#Section title": a link with the page number, resolved at build time. */
export const ref = (key, label) => `{{ref:${key}${label ? '|' + label : ''}}}`;
/** Only the page number of a target, as a link. */
export const pref = key => `{{ref:${key}|@page}}`;
/** An index term. "Main>Sub" makes a sub-entry. Shows `shown` in the text. */
export const term = (t, shown = t.split('>').pop()) => `{{term:${t}|${shown}}}`;
/** An index entry that adds nothing to the text: idx('Ripple') or idx('Bode plot>reading'). */
export const idx = t => `{{term:${t}|}}`;

// ------------------------------------------------------------------ brand
const font = (w, n) => {
  const f = path.join(FONTDIR, `Barlow-${n}.woff2`);
  if (!existsSync(f)) return '';
  return `@font-face{font-family:Barlow;font-style:normal;font-weight:${w};src:url(data:font/woff2;base64,${readFileSync(f).toString('base64')}) format('woff2')}`;
};
export const FONTS = [[400, 'Regular'], [500, 'Medium'], [600, 'SemiBold'], [700, 'Bold'], [800, 'ExtraBold']].map(([w, n]) => font(w, n)).join('');
// the app's own mark (ui Menu bar): a pulse on one line, square caps, accent stroke
export const MARK = (px, stroke = '#FF6B00') => `<svg viewBox="0 0 26 26" width="${px}" height="${px}" fill="none" role="img" aria-label="BetterSPICE"><path d="M2 13 L7 13 L9 7 L13 19 L17 7 L19 13 L24 13" stroke="${stroke}" stroke-width="2.4" stroke-linecap="square"/></svg>`;

export const CSS = `
${FONTS}
:root{
  --paper:#FFFFFF; --panel:#F5F5F5; --ink:#1A1A1A; --black:#0D0D0D; --muted:#666666; --rule:#E0E0E0; --mark:#9A9A9A;
  --accent:#FF6B00; --accent-text:#BA4E00;
  --warn:#B45309; --warn-bg:#FFFBEB; --warn-line:#FBBF24;
  --danger:#D32F2F; --danger-bg:#FEF2F2; --danger-line:#FCA5A5;
  --on-dark:#FFFFFF; --on-dark-muted:#888888; --dark-rule:#2A2A2A;
  --measure:116mm;
}
@page { size:A4; margin:22mm 18mm 20mm 18mm;
  @top-left { content:"BetterSPICE  ·  User manual"; font:600 7.4pt/1 Barlow; letter-spacing:.12em; text-transform:uppercase; color:var(--muted); vertical-align:bottom; padding-bottom:2.2mm; border-bottom:.5pt solid var(--rule); }
  @bottom-left { content:"Version ${'${VERSION}'}  ·  ${'${DATE}'}"; font:600 7.4pt/1 Barlow; letter-spacing:.12em; text-transform:uppercase; color:var(--muted); vertical-align:top; padding-top:3mm; }
  @bottom-right { content:counter(page); font:700 9pt/1 Barlow; color:var(--black); vertical-align:top; padding-top:2.6mm; border-top:1.2mm solid var(--accent); width:10mm; text-align:right; }
}
@page cover { margin:0; @top-left{content:none;border:none} @bottom-left{content:none} @bottom-right{content:none;border:none} }
@page partopen { margin:0; @top-left{content:none;border:none} @bottom-left{content:none} @bottom-right{content:none;border:none} }
* { box-sizing:border-box; }
html, body { margin:0; padding:0; }
body { font-family:Barlow, sans-serif; font-size:10pt; line-height:14.4pt; color:var(--ink); background:var(--paper); -webkit-print-color-adjust:exact; print-color-adjust:exact; font-kerning:normal; }
a { color:inherit; text-decoration:none; }
a.xref { font-weight:600; border-bottom:.6pt solid var(--accent); white-space:nowrap; }
.pgref { font-weight:600; font-variant-numeric:tabular-nums; border-bottom:.6pt solid var(--accent); }
.xp { color:var(--muted); font-size:.9em; font-variant-numeric:tabular-nums; white-space:nowrap; }
h2, h1.h2 { font-size:25pt; line-height:28pt; font-weight:800; margin:0; letter-spacing:-.012em; color:var(--black); text-wrap:balance; }
h3 { font-size:12.2pt; line-height:15.6pt; font-weight:700; margin:8mm 0 2.5mm; padding-top:2.6mm; border-top:.5pt solid var(--rule); color:var(--black); break-after:avoid; max-width:150mm; }
h4 { font-size:10pt; line-height:14pt; font-weight:700; margin:5mm 0 1.5mm; color:var(--black); break-after:avoid; }
h3 .hn { display:inline-block; min-width:11mm; font-size:8pt; font-weight:600; color:var(--muted); letter-spacing:.04em; font-variant-numeric:tabular-nums; }
p { margin:0 0 5pt; max-width:var(--measure); orphans:3; widows:3; text-wrap:pretty; }
b, strong { font-weight:700; color:var(--black); }
code { font-family:Barlow, sans-serif; font-weight:600; font-size:.94em; font-variant-ligatures:none; font-feature-settings:"liga" 0, "clig" 0, "calt" 0; } /* no ligatures: "--port" stays two hyphens, never a long dash */
pre.code { font-family:Consolas, 'Cascadia Mono', monospace; /* exception to Barlow only: code needs a monospace face */ font-size:8.3pt; line-height:12.2pt; background:var(--panel); border-left:2.5pt solid var(--black); padding:2.4mm 3.2mm; margin:2mm 0 4mm; white-space:pre-wrap; word-break:break-word; break-inside:avoid; }
.dim { color:var(--muted); } .small { font-size:8.5pt; line-height:11.8pt; }
.lead { font-size:12pt; line-height:17pt; font-weight:500; color:var(--black); margin:0 0 5mm; max-width:140mm; }
.n { font-weight:600; font-variant-numeric:tabular-nums; white-space:nowrap; }
.chord { white-space:nowrap; }
kbd { display:inline-block; font:600 8.6pt/1.2 Barlow; font-variant-numeric:tabular-nums; padding:.05em .38em .02em; border:.7pt solid var(--muted); border-radius:2px; background:var(--panel); color:var(--black); white-space:nowrap; margin:0 .06em; }
.chord .plus { color:var(--muted); font-weight:400; padding:0 .04em; }
.act, .ui { font-weight:600; color:var(--black); }
.menu { font-weight:600; color:var(--black); white-space:nowrap; } .menu .sep { font-weight:400; color:var(--muted); padding:0 .25em; }
.lbl { display:inline-block; font:700 6.8pt/1 Barlow; letter-spacing:.13em; text-transform:uppercase; color:var(--muted); margin-right:2.2mm; vertical-align:.6pt; white-space:nowrap; }
section { margin-bottom:6mm; }
section.brk { break-before:page; }
/* chapter opener */
.opener { display:grid; grid-template-columns:24mm 1fr; column-gap:5mm; align-items:end; margin:0 0 6mm; padding:0 0 4mm; border-bottom:.5pt solid var(--rule); break-inside:avoid; }
.opener .eyebrow { grid-column:1/-1; display:flex; gap:4mm; align-items:baseline; font:600 7.4pt/1 Barlow; letter-spacing:.14em; text-transform:uppercase; color:var(--muted); margin-bottom:5mm; }
.opener .eyebrow b { color:var(--black); font-weight:700; }
.opener .eyebrow .kind { border:.6pt solid var(--muted); border-radius:2px; padding:.6mm 1.6mm .5mm; }
.opener .eyebrow .back { margin-left:auto; }
.opener .num { font:800 40pt/.9 Barlow; letter-spacing:-.02em; font-variant-numeric:tabular-nums; color:var(--black); }
.opener .num::after { content:""; display:block; width:14mm; height:1.4mm; background:var(--accent); margin-top:3mm; }
.opener .minitoc, .opener .facts { grid-column:1/-1; }
.minitoc { columns:2; column-gap:10mm; margin:5mm 0 0; font-size:8.8pt; line-height:12.2pt; }
.minitoc a { display:grid; grid-template-columns:11mm 1fr auto; column-gap:2mm; break-inside:avoid; padding:.5mm 0; }
.minitoc .hn { color:var(--muted); font-weight:600; font-variant-numeric:tabular-nums; }
.minitoc .pg { font-weight:600; font-variant-numeric:tabular-nums; }
/* tables */
table { border-collapse:collapse; width:100%; font-size:8.8pt; line-height:12.4pt; margin:1mm 0 4mm; }
caption.sr { position:absolute; width:1px; height:1px; overflow:hidden; clip:rect(0 0 0 0); white-space:nowrap; }
caption { caption-side:top; text-align:left; font:600 7.4pt/10pt Barlow; letter-spacing:.1em; text-transform:uppercase; color:var(--muted); padding:0 0 1.2mm; }
tr { break-inside:avoid; }
table.keep { break-inside:avoid; } /* a short table stays on one page, so its header never ends a page alone */
thead { display:table-header-group; }
th, td { text-align:left; padding:1.3mm 3mm 1.3mm 0; border-bottom:.5pt solid var(--rule); vertical-align:top; }
th { font:600 7.4pt/10pt Barlow; letter-spacing:.1em; text-transform:uppercase; color:var(--muted); border-bottom:.8pt solid var(--black); }
td:first-child { color:var(--black); }
table.params, table.fields, table.blocks, table.tpl, table.facts, table.facts4 { font-size:8.5pt; line-height:11.8pt; }
table.params td, table.fields td { padding:1mm 2.4mm 1mm 0; }
table.params { table-layout:fixed; margin-bottom:1mm; } table.params td { overflow-wrap:anywhere; }
table.params th:nth-child(1) { width:15%; } table.params th:nth-child(2) { width:11%; } table.params th:nth-child(3) { width:7%; }
table.params th:nth-child(4) { width:11%; } table.params th:nth-child(5) { width:13%; } table.params th:nth-child(6) { width:14%; } table.params th:nth-child(7) { width:29%; }
.tkey { font-size:7.6pt; line-height:10.4pt; color:var(--muted); max-width:none; margin:0 0 4mm; }
table.blocks td { padding:1mm 2.4mm 1mm 0; } table.blocks td:first-child { width:15%; } table.blocks td:nth-child(2) { width:12%; }
table.facts { margin-bottom:2mm; } table.facts td { padding:.8mm 2.4mm .8mm 0; } table.facts td:first-child { width:16%; } table.facts td:nth-child(2) { width:8%; }
table.facts4 { margin-bottom:2mm; } table.facts4 td { padding:.8mm 2.4mm .8mm 0; } table.facts4 td:first-child { width:17%; } table.facts4 td:nth-child(2) { width:38%; } table.facts4 td:nth-child(4) { width:15%; }
table.fields td:first-child { width:19%; } table.fields td:nth-child(2) { width:24%; } table.fields td:nth-child(3) { width:12%; }
table.tpl { font-size:8.2pt; line-height:11.2pt; } table.tpl td { padding:.8mm 2mm .8mm 0; }
table.tpl td:first-child { width:21%; } table.tpl td:nth-child(2) { width:11%; } table.tpl td:nth-child(3) { width:6%; } table.tpl td:nth-child(4) { width:11%; } table.tpl td:nth-child(5) { width:9%; }
table.ex2 td:first-child { width:34%; }
table.legend td:first-child { width:8mm; } table.bars td:first-child { width:28mm; white-space:nowrap; }
table.cmds td:first-child { width:38%; } table.cmds td:nth-child(2) { width:22%; white-space:nowrap; }
table.keys td, table.diag td, table.cli td { padding-top:1mm; padding-bottom:1mm; font-size:8.5pt; line-height:11.8pt; }
table.keys td:first-child { width:30%; } table.keys td:nth-child(2) { width:50%; }
table.cli td:first-child { width:42%; } table.diag td:first-child { width:28%; } table.diagaz td:first-child { width:24%; } table.diagaz td:nth-child(2) { width:13%; }
table.trouble td:first-child { width:33%; } table.trouble td:nth-child(2) { width:27%; }
table.src td { border:none; padding:1mm 4mm 1mm 0; } table.src td:first-child { width:62mm; font-weight:600; }
/* contents */
.toc .tpart { display:grid; grid-template-columns:14mm 1fr auto; font-size:8pt; font-weight:700; letter-spacing:.14em; text-transform:uppercase; color:var(--black); margin:5mm 0 1mm; padding:0 0 1.2mm; border-bottom:.8pt solid var(--black); break-after:avoid; }
.toc .tpart .pg { letter-spacing:0; }
.toc .tpart.ref { margin-top:8mm; border-bottom-width:2pt; }
.toc a.t2 { display:grid; grid-template-columns:14mm 1fr auto; font-size:9.6pt; line-height:13pt; padding:1.1mm 0; border-bottom:.5pt solid var(--rule); break-inside:avoid; }
.toc .tn { font-weight:600; color:var(--muted); font-variant-numeric:tabular-nums; }
.toc .pg { font-variant-numeric:tabular-nums; font-weight:600; text-align:right; }
.toc .kind { font-size:7pt; letter-spacing:.1em; text-transform:uppercase; color:var(--muted); margin-left:2mm; font-weight:600; }
.toccols { columns:2; column-gap:10mm; }
/* index */
.idx { columns:3; column-gap:7mm; font-size:8.3pt; line-height:11.2pt; }
.idx .il { break-after:avoid; margin:3mm 0 1mm; padding-bottom:.6mm; border-bottom:.5pt solid var(--black); font:800 11pt/1 Barlow; color:var(--black); }
.idx .e { break-inside:avoid; padding-left:3mm; text-indent:-3mm; }
.idx .e.sub { padding-left:6mm; }
.idx .pgs a { font-weight:600; font-variant-numeric:tabular-nums; color:var(--black); }
.idx .seex { font-style:italic; color:var(--muted); }
/* callouts: the signal word carries the level, colour only repeats it */
.adm { break-inside:avoid; max-width:var(--measure); margin:4mm 0; padding:2.8mm 3.6mm 3mm; background:var(--panel); border:.5pt solid var(--rule); border-left:1.4pt solid var(--black); border-radius:0 2px 2px 0; font-size:8.9pt; line-height:12.6pt; }
.adm .sig { display:inline-block; margin-right:2.2mm; padding:1mm 2.2mm .9mm; border-radius:999px; background:var(--black); color:#fff; font:700 6.6pt/1 Barlow; letter-spacing:.14em; text-transform:uppercase; vertical-align:.6pt; }
.adm .t { font-weight:700; color:var(--black); }
.adm.tip { border-left:2.2pt solid var(--accent); } .adm.tip .sig { background:var(--accent); color:var(--black); }
.adm.caution { border-left:3pt solid var(--warn); background:var(--warn-bg); border-color:var(--warn-line); border-left-color:var(--warn); } .adm.caution .sig { background:var(--warn); }
.adm.warning { border-left:3.6pt solid var(--danger); background:var(--danger-bg); border-color:var(--danger-line); border-left-color:var(--danger); } .adm.warning .sig { background:var(--danger); }
/* steps */
section.tut { counter-reset:st; } section.tut ol.steps { counter-reset:none; }
ol.steps { list-style:none; counter-reset:st; padding:0; margin:1mm 0 4mm; max-width:var(--measure); }
ol.steps > li { counter-increment:st; position:relative; padding-left:8.5mm; margin:0 0 2.4mm; break-inside:avoid; }
ol.steps > li::before { content:counter(st); position:absolute; left:0; top:.4mm; width:5.2mm; height:5.2mm; border-radius:2px; background:var(--black); color:#fff; font:700 7.8pt/5.2mm Barlow; text-align:center; font-variant-numeric:tabular-nums; }
.see, .ifsee { display:flex; align-items:baseline; margin-top:1.2mm; padding-top:1.2mm; border-top:.5pt solid var(--rule); font-size:8.9pt; line-height:12.4pt; }
.ifsee { border-top:none; padding-top:.4mm; margin-top:.6mm; }
.ifsee .lbl { color:var(--warn); }
ul.bul { margin:0 0 4mm; padding-left:4.5mm; max-width:var(--measure); } ul.bul li { margin-bottom:1.4mm; }
/* tutorials and tasks */
.task { margin:0 0 6mm; }
.task h3 { margin-top:7mm; border-top:1.4pt solid var(--black); padding-top:2.4mm; font-size:13pt; }
.goal { font-size:10.5pt; line-height:15pt; font-weight:500; color:var(--black); }
.before, .result, .seealso { font-size:9pt; line-height:12.8pt; }
.result { border-top:.5pt solid var(--rule); padding-top:1.4mm; }
.seealso a.xref { font-weight:600; }
.recover, .ifnot { max-width:var(--measure); margin:2mm 0 4mm; break-inside:avoid; }
.recover .rh, .ifnot .rh { font:700 7pt/1 Barlow; letter-spacing:.13em; text-transform:uppercase; color:var(--warn); margin:0 0 1mm; }
table.rec { font-size:8.6pt; line-height:12pt; margin:0; } table.rec th { border-bottom-color:var(--warn); } table.rec td:first-child { width:42%; }
.outcome { display:grid; grid-template-columns:1fr 1fr; gap:5mm; max-width:var(--measure); margin:2mm 0 4mm; font-size:9pt; line-height:12.8pt; }
.outcome > div { border-top:1.4pt solid var(--black); padding-top:1.6mm; }
.outcome .lbl { display:block; margin-bottom:1.2mm; }
.ex { border:.5pt solid var(--rule); border-left:2.5pt solid var(--black); padding:2.6mm 3.6mm 1.6mm; margin:4mm 0 5mm; break-inside:avoid; max-width:var(--measure); }
.exhead { font:700 6.8pt/1 Barlow; letter-spacing:.14em; text-transform:uppercase; color:var(--muted); }
.extitle { font-weight:700; color:var(--black); margin:1mm 0 2mm; }
.ex ol.steps { margin-bottom:2mm; }
.exres { font-size:8.9pt; line-height:12.4pt; border-top:.5pt solid var(--rule); padding-top:1.4mm; }
/* figures */
figure { margin:3mm 0 5mm; break-inside:avoid; }
figure img { display:block; width:100%; height:auto; border:.5pt solid var(--mark); border-radius:2px; }
figure.narrow { max-width:62%; } figure.menu img { width:auto; max-width:100%; max-height:118mm; }
figure.col { max-width:var(--measure); }
figcaption { display:flex; gap:2.5mm; margin-top:1.8mm; padding-top:1.4mm; border-top:.5pt solid var(--rule); font-size:8.5pt; line-height:11.8pt; color:var(--ink); max-width:var(--measure); }
.fn { font-weight:700; color:var(--black); letter-spacing:.02em; font-variant-numeric:tabular-nums; white-space:nowrap; }
.g2 { display:grid; grid-template-columns:1fr 1fr; gap:6mm; break-inside:avoid; }
.g2 figure { margin-bottom:3mm; }
.beside { display:grid; grid-template-columns:auto 1fr; column-gap:7mm; align-items:start; }
.beside figure { margin-top:1mm; }
.menurow { display:grid; grid-template-columns:minmax(0, 36%) 1fr; gap:5mm; align-items:start; }
.menurow .mtable table { margin-top:1mm; }
.callout { position:relative; }
.pin { position:absolute; transform:translate(-50%,-50%); width:4.6mm; height:4.6mm; border-radius:50%; background:var(--accent); color:var(--black); font:800 7.6pt/4.4mm Barlow; text-align:center; font-variant-numeric:tabular-nums; border:1.1pt solid var(--black); outline:1pt solid #fff; }
.pin.inline { position:static; transform:none; display:inline-block; vertical-align:-1mm; outline:none; }
/* part opener: a dark page, the thumb-through cue */
.partpage { page:partopen; break-before:page; width:210mm; height:296mm; overflow:hidden; margin:0; padding:30mm 22mm 22mm; background:var(--black); color:var(--on-dark); display:flex; flex-direction:column; }
.partpage .pnum { font:800 96pt/.85 Barlow; color:var(--accent); letter-spacing:-.03em; }
.partpage .pnum span { display:block; font:700 9pt/1 Barlow; letter-spacing:.2em; text-transform:uppercase; color:var(--on-dark-muted); margin-bottom:5mm; }
.partpage h1.part { font:800 38pt/41pt Barlow; letter-spacing:-.012em; margin:9mm 0 0; color:var(--on-dark); }
.partpage .rule { width:40mm; height:2.4mm; background:var(--accent); margin:8mm 0; }
.partpage p { font:500 12pt/17pt Barlow; max-width:125mm; color:var(--on-dark); margin:0; }
.partpage .plist { margin-top:auto; }
.partpage .plist a { display:grid; grid-template-columns:14mm 1fr auto; padding:2.2mm 0; border-top:.5pt solid var(--dark-rule); font-size:10.5pt; color:var(--on-dark); }
.partpage .plist.two { display:grid; grid-template-columns:1fr 1fr; grid-auto-flow:column; column-gap:8mm; }
.partpage .plist.two a { padding:1.6mm 0; font-size:9.5pt; grid-template-columns:10mm 1fr auto; }
.partpage .plist .tn, .partpage .plist .pg { color:var(--on-dark-muted); font-variant-numeric:tabular-nums; font-weight:600; }
.partpage.refdiv .pnum { font-size:60pt; color:var(--on-dark); }
/* front matter */
.front h1.h2 { margin-bottom:5mm; }
.front .kicker { font:600 7.4pt/1 Barlow; letter-spacing:.14em; text-transform:uppercase; color:var(--muted); margin-bottom:4mm; }
.doors { display:grid; grid-template-columns:1fr; gap:3.2mm; margin:3mm 0 6mm; }
.door { display:grid; grid-template-columns:58mm 1fr; column-gap:6mm; padding:3mm 4mm; border:.5pt solid var(--rule); border-left:2.5pt solid var(--black); border-radius:0 2px 2px 0; break-inside:avoid; }
.door .q { font:800 13pt/16pt Barlow; color:var(--black); }
.door .q span { display:block; font:600 7pt/1 Barlow; letter-spacing:.13em; text-transform:uppercase; color:var(--muted); margin-bottom:1.6mm; }
.door .go { font-size:9.2pt; line-height:13pt; }
.door .go > div { padding:.5mm 0; }
.door .go a.xref { border-bottom:none; white-space:normal; } .door .go > div::before { content:"→ "; color:var(--accent-text); font-weight:700; }
.door.stuck { border-left-color:var(--warn); background:var(--warn-bg); border-color:var(--warn-line); border-left-color:var(--warn); }
.howto-find { display:grid; grid-template-columns:repeat(3, 1fr); gap:5mm; font-size:8.6pt; line-height:12pt; border-top:.8pt solid var(--black); padding-top:2.4mm; }
.howto-find .hf { display:block; font-weight:700; color:var(--black); margin-bottom:1mm; }
/* quick reference card */
.card .grid { display:grid; grid-template-columns:1fr 1fr 1fr; column-gap:6mm; font-size:8.4pt; line-height:11.4pt; }
.card h4 { font:800 10pt/12pt Barlow; border-top:1.4pt solid var(--black); padding-top:1.6mm; margin:3mm 0 1.6mm; }
.card .keys { display:grid; grid-template-columns:auto 1fr; column-gap:2.5mm; row-gap:.9mm; align-items:baseline; }
.card .keys kbd { font-size:7.8pt; }
.card p { font-size:8.4pt; line-height:11.4pt; margin-bottom:1.6mm; }
.card table { font-size:8.2pt; line-height:11pt; margin-bottom:2mm; } .card td { padding:.7mm 2mm .7mm 0; }
/* task index and glossary */
table.tasks td:first-child { width:90%; } table.tasks .syn { color:var(--muted); font-size:.92em; }
dl.gloss { columns:2; column-gap:8mm; font-size:8.8pt; line-height:12.4pt; margin:0; }
dl.gloss div { break-inside:avoid; margin:0 0 2.4mm; }
dl.gloss dt { font-weight:700; color:var(--black); }
dl.gloss dd { margin:0; }
dl.gloss .gref { color:var(--muted); font-size:.92em; }
/* cover */
.cover { page:cover; break-after:page; background:var(--black); color:var(--on-dark); height:296mm; width:210mm; overflow:hidden; padding:26mm 20mm; display:flex; flex-direction:column; }
.covmark { margin-bottom:16mm; }
.covtext { flex:1; }
.covname { font-size:58pt; font-weight:800; letter-spacing:.005em; line-height:1; color:var(--on-dark); }
.covname b { color:var(--accent); font-weight:800; }
.covtag { font-size:13pt; font-weight:500; letter-spacing:.2em; text-transform:uppercase; color:var(--on-dark-muted); margin-top:7mm; }
.covshot { margin-top:14mm; border:.5pt solid var(--dark-rule); }
.covshot img { width:100%; display:block; }
.covfoot { font-size:9.5pt; color:var(--on-dark-muted); border-top:2px solid var(--accent); padding-top:5mm; line-height:1.9; }
.covfoot div:first-child { color:var(--on-dark); font-weight:600; }
.back { break-before:page; }
.backfoot { margin-top:5mm; padding-top:2.4mm; border-top:2px solid var(--accent); font-size:8.2pt; color:var(--muted); }
`;

/** Text from data files (example descriptions, datasheet hints) in the document voice: no semicolons, no em dashes. */
export const prose = s => esc(String(s ?? '').replace(/\be\.g\.,?\s*/g, 'for example ').replace(/\bi\.e\.,?\s*/g, 'that is ')).replace(/\s*;\s+(\S)/g, (_, c) => '. ' + c.toUpperCase()).replace(/\s*—\s*/g, ', ');
