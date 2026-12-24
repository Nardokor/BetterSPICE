// Analysis view (mode switch): analysis kind bar, run / setup, waveform viewer with panes, cursors, Bode, FFT, OP table.
import { circuitEmpty, EMPTY_RUN } from '@/state/sim';
import { hotkeyOf } from '@/shell/commands';
import { analysisOut, popOut, dockBack } from '@/panels/scope/popout';
import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import { openDialog, viewMode, showToast, theme, docTitle } from '@/state/ui';
import * as D from '@/agent/desktop';
import { Icon } from '@/shell/icons';
import { eng } from '@/shell/format';
import { readout as readVal } from '@/shell/readDigits';
import { DigitsControl } from '@/shell/DigitsControl';
import { partNum } from '@/engine/format';
import { downloadText, csvField, saveUserFile } from '@/shell/files';
import { fsaAvailable } from '@/web/support';
import { WaveView, cssColour, type Pane } from './WaveView';
import { AN_DRAG, parseDrop, selTraces, plotHot, anDragging, listHover } from './waveLink';
import { SignalList, allPick, pickedNames, pickList, signalColour, MAX_PLOT, type SigItem } from './SignalList';
import { probeSignalMap, probeSignalNames, type ProbedTrace } from './probeSignals';
import { TolView } from './TolView';
import { FailView } from './FailView';
import { DerateResultView } from '../derate/DerateResult';
import { derateCsv } from '../derate/derate';
import { addToReport } from '../report/ReportDialog';
import { NoiseView } from './NoiseView';
import { PzView } from './PzView';
import { TfView } from './TfView';
import { SensView } from './SensView';
import { tfCsv } from './tfResult';
import { sensCsv } from './sensResult';
import { LoopView } from './LoopView';
import { ThdView } from './ThdView';
import { refTraces, refBode } from './reference';
import { MeasurePanel } from '@/panels/measure/MeasurePanel';
import { fmtDuration } from './estimate';
import { showPct, timeLeft } from './timeLeft';
import { ALL_BUDGET } from './tranCore';
import { liveResult } from './live';
import './live.css';
import { csvText, writeCsvPieces, CSV_ROWS } from './csvWrite';

/** 2.7 GB, 240 MB */
const fmtBytes = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : `${Math.max(1, Math.round(b / 1e3))} kB`);
import { runStep } from './runStep';
import { setParam, analysisParams, analysisKind, analysisResult, analysisBusy, analysisError, analysisErrorDiags, runStatus, runCurrentAnalysis, cancelAnalysis, hoverTrace, markTrace, extraProbes, removeExtraTraces, showAllSignals, setShowAll, lastRun, plotProbe, dropExtraTrace, references, keepReference, toggleReference, dropReference, runNotice, acceptFasterRun, keepSlowRun, preRun, confirmPreRun, fasterPreRun, cancelPreRun, thinPreRun, MEM_FACTOR, csvTestPath, csvLast, runMemory, keepLessRun, keepGoingRun } from './state';
import { memoryWarningText, fmtCount } from './runMemory';
import { TraceChip } from '@/panels/scope/TraceChip';
import { runPhase } from '@/state/runPhase';
import { TracePicker, type PickItem, type PickRow } from '@/panels/scope/TracePicker';
import { existingProbe, renameProbeInline } from '@/editor/menu';
import { OpOnSchematicToggle } from '@/editor/OpToggle';
import { tranReadoutInfo, sameCircuit } from './tranReadout';
import { placeTraces, planCustom, seedFromPlans, moveToPane, removePaneAt, type Placement, type PaneChoice } from './panes';
import { NO_PROBES_HINT, acLive } from './probed';
import { KIND_LABEL, kindInText } from './fields';
import { thdSub } from './thdRun';
/** The run button: "Run sweeps" on the THD sweeps view. */
const runWords = () => (analysisKind.value === 'thd' && thdSub.value === 'Sweeps' ? 'Run sweeps' : `Run ${kindInText(analysisKind.value)}`);
import { ScrollTabs } from '@/shell/ScrollTabs';
import { analysisProgress, analysisCount } from './engineRun';
import type { AnalysisKind, BodeResult, Series, Waves } from './types';
import { AnalysisMenu, type MenuTrace } from './AnalysisMenu';
import { anMathStore, addMathRow, dropMathRow, openMathRow, mathOnly, fftOpts } from './mathState';
import { evalRows, aliases, mathSigsOf, type Sig } from './mathExpr';
import { MathButton, MathPanel, MathFftPane, MathXyPane } from './MathPanel';
import { KickNotice } from './KickNotice';
import type { Limits } from '@/panels/scope/scale-limits';
import { applyTraceOv, planPanes, canOverlay, scaleRanges, statCols, statRows, type PanePlan, type StatCol } from './view-options';
import { anCursors, anSplit, anStacked, anCurrents, anStats, anScale, anFitY, anFitYNow, setFitY, anLimits, anHeld, anPlayhead, ovOf, setOv, setScaleMode } from './view-state';
import { windowIdx, type TraceStats } from '@/panels/scope/trace-stats';
import { rangeMinMax, interpAt } from './decimate';
import { prettyNetText } from '@/editor/netname';
import { root, doc, applyOps, probeId, setTool, onChange, topology } from '@/state/circuit';
import { partRoles, tfWhy, netByName, type RolePart } from './roles';
import { clearViews } from './viewMemory';
import { traceProbes, probeColoured } from '@/shell/adapters';
import { probeBypass } from '@/engine/probe';
/** A probe label the run has no signal for, with the reason when its part is bypassed: "I load (RL is bypassed, open)". */
function missingText(label: string): string {
  const p = doc.peek().probes.find(q => q.label === label), by = p ? probeBypass(p, doc.peek()) : null;
  return by && p ? `${label} (${p.part} is bypassed, ${by})` : label;
}
import { shownName, probeOfTrace, customName, probeByName, wordName } from '@/engine/probeName';
import { setSignalAlias } from '@/panels/measure/measure';
import { renameProbe } from '@/state/probeNames';
import { messageAndFix, summarizeEngineError } from './engineError';
import { modelDiags } from '@/state/modelDiags';
import { NotesChip, noteLines } from './NotesChip';
import { predictorNote, predictorDetail } from '@/state/predictor';
import { noticeSummary } from '@/panels/library/noticeText';

/** A failed run: a short plain summary first (what stopped, the likely cause, what to try, the Diagnostics entry's fix),
 *  the engine's full log behind "Show full log" (one line per log line, scrollable, with Copy). */
function EngineErrorBox({ message }: { message: string }) {
  const [open, setOpen] = useState(false);
  const rt = root.value;
  const s = useMemo(() => summarizeEngineError(message, rt.parts.map(p => p.id), analysisErrorDiags.value), [message, rt, analysisErrorDiags.value]);
  const dismiss = () => { analysisError.value = null; };
  // a run stopped at its memory limit (E_MEMORY): what it was heading for and the three ways out, Keep less one click away
  const mem = analysisErrorDiags.value.find(d => d.code === 'E_MEMORY');
  if (mem) {
    const probes = (doc.value.probes ?? []).length + extraProbes.value.length;
    return (
      <div class="an-error an-error-sum" role="alert" data-testid="run-memory-stop">
        <div class="an-err-main">
          <b>Simulation stopped at the memory limit:</b> <span class="an-err-title">{mem.message}</span>
          <p><i>Try:</i> a shorter stop time or a larger maximum step (Setup, F6), or Keep less: {probes
            ? `the ${probes} probed signal${probes > 1 ? 's keep' : ' keeps'} every step and the other signals are left out.`
            : 'it keeps only probed signals, and this circuit has none. Add a probe (P) on the signals you need.'}</p>
        </div>
        <div class="an-err-btns">
          {probes > 0 && <button class="btn2 sm pri" onClick={() => void keepLessRun()} data-testid="run-memory-keep-less">Keep less and run again</button>}
          <button class="btn2 sm" onClick={() => openDialog('simsetup')}>Setup</button>
          <button class="btn2 sm" onClick={dismiss}>Dismiss</button>
        </div>
      </div>
    );
  }
  const [said, fix] = messageAndFix(message, analysisErrorDiags.value, x => prettyNetText(x, rt));
  if (!s) return (
    <div class="an-error" role="alert">
      <b>Simulation failed:</b> {fix ? <span><span>{said}</span> <span>{fix}</span></span> : <span>{said}</span>}
      <button class="btn2 sm" onClick={dismiss}>Dismiss</button>
    </div>
  );
  const log = s.log ?? [message];
  const copy = () => navigator.clipboard?.writeText(log.join('\n')).then(() => showToast('Copied the engine log'), () => showToast('Could not copy to the clipboard.'));
  return (
    <div class="an-error an-error-sum" role="alert">
      <div class="an-err-main">
        <b>Simulation failed:</b> <span class="an-err-title">{prettyNetText(s.summary, rt)}</span>
        {s.cause && <p><i>Likely cause:</i> {s.cause}</p>}
        {s.tryThis && <p><i>Try:</i> {s.tryThis}</p>}
        {s.retried && <p><i>Already tried:</i> {s.retried}</p>}
        {s.fix && <p class="an-err-fix"><i>Diagnostics:</i> {s.fix}</p>}
        {open && <pre class="an-log" aria-label="Engine log">{log.join('\n')}</pre>}
      </div>
      <div class="an-err-btns">
        <button class="btn2 sm" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Hide full log' : 'Show full log'}</button>
        {open && <button class="btn2 sm" onClick={copy}>Copy log</button>}
        <button class="btn2 sm" onClick={dismiss}>Dismiss</button>
      </div>
    </div>
  );
}

/** User-facing name of a result name: a probe's trace reads as the probe's own name when it has one ("Gate drive",
 *  engine/probeName.ts), engine names of unnamed nets ("V(N@4,2)") read as the net ("V(C1 pin 2)"). */
export const prettyName = (name: string) => { const s = shownName(name, traceProbes.peek()); return s !== name ? s : wordName(prettyNetText(name, root.peek())); };

// a measurement's signal may be a probe's own name ("Output ripple"): it reads the probe's series
setSignalAlias(n => probeByName(traceProbes.peek(), n)?.label);
// the kept zooms belong to the circuit that was open
onChange(e => { if (e.kind === 'load') clearViews(); });

/** " (automatic name V OUT)" for a probe's trace with a name of its own, else "". */
const autoHint = (name: string) => { const p = probeOfTrace(name, traceProbes.peek()); return p && customName(p) ? ` (automatic name ${p.label})` : ''; };

/** `colours`: chosen trace colours by series name (the Analysis plot menu); both panes of a series share it. */
export function bodePanes(b: BodeResult, colours?: Record<string, string>): Pane[] {
  return [
    { series: b.series.map(s => ({ name: `|${s.name}|`, unit: 'dB', values: s.magDb, color: colours?.[s.name] ?? s.color ?? (s.ref ? 'var(--muted)' : undefined), ...(s.shade && !colours?.[s.name] ? { shade: s.shade } : {}), ...(s.ref ? { ref: true, ...(s.refOf ? { refOf: `|${s.refOf}|` } : {}) } : {}) })), yLabel: 'dB' },
    { series: b.series.map(s => ({ name: `∠${s.name}`, unit: '°', values: s.phaseDeg, color: colours?.[s.name] ?? s.color ?? (s.ref ? 'var(--muted)' : undefined), ...(s.shade && !colours?.[s.name] ? { shade: s.shade } : {}), ...(s.ref ? { ref: true, ...(s.refOf ? { refOf: `∠${s.refOf}` } : {}) } : {}) })), yLabel: '°' },
  ];
}

/** Loop margins of a Bode result: gain crossover (|H| = 0 dB, phase margin) and phase crossover (-180°, gain margin). */
export function bodeMargins(b: BodeResult): { fc?: number; pm?: number; f180?: number; gm?: number; corners?: number[] } | null {
  // the output's response: a series named like OUT, else the last one (the input is usually first and flat)
  const s = b.series.find(x => /out/i.test(x.name)) ?? b.series[b.series.length - 1];
  if (!s || b.f.length < 2) return null;
  const out: { fc?: number; pm?: number; f180?: number; gm?: number; corners?: number[] } = {};
  // -3 dB corners relative to the peak (filters)
  let peak = -Infinity; for (const v of s.magDb) if (v > peak) peak = v;
  const lvl = peak - 3, corners: number[] = [];
  for (let i = 1; i < b.f.length; i++) {
    const a = s.magDb[i - 1] - lvl, c = s.magDb[i] - lvl;
    if (a * c < 0) { const t = a / (a - c); corners.push(b.f[i - 1] * Math.pow(b.f[i] / b.f[i - 1], t)); }
  }
  out.corners = corners.slice(0, 2);
  const lerp = (i: number, a: ArrayLike<number>, v: number) => { const t = (v - a[i - 1]) / ((a[i] - a[i - 1]) || 1); return t; };
  for (let i = 1; i < b.f.length; i++) {
    if (out.fc === undefined && s.magDb[i - 1] >= 0 && s.magDb[i] < 0) {
      const t = lerp(i, s.magDb, 0); out.fc = b.f[i - 1] * Math.pow(b.f[i] / b.f[i - 1], t);
      out.pm = 180 + (s.phaseDeg[i - 1] + (s.phaseDeg[i] - s.phaseDeg[i - 1]) * t);
    }
    if (out.f180 === undefined && s.phaseDeg[i - 1] > -180 && s.phaseDeg[i] <= -180) {
      const t = lerp(i, s.phaseDeg, -180); out.f180 = b.f[i - 1] * Math.pow(b.f[i] / b.f[i - 1], t);
      out.gm = -(s.magDb[i - 1] + (s.magDb[i] - s.magDb[i - 1]) * t);
    }
  }
  return out;
}

/** Save a CSV: the Save dialog in the desktop app, a download in the browser (analysis plots, OP table, live scopes). */
export async function saveCsv(name: string, text: string) {
  try {
    if (D.isDesktop()) { const p = await D.saveFile(text, null, name, [{ name: 'CSV', extensions: ['csv'] }]); if (p) showToast(`Saved ${p}`); }
    else { downloadText(name, text, 'text/csv'); showToast(`Saved ${name}`); }
  } catch (e) { showToast(`Could not save ${name}: ${(e as Error).message || e}`, 6000); }
}

/** The plot as a PNG (canvas + legend): the Save dialog in the desktop app, a download in the browser. */
export function exportPlotPng(host: Element | null, kind: string) {
  const cv = host?.querySelector<HTMLCanvasElement>('canvas[aria-label="Waveform plot"]');
  if (!cv) { showToast('Nothing to export: run an analysis first.'); return; }
  // a plot squeezed to no width or height: drawImage of it would throw
  if (cv.width < 1 || cv.height < 1) { showToast('Plot too small to export. Make the Analysis pane larger.'); return; }
  // the legend strip, or the pane headers of the transient plot (1.2.0): a chip's own text is its name, without the
  // playhead value and the remove button
  const names = [...(host!.querySelectorAll('.wave-legend .lg:not(.off), .wave-pane-head .lg:not(.off)') as NodeListOf<HTMLElement>)]
    .map(e => ({ text: [...e.childNodes].filter(n => n.nodeType === Node.TEXT_NODE).map(n => n.textContent).join('').trim(), colour: getComputedStyle(e.querySelector('i')!).backgroundColor }));
  const dpr = cv.width / Math.max(1, cv.clientWidth);
  const out = document.createElement('canvas');
  const g = out.getContext('2d')!;
  // the legend wraps onto as many lines as it needs (one line cut a 36-trace parameter step's legend to its first 10, HX2-7)
  const font = `${11 * dpr}px Barlow, sans-serif`, row = 22 * dpr;
  g.font = font;
  const placed: { n: typeof names[number]; x: number; line: number }[] = [];
  { let x = 8 * dpr, line = 0;
    for (const n of names) {
      const w = 16 * dpr + g.measureText(n.text).width;
      if (x > 8 * dpr && x + w > cv.width - 8 * dpr) { x = 8 * dpr; line++; }
      placed.push({ n, x, line }); x += w + 14 * dpr;
    } }
  const lh = names.length ? row * (placed[placed.length - 1].line + 1) : 0;
  out.width = cv.width; out.height = cv.height + lh;
  g.fillStyle = getComputedStyle(document.documentElement).getPropertyValue('--scope-bg').trim() || '#fff';
  g.fillRect(0, 0, out.width, out.height);
  g.font = font; g.textBaseline = 'middle';
  const ink = getComputedStyle(document.documentElement).getPropertyValue('--text').trim() || '#222';
  for (const { n, x, line } of placed) {
    const y = row * line + row / 2;
    g.fillStyle = n.colour; g.fillRect(x, y - 4 * dpr, 12 * dpr, 8 * dpr);
    g.fillStyle = ink; g.fillText(n.text, x + 16 * dpr, y);
  }
  g.drawImage(cv, 0, lh);
  out.toBlob(async b => {
    if (!b) { showToast('Could not encode the PNG.'); return; }
    try {
      const p = await saveUserFile(`${kind}.png`, b, { name: 'PNG image', extensions: ['png'] });
      if (p) showToast(`Saved ${p}`);
    } catch (e) { showToast(`Could not save ${kind}.png: ${(e as Error).message || e}`, 6000); }
  }, 'image/png');
}

/** CSV of the samples [i0, i1) (all by default), thinned to about 200,000 rows (csvWrite.ts). */
const toCsv = csvText;

/** A CSV of more rows than CSV_ROWS in the desktop app: every row, written to the file in pieces of a few megabytes
 *  (csv_begin / csv_append), never the whole text in memory. */
async function saveCsvPieces(name: string, x: ArrayLike<number>, xName: string, cols: { name: string; values: ArrayLike<number> }[], i0: number, i1: number, path?: string, toFile = false) {
  const t0 = performance.now();
  let sink: ReturnType<typeof import('@/web/files').fileSink> | null = null;
  try {
    if (toFile) sink = (await import('@/web/files')).fileSink(name);
    if (i1 - i0 > CSV_ROWS) showToast(`Writing ${name}: ${(i1 - i0).toLocaleString('en-US')} rows`, 5000);
    const done = await writeCsvPieces(x, xName, cols, i0, i1, text => sink ? sink.begin(text) : D.csvBegin(text, name, path), (p, text, last) => sink ? sink.append(p, text, last) : D.csvAppend(p, text, last));
    if (!done) return;
    csvLast.value = { ...done, ms: performance.now() - t0 };
    showToast(`Saved ${done.path} (${done.rows.toLocaleString('en-US')} rows)`);
  } catch (e) { await sink?.abort(); showToast(`Could not save ${name}: ${(e as Error).message || e}`, 6000); }
}

/** One cell of the statistics table. */
function statCell(c: StatCol, s: TraceStats, unit: string): string {
  switch (c) {
    case 'freq': return isFinite(s.freq) ? eng(s.freq, 'Hz') : '–';
    case 'duty': return isFinite(s.duty) ? (s.duty * 100).toFixed(1) + ' %' : '–';
    default: return readVal(s[c], unit, 3);
  }
}

const STAT_HEAD: Record<StatCol, string> = { max: 'Max', min: 'Min', avg: 'Avg', rms: 'RMS', pp: 'P-P', freq: 'Freq', duty: 'Duty' };

const OP_PAGE = 300;
/** Most traces "All signals" draws at once in a Bode plot (a transient or DC run has the signal list instead, SignalList.tsx). */
const ALL_CAP = 120;
/** Operating-point table: every row (probes first), filterable; a board-sized circuit (thousands of rows) renders the
 *  first rows until asked, so the table appears at once. */
function OpTable({ rows, note }: { rows: { name: string; value: number; unit: string }[]; note?: string }) {
  const [q, setQ] = useState('');
  const [all, setAll] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const f = q.trim().toLowerCase();
  const hit = f ? rows.filter(x => x.name.toLowerCase().includes(f)) : rows;
  const show = all ? hit : hit.slice(0, OP_PAGE);
  // a row click marks its net or part on the schematic for a moment
  const pick = (name: string) => { setPicked(name); markTrace(name, () => setPicked(p => (p === name ? null : p))); };
  useEffect(() => () => hoverTrace(null), []);
  // solver residue ("-2.318 fV" on a net the circuit holds at 0) reads 0: the floor is 1e-9 of the largest value of each
  // unit in this result, as the live readouts do (QL-05); the exact value stays in the tooltip and in Copy as table
  const top: Record<string, number> = {};
  for (const x of rows) { const a = Math.abs(x.value); if (isFinite(a) && a > (top[x.unit] ?? 0)) top[x.unit] = a; }
  const shown = (x: { value: number; unit: string }) => (Math.abs(x.value) < (top[x.unit] ?? 0) * 1e-9 ? 0 : x.value);
  const copy = () => {
    const text = ['Quantity\tValue\tUnit', ...hit.map(x => `${prettyName(x.name)}\t${x.value}\t${x.unit}`)].join('\n');
    navigator.clipboard?.writeText(text).then(() => showToast(`Copied ${hit.length.toLocaleString('en-US')} rows, ready to paste into a spreadsheet`), () => showToast('Could not copy to the clipboard.'));
  };
  return (
    <div class="op-wrap">
      {note && <div class="op-more op-note" role="note">{note}</div>}
      <div class="op-tools">
        {rows.length > 12 && <input class="op-filter" type="search" placeholder={`Filter ${rows.length.toLocaleString('en-US')} values (net, part)`} aria-label="Filter the operating point" value={q} onInput={e => setQ((e.currentTarget as HTMLInputElement).value)} />}
        <button class="btn2 sm" title="Copy all filtered rows as a table" onClick={copy}>Copy as table</button>
        <OpOnSchematicToggle />
      </div>
      <table class="meas op"><thead><tr><th>Quantity</th><th>Value</th></tr></thead>
        <tbody>{show.map(row => <tr key={row.name} class={'op-row' + (picked === row.name ? ' on' : '')} title="Click to mark it on the schematic" onClick={() => pick(row.name)}><td class="m-id">{prettyName(row.name)}</td><td class="fig" title={eng(shown(row), row.unit, 4) !== eng(row.value, row.unit, 4) ? `${eng(row.value, row.unit, 7)} (solver residue)` : undefined}>{readVal(shown(row), row.unit, 4)}</td></tr>)}</tbody></table>
      {hit.length > show.length && <button class="linkbtn op-more" onClick={() => setAll(true)}>Show all {hit.length.toLocaleString('en-US')} rows</button>}
      {f && !hit.length && <div class="op-more">Nothing matches "{q}".</div>}
    </div>
  );
}

/** The open sheet's parts with their nets, for the roles of the tf and sens tables. */
function roleParts(): { parts: RolePart[]; names: Map<number, string> } {
  const d = doc.value, t = topology.value;
  return { parts: d.parts.map((p, i) => ({ id: p.id, type: p.type, nets: t.pinNets[i] ?? [], p: p.p as Record<string, unknown> | undefined })), names: t.netNames };
}
const KINDS: AnalysisKind[] = ['tran', 'ac', 'dc', 'op', 'tf', 'step', 'fft', 'thd', 'tol', 'sens', 'fail', 'derate', 'noise', 'pz', 'loop'];

export function AnalysisView({ popout }: { popout?: number } = {}) {
  if (!popout && analysisOut.value) {
    return (
      <main class="analysis" aria-label="Analysis">
        <div class="an-empty"><b>The Analysis view is in its own window</b>
          <span><button class="linkbtn" onClick={() => analysisOut.peek()?.win.focus()}>Show it</button> or <button class="linkbtn" onClick={() => { const p = analysisOut.peek(); if (p) dockBack(p.id); }}>bring it back here</button>.</span></div>
      </main>
    );
  }
  return <AnalysisBody popout={popout} />;
}

function AnalysisBody({ popout }: { popout?: number }) {
  // a Simulate transient in flight draws the run so far (live.ts) until its result comes
  const live = analysisBusy.value && analysisKind.value === 'tran' ? liveResult.value : null;
  const r0 = live ?? analysisResult.value;
  // every probed trace in its probe's colour as it is now (engine/probeName.ts): a colour changed after the run shows at once
  const prs = traceProbes.value;
  const r = useMemo(() => (r0 ? probeColoured(r0, prs, true) : r0), [r0, prs]);
  const [reset, setReset] = useState(0);
  const [zoom, setZoom] = useState<{ n: number; dir: 1 | -1 }>({ n: 0, dir: 1 });
  /** the x window the plot shows (null = the whole run), reported by the plot; statistics, the fixed scale and the CSV follow it */
  const [vis, setVis] = useState<[number, number] | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; doc: Document; only?: string } | null>(null);
  const [picker, setPicker] = useState<{ x: number; y: number; doc: Document } | null>(null);
  /** the pane group in the legend a trace name is dragged over */
  const mainRef = useRef<HTMLElement>(null);
  const limits = anLimits.value;
  const cursors = anCursors.value, split = anSplit.value, stacked = anStacked.value, overlay = anCurrents.value === 'overlay', stats = anStats.value, scaleMode = anScale.value, fitY = anFitY.value;
  const all = showAllSignals.value;
  const ok: AnalysisKind = r?.kind ?? analysisKind.value;
  const ov = ovOf(ok);
  // the transient plot's panes, arranged by the user (panes.ts); the other kinds keep their automatic layouts
  const custom = r?.kind === 'tran' && ov.panes > 0;
  const stackedEff = stacked && !custom;
  // the plot shows the probes (and cross-probed traces); "All signals" shows everything the run returned
  const pick = allPick.value, dark = theme.value === 'dark';
  // a transient or DC run in "All signals": the signal list beside the plot chooses what is drawn
  const listWaves = all && (r?.kind === 'tran' || r?.kind === 'dc') && r.waves.all ? r.waves : null;
  const listMode = !!listWaves;
  // "All signals": an engine signal a probe reads (the same samples, V(OUT) of probe "V OUT") is that probe's trace, under
  // the probe's name and in its colour, word for word as the scope shows it; the engine name stays its key and hint
  const sigProbe = useMemo(() => {
    if (!r || (r.kind !== 'tran' && r.kind !== 'dc') || !r.waves.all) return new Map<string, Series>();
    const probed = r.waves.series.flatMap((s): ProbedTrace[] => { const p = probeOfTrace(s.name, prs); return p && p.label === s.name ? [{ s, kind: p.kind === 'i' ? 'I' : p.kind === 'q' ? 'Q' : 'V' }] : []; });
    return probeSignalMap(r.waves.all, probed);
  }, [r, prs]);
  // what the list plots before the user picks: the engine signals of the probes (V(OUT) for probe "V OUT"), in probe order
  const probeSigs = useMemo(() => (listWaves ? probeSignalNames(listWaves.series, listWaves.all!, sigProbe) : []), [listWaves, sigProbe]);
  // waveform math: the rows of the Math panel worked out from this run (the signals the plot shows, and every saved signal)
  // a probe the user named answers to that name in an expression too (V(INP)), as it does in the live scope
  const mathProbes = traceProbes.value;
  const mathSigs = useMemo<Sig[]>(() => {
    if (r?.kind !== 'tran') return [];
    const prs = mathProbes;
    return mathSigsOf(r.waves as Parameters<typeof mathSigsOf>[0]).map(s => { const p = probeOfTrace(s.name, prs), own = p && customName(p); return own ? { ...s, shown: own } : s; });
  }, [r, mathProbes]);
  const mathRows = anMathStore.rows.value;
  const mathRes = useMemo(() => (r?.kind === 'tran' ? evalRows(mathRows, { t: r.waves.t, sigs: mathSigs, fft: fftOpts.value }) : []), [r, mathSigs, mathRows, fftOpts.value]);
  const shown = useMemo(() => {
    if (!r || r.kind === 'op') return null;
    // "All signals" on a board-sized circuit is thousands of traces (seconds per redraw, an unreadable legend):
    // the first ALL_CAP are drawn and the note says how many there are; AC leaves out nodes at the engine floor (rails)
    // the kept reference run is drawn dashed behind the plotted traces (not among "All signals")
    if (r.kind === 'ac') return { ...r.bode, series: all && r.bode.all ? r.bode.all.filter(acLive).slice(0, ALL_CAP) : [...r.bode.series, ...refBode(references.value, r)] };
    if (listWaves) {
      // in the picked order (the probes' order by default); a signal keeps the colour of its place in the run's list
      const idx = new Map(listWaves.all!.map((s, i) => [s.name, i]));
      return { ...listWaves, series: pickedNames(listWaves.all!, probeSigs, pick).slice(0, MAX_PLOT).map(n => { const i = idx.get(n)!, s = listWaves.all![i]; return s.color ? s : { ...s, color: sigProbe.get(n)?.color ?? signalColour(i, dark) }; }) };
    }
    // waveform math (mathExpr.ts): traces worked out from the run's samples, plotted like any other signal
    const dv = mathRes.filter(x => x.row.on && x.values).map(x => ({ name: x.name, unit: x.unit ?? '', values: x.values!, color: x.row.colour, own: true }));
    return { ...r.waves, series: [...r.waves.series.filter(s => !mathOnly.value.includes(s.name)), ...dv, ...refTraces(references.value, r)] };
  }, [r, all, references.value, pick, dark, sigProbe, probeSigs, mathRes, mathOnly.value]);
  /** what a trace is called in the legend: its chosen name, else the pretty engine name. A Bode series keeps its |…| / ∠… wrapper. */
  const labelOf = (name: string) => {
    const mr = mathRes.find(x => x.name === name);
    if (mr) return mr.label;
    if (r?.kind === 'ac') {
      const m = /^([|∠])(.*?)\|?$/.exec(name);
      if (m) return ov.rename[m[2]] ? (m[1] === '|' ? `|${ov.rename[m[2]]}|` : `∠${ov.rename[m[2]]}`) : prettyName(name);
    }
    return ov.rename[name] ?? prettyName(sigProbe.get(name)?.name ?? name);
  };
  const view = useMemo(() => {
    if (!r || !shown || !shown.series.length) return null;
    let x: ArrayLike<number>, xUnit: string, xLog: boolean, plans: PanePlan[], panes: Pane[], cols: { name: string; values: ArrayLike<number> }[];
    let place: Placement | null = null, paneOf: number[] | null = null;
    if (r.kind === 'ac') {
      const b = shown as BodeResult, keep = b.series.filter(s => !ov.hidden.includes(s.name) && !ov.removed.includes(s.name));
      panes = bodePanes({ ...b, series: keep }, ov.colour);
      plans = panes.map((p, i) => ({ series: p.series, key: i ? 'phase' : 'mag' }));
      x = b.f; xUnit = 'Hz'; xLog = true;
      cols = keep.flatMap(s => [{ name: (ov.rename[s.name] ?? prettyName(s.name)) + ' dB', values: s.magDb }, { name: (ov.rename[s.name] ?? prettyName(s.name)) + ' deg', values: s.phaseDeg }]);
    } else {
      const w = shown as Waves, ser = applyTraceOv(w.series, ov);
      if (r.kind === 'tran' && ov.panes > 0) {
        place = placeTraces(w.series.filter(s => !ov.removed.includes(s.name)), ov);
        const c = planCustom(ser, place, { split, overlay });
        plans = c.plans; paneOf = c.paneOf;
      } else plans = planPanes(ser, { split, stacked, overlay });
      panes = plans.map(p => ({ series: p.series, ...(p.series2 ? { series2: p.series2 } : {}), ...(p.empty ? { hint: 'Drag a trace or a signal here' } : {}) }));
      // (a long run keeps every signal as a peak-detect copy on a coarser axis of its own, Waves.allT)
      x = listMode && w.allT ? w.allT : w.t; xUnit = w.xUnit ?? 's'; xLog = !!w.xLog;
      cols = ser.map(s => ({ name: ov.rename[s.name] ?? prettyName(s.name), values: s.values }));
    }
    // all traces hidden: an empty plot stays, so the menu (right-click) can show them again
    const empty = !plans.some(p => p.series.length || p.series2?.length);
    if (!panes.length) panes = [{ series: [] }];
    else {
      // Fit Y off: Auto keeps the axis of the whole run (the finished-run form of the scope's Fit Y off)
      const rg = scaleRanges(plans, x, scaleMode === 'auto' && !fitY ? 'max' : scaleMode, vis, anHeld, r.kind + '|', rangeMinMax, limits);
      panes = panes.map((p, i) => ({ ...p, ...rg[i] }));
    }
    return { x, xUnit, xLog, panes, cols, empty, place, paneOf };
  }, [r, shown, ov, split, stacked, overlay, scaleMode, fitY, limits, scaleMode === 'fixed' || scaleMode === 'manual' ? vis : null]);
  const sigItems: SigItem[] | null = useMemo(() => listWaves ? listWaves.all!.map(s => ({ name: s.name, label: labelOf(s.name), unit: s.unit, values: s.values })) : null, [listWaves, ov.rename, sigProbe, prs]);
  const allCount = r && r.kind !== 'op' ? (r.kind === 'ac' ? r.bode.all?.filter(acLive).length : r.waves.all?.length) : undefined;
  // only a result that kept every signal (all runs do now; an older one may not): the switch never starts a run
  const canAll = !!r && (((r.kind === 'tran' || r.kind === 'dc') && !!r.waves.all) || (r.kind === 'ac' && !!r.bode.all));

  // traces the arrangement placed by its rule (new in a run, the "+" list or a probe) keep that pane: a later move of others cannot shift them
  const fresh = view?.place?.fresh, nPanes = view?.place?.n ?? 0;
  useEffect(() => {
    if (!fresh || !Object.keys(fresh).length) return;
    const o = ovOf('tran');
    if (o.panes > 0) setOv('tran', { pane: { ...o.pane, ...fresh }, panes: Math.max(o.panes, nPanes) });
  }, [fresh]);

  // the zoom is kept per tab and per way of showing it (viewMemory.ts): another tab, view or layout and back shows it as left
  const viewKey = `${ok}|${popout ? 'popout' : viewMode.value}|${ok === 'ac' ? '' : custom ? 'charts' : `${split ? 'unit' : 'one'}${stackedEff ? '-trace' : ''}${overlay ? '-over' : ''}`}`;

  // exports what the plot shows: the plotted traces under their chosen names, the zoomed window
  const exportCsv = () => {
    if (!r || !view || r.kind === 'op' || live) return;
    const [i0, i1] = windowIdx(view.x, vis);
    const name = r.kind === 'ac' ? 'bode.csv' : `${r.kind}.csv`, xName = r.kind === 'ac' ? 'f' : r.waves.xUnit ?? 'x';
    // the desktop app writes a long run whole, in pieces; the browser (and a short run) as before
    const test = csvTestPath.peek() ?? undefined;
    if (D.isDesktop() && (i1 - i0 > CSV_ROWS || test)) { void saveCsvPieces(name, view.x, xName, view.cols, i0, i1, test); return; }
    // the hosted web app in Chromium: every row, streamed to a file picked with the Save picker (web/files.ts fileSink)
    if (fsaAvailable() && i1 - i0 > CSV_ROWS) { void saveCsvPieces(name, view.x, xName, view.cols, i0, i1, undefined, true); return; }
    saveCsv(name, toCsv(view.x, xName, view.cols, i0, i1));
  };
  const exportOpCsv = () => { if (r?.kind === 'op') saveCsv('operating-point.csv', ['Quantity,Value,Unit', ...r.op.rows.map(x => [csvField(prettyName(x.name)), x.value, x.unit].join(','))].join('\n')); };
  const exportPng = () => exportPlotPng(mainRef.current, r?.kind ?? 'plot');
  const resetZoom = () => { setReset(k => k + 1); setVis(null); anHeld.clear(); };
  const zoomBy = (dir: 1 | -1) => setZoom(z => ({ n: z.n + 1, dir }));

  // the plot menu: the traces of this kind, and what a click on each does
  const probeNames = new Set([...doc.value.probes.map(p => p.label), ...extraProbes.value.map(p => p.label)]);
  const fftBase = (name: string) => name.replace(/ · .*$/, '');
  // the FFT analysis runs the circuit as it is: a step trace whose value is not the part's present one ("V out · R1.r =
  // 5000" while R1 is 50 k) would get the spectrum of another circuit, so it says how to get its own instead
  const stepOff = (name: string): string | null => {
    const m = / · ([^ .]+)\.(\S+) = (\S+)$/.exec(name);
    if (!m) return null;
    const part = root.value.parts.find(p => p.id === m[1]), now = partNum(part?.p?.[m[2]], NaN, part?.type, m[2]); // (a text "10k" is 10000, as the engine reads it)
    return now === Number(m[3]) ? null : `FFT runs the circuit as it is, ${m[1]}.${m[2]} = ${part?.p?.[m[2]] ?? '?'}. Set ${m[1]}.${m[2]} to ${m[3]} first for this trace's spectrum`;
  };
  const canFft = (name: string) => !!r && ((r.kind === 'tran' && r.waves.series.some(s => s.name === name)) || (r.kind === 'step' && probeNames.has(fftBase(name)) && !stepOff(name)));
  // the panes of the transient plot: which pane each trace is in, and the arrangement as it is now (the automatic layout's
  // panes are numbered by their order on the plot, so the first move out of it keeps what the plot showed)
  const isTran = r?.kind === 'tran';
  const paneIdxOf = (name: string): number | undefined => {
    if (!view) return undefined;
    if (view.place) return view.place.of[name];
    const k = view.panes.findIndex(p => [...p.series, ...(p.series2 ?? [])].some(s => s.name === name));
    return k >= 0 ? k : undefined;
  };
  const paneCount = view ? (view.place ? view.place.n : Math.max(1, view.panes.length)) : 1;
  const autoPlans = () => planPanes(applyTraceOv((shown as Waves).series, ov), { split, stacked, overlay });
  const choiceNow = (): PaneChoice => (view?.place ? { panes: view.place.n, pane: { ...ov.pane, ...view.place.of } } : seedFromPlans(autoPlans()));
  const setChoice = (c: PaneChoice) => setOv(ok, { panes: c.panes, pane: c.pane });
  const paneActions = isTran && shown ? {
    addPane: () => { const c = choiceNow(); setChoice({ ...c, panes: c.panes + 1 }); },
    autoPanes: () => setOv(ok, { panes: 0 }),
    removePane: (k: number) => setChoice(removePaneAt(choiceNow(), k)),
    moveToPane: (n: string, k: number) => setChoice(moveToPane(choiceNow(), n, k)),
  } : {};
  /** Names dropped on chart `k` (past the last chart makes a new one): from a legend chip or the signal list. A signal that is not plotted yet is plotted. */
  const dropNames = (data: string, k: number) => {
    const names = parseDrop(data);
    if (!names.length || !isTran) return;
    const c0 = choiceNow();
    let c = c0;
    for (const n of names) c = moveToPane(c, n, k);
    // a chart this drop left without a trace goes (one that was empty before stays: it was made on purpose)
    const vis = [...new Set([...chipSeries.map(x => x.name), ...names])];
    const used = (ch: PaneChoice) => new Set(vis.map(n => ch.pane[n]).filter(q => q !== undefined));
    const was = used(c0), now = used(c);
    for (let q = c.panes - 1; q >= 0; q--) if (was.has(q) && !now.has(q) && c.panes > 1) c = removePaneAt(c, q);
    if (listWaves) {
      const on = pickedNames(listWaves.all!, probeSigs, pick), add = names.filter(n => !on.includes(n));
      if (add.length) allPick.value = pickList(listWaves.all!, [...on, ...add]);
    }
    setChoice(c);
  };
  /** Take traces off the plot (the chip's x, Delete, Remove in the menu, a list row untick). A chart left with no trace goes too. */
  const removeNames = (names: string[]) => {
    const gone = new Set(names);
    if (listWaves) {
      allPick.value = pickedNames(listWaves.all!, probeSigs, pick).filter(n => !gone.has(n));
    } else {
      const add = names.filter(n => !dropExtraTrace(n));
      if (add.length) setOv(ok, { removed: [...ov.removed, ...add] });
    }
    selTraces.value = selTraces.peek().filter(n => !gone.has(n));
    if (custom && view?.place) {
      const occ = new Set<number>();
      for (const [n, k] of Object.entries(view.place.of)) if (!gone.has(n)) occ.add(k);
      const c0 = choiceNow();
      let c = c0;
      for (let k = c.panes - 1; k >= 0; k--) if (!occ.has(k) && c.panes > 1) c = removePaneAt(c, k);
      if (c.panes !== c0.panes) setChoice(c);
    }
  };
  const menuTraces: MenuTrace[] = shown ? shown.series.filter(s => !ov.removed.includes(s.name)).map(s => ({
    name: s.name, label: ov.rename[s.name] ?? prettyName(s.name), ...(mathRes.some(x => x.name === s.name) ? { math: true } : {}), unit: 'unit' in s ? s.unit : 'dB', hidden: ov.hidden.includes(s.name), colour: ov.colour[s.name] ?? '', fft: canFft(s.name),
    ...(isTran ? { pane: paneIdxOf(s.name) } : {}),
    ...(r?.kind === 'step' && stepOff(s.name) ? { fftWhy: stepOff(s.name)! } : {}),
    ...((() => { const pr = r?.kind === 'ac' ? undefined : doc.value.probes.find(p => p.label === s.name); return pr ? { onSchematic: pr.value === true } : {}; })()),
  })) : [];
  const withoutKey = (m: Record<string, string>, k: string) => { const o = { ...m }; delete o[k]; return o; };
  const menuActions = {
    toggleHidden: (n: string) => setOv(ok, { hidden: ov.hidden.includes(n) ? ov.hidden.filter(h => h !== n) : [...ov.hidden, n] }),
    // a probe's trace: the probe gets the name (every view shows it at once: engine/probeName.ts); another trace: this plot only
    rename: (n: string, to: string) => {
      const nm = to.trim(), pr = doc.peek().probes.find(p => p.label === n);
      if (pr) { renameProbe(pr, nm); if (ov.rename[n]) setOv(ok, { rename: withoutKey(ov.rename, n) }); return; }
      setOv(ok, { rename: !nm || nm === prettyName(n) ? withoutKey(ov.rename, n) : { ...ov.rename, [n]: nm } });
    },
    setColour: (n: string, c: string) => setOv(ok, { colour: c ? { ...ov.colour, [n]: c } : withoutKey(ov.colour, n) }),
    // (a trace added from the "+" list or by Alt+click leaves the run's next plots too; a circuit probe is only hidden here)
    remove: (n: string) => { const mr = mathRes.find(x => x.name === n); if (mr) { dropMathRow(anMathStore, mr.row.id); return; } removeNames([n]); },
    toggleOnSchematic: (n: string) => {
      const pr = doc.peek().probes.find(p => p.label === n);
      if (pr) applyOps({ op: 'set', id: probeId(pr), key: 'value', value: pr.value === true ? undefined : true } as any, 'user', { summary: `${n}: value ${pr.value === true ? 'hidden' : 'shown'} on the schematic` });
    },
    restore: () => setOv(ok, { removed: [] }),
    // the spectrum of a probe: the FFT analysis with that signal, run at once
    fft: (n: string) => { setParam('fft', 'signal', fftBase(n)); analysisKind.value = 'fft'; runCurrentAnalysis(); },
    setScale: setScaleMode, setFitY,
    setLimits: (l: Limits) => { anLimits.value = l; setScaleMode('manual'); },
    // (stacking is the automatic layout: it ends the user's arrangement of panes)
    setStacked: (on: boolean) => { anStacked.value = on; if (on && custom) setOv(ok, { panes: 0 }); },
    setSplit: (on: boolean) => { anSplit.value = on; },
    setOverlay: (on: boolean) => { anCurrents.value = on ? 'overlay' : 'own'; },
    setStats: (on: boolean) => { anStats.value = on; },
    setCursors: (on: boolean) => { anCursors.value = on; },
    ...paneActions,
    // waveform math: the Math panel opens with this trace filled in (or on the row of a math trace)
    ...(isTran && shown ? { addMath: (n: string) => { const sg = mathSigs.find(x => x.name === n); addMathRow(anMathStore, (sg && aliases(sg).find(q => /^[VI]\(/.test(q))) ?? n); }, editMath: (n: string) => openMathRow(anMathStore, n) } : {}),
    zoom: zoomBy, resetZoom, csv: exportCsv, png: exportPng,
  };
  const plotted = view ? view.panes.flatMap(p => [...p.series, ...(p.series2 ?? [])]) : [];
  // (with arranged panes: some pane holds exactly voltages and currents, else the right axis has nothing to do)
  const overlayable = !!view && !view.xLog && (view.place ? Array.from({ length: view.place.n }, (_, k) => canOverlay(plotted.filter(s => view.place!.of[s.name] === k))).some(Boolean) : canOverlay(plotted));
  // the transient's playhead is shared with the readouts on the schematic (tranReadout.ts); a new run starts without one
  const runT = r && r.kind !== 'ac' && r.kind !== 'op' ? r.waves.t : null;
  const lastT = useRef<unknown>(null);
  useEffect(() => { if (lastT.current && lastT.current !== runT) anPlayhead.value = null; lastT.current = runT; }, [runT]);
  const ph = isTran ? anPlayhead.value : null;
  // trace chips in the legend (hide, right-click menu, remove) for the waveform kinds; a Bode plot lists magnitude and phase
  // per trace and an FFT result is one spectrum: they keep the plain legend
  const chipKind = !!r && (r.kind === 'tran' || r.kind === 'dc' || r.kind === 'step');
  const colourOf = new Map<string, string>();
  if (view) view.panes.forEach((p, pi) => {
    p.series.forEach((x, si) => colourOf.set(x.name, cssColour(x, si + pi * 3)));
    (p.series2 ?? []).forEach((x, si) => colourOf.set(x.name, cssColour(x, p.series.length + si + pi * 3)));
  });
  const chipSeries: Series[] = chipKind && shown ? (shown as Waves).series.filter(x => !ov.removed.includes(x.name)) : [];
  // (a list with many plotted signals shows the charts without a chip per trace)
  const bigList = listMode && chipSeries.length > 24;
  const chipHover = useRef<string | null>(null);
  const chips = chipKind && !bigList ? chipSeries.map((x, k) => {
    const name = labelOf(x.name), v = ph !== null && view ? interpAt(view.x, x.values, ph) : NaN;
    return [x, <TraceChip key={x.name} math={mathRes.some(m => m.name === x.name) ? { title: `${name}: click to open its row in the Math panel`, tip: `Click to edit ${x.name}`, onClick: () => openMathRow(anMathStore, x.name) } : undefined} label={name} color={colourOf.get(x.name) ?? ov.colour[x.name] ?? `var(--tr${(k % 6) + 1})`} off={ov.hidden.includes(x.name)}
      value={isFinite(v) ? readVal(v, x.unit, 4) : undefined}
      title={`${name}${autoHint(x.name)}: click to hide or show, right-click for options${isTran ? ', drag onto a pane to move it' : ''}`} removeTitle={`Take ${name} off the plot`}
      drag={isTran ? { type: AN_DRAG, data: x.name } : undefined}
      onToggle={() => menuActions.toggleHidden(x.name)} onRemove={() => menuActions.remove(x.name)}
      onRename={doc.peek().probes.some(p => p.label === x.name) ? (e => renameProbeInline(((e.target as Node).ownerDocument ?? document).body, e.clientX, e.clientY, x.name)) : undefined}
      onMenu={e => setMenu({ x: e.clientX, y: e.clientY, doc: (e.target as Node).ownerDocument ?? document, only: x.name })}
      onEnter={() => { chipHover.current = x.name; hoverTrace(x.name); }} onLeave={() => { chipHover.current = null; hoverTrace(null); }} />] as const;
  }) : undefined;
  const paneN = view ? (view.place ? view.place.n : Math.max(1, view.panes.length)) : 1;
  const dragging = anDragging.value;
  // the waveform kinds without panes to move between (DC sweep, parameter step) keep the chips in the legend strip; the
  // transient plot puts them in the header of their pane (paneHead below)
  const legendItems = chips ? chips.map(([, el]) => el) : bigList ? [] : undefined;
  // Delete takes the picked traces (or the one under the pointer: a list row, a chip, a line on the plot) off the plot
  const plottedNames = new Set(chipSeries.map(x => x.name));
  const delRef = useRef<(e: KeyboardEvent) => boolean>(() => false);
  delRef.current = e => {
    if (!chipKind || menu) return false;
    const hovered = listHover.peek() ?? plotHot.peek() ?? chipHover.current, sel = selTraces.peek();
    let names: string[] = [];
    if (hovered) names = sel.includes(hovered) ? sel : [hovered];
    else if (mainRef.current?.contains(e.target as Node)) names = sel;
    names = names.filter(n => plottedNames.has(n));
    if (!names.length) return false;
    removeNames(names);
    return true;
  };
  useEffect(() => {
    const win = mainRef.current?.ownerDocument.defaultView ?? window;
    const h = (e: KeyboardEvent) => {
      if (e.key !== 'Delete' || e.defaultPrevented) return;
      if ((e.target as HTMLElement | null)?.closest?.('input, textarea, select, [contenteditable="true"]')) return;
      if (delRef.current(e)) { e.preventDefault(); e.stopImmediatePropagation(); }
    };
    win.addEventListener('keydown', h, true);
    return () => win.removeEventListener('keydown', h, true);
  }, [popout]);
  // the "+" list: what each net / part is on this plot (shown, hidden, taken off, waiting for a run)
  const canPick = r?.kind === 'tran' && !all;
  const rowOf = (it: PickItem): PickRow => {
    const label = existingProbe(it.probe)?.label ?? it.probe.label;
    const present = shown?.series.some(x => x.name === label) ?? false, gone = ov.removed.includes(label), pending = !!r?.rerun?.includes(label);
    const on = !gone && (present || pending);
    return { on, label, hint: gone ? 'taken off' : pending ? 'needs a run' : on && ov.hidden.includes(label) ? 'hidden' : '',
      title: on ? `Take ${label} off the plot` : gone ? `Show ${label} on the plot again` : `Add ${label} to the plot` };
  };
  const togglePick = async (it: PickItem) => {
    const row = rowOf(it), label = row.label;
    if (ov.removed.includes(label)) { setOv(ok, { removed: ov.removed.filter(l => l !== label) }); return; }
    if (row.on) { menuActions.remove(label); return; }
    const res = await plotProbe(it.probe);
    if (res === 'absent') showToast(`${label}: this run has no signal for it`, 5000);
  };
  // statistics of the plotted traces over the window the plot shows
  const statTable = useMemo(() => {
    if (!stats || !view || view.empty) return null;
    // the colours the plot gives its traces by order (WaveView: index within the pane + 3 per pane)
    const list = view.panes.flatMap((p, pi) => [...p.series.map((s, si) => [s, si + pi * 3] as const), ...(p.series2 ?? []).map((s, si) => [s, p.series.length + si + pi * 3] as const)])
      .map(([s, ci]) => (s.color ? s : { ...s, color: `var(--tr${(ci % 6) + 1})` }));
    return { cols: statCols(view.xUnit, view.xLog), rows: statRows(view.x, list, vis) };
  }, [stats, view, vis]);

  // labels the run lacks: ones a new run would supply (traces added after it) apart from ones it cannot have; a trace taken off is not missed
  const later = (r?.rerun ?? []).filter(l => !ov.removed.includes(l));
  const miss = (r?.missing ?? []).filter(l => !r?.rerun?.includes(l));
  const points = r && r.kind !== 'op' ? (r.kind === 'ac' ? r.bode.f.length : r.waves.t.length) : 0;
  // a run made with the Newton predictor says so beside its traces (the legend strip wraps and has room, the toolbar row
  // cut the whole sentence at 1024 px): a short chip, the note and its detail in the tooltip and in the notes
  const predChip = r?.predictor
    ? <span class="chip an-pred" data-testid="predictor-note" title={`${predictorNote()}. ${predictorDetail()}`}>Newton predictor on</span>
    : null;
  // 1.2.0: the transient plot's panes have the live scope's header (name, the pane's trace chips, readout digits, remove):
  // a chip dragged onto another pane moves there, onto the strip under the last pane it gets a pane of its own
  const notesEl = <>
          {r?.predictor && predChip}
          <NotesChip items={[
            ...(!all && miss.length ? [{ key: 'miss', text: `Not in this run: ${miss.map(prettyName).join(', ')}` }] : []),
            ...noteLines(r?.note).map((t, k) => ({ key: 'n' + k, text: t })),
            ...(r?.predictor ? [{ key: 'pred', text: `${predictorNote()}. ${predictorDetail()}` }] : []),
            ...(!all && later.length > 0 ? [{ key: 'later', text: `Not saved in this run: ${later.map(prettyName).join(', ')}. Run again to plot ${later.length > 1 ? 'them' : 'it'}.`,
              body: <>{`Not saved in this run: ${later.map(prettyName).join(', ')}. `}<button class="linkbtn" disabled={analysisBusy.value} onClick={runCurrentAnalysis}>Run again</button> to plot {later.length > 1 ? 'them' : 'it'}.</> }] : []),
            ...(all && !listMode && (allCount ?? 0) > ALL_CAP ? [{ key: 'cap', text: `Showing ${ALL_CAP} of ${allCount!.toLocaleString('en-US')} signals: Alt+click a net or part in Split view to plot it, or press P to probe it` }] : []),
          ]} />
  </>;
  const tranHeads = isTran && !!view && (!!chips || bigList);
  // the pane whose header carries a trace's chip: a hidden trace is in no automatic pane, so its chip stays with the
  // traces of its unit (or in the first pane) where a click shows it again
  const headPaneOf = (x: Series): number => {
    const k = paneIdxOf(x.name);
    if (k !== undefined) return k;
    const u = view ? view.panes.findIndex(p => [...p.series, ...(p.series2 ?? [])].some(s => s.unit === x.unit)) : -1;
    return u >= 0 ? u : 0;
  };
  const paneHead = tranHeads ? (i: number) => {
    const k = view!.paneOf ? view!.paneOf[i] : i;
    if (k === undefined || (i > 0 && (view!.paneOf ? view!.paneOf[i - 1] : i - 1) === k)) return null;
    const mine = chips ? chips.filter(([x]) => headPaneOf(x) === k).map(([, el]) => el) : null;
    return <>
      <span class="sp-name">Pane {k + 1}</span>
      <div class="sp-legend">{mine ?? <span class="sp-seg-l">{chipSeries.filter(x => headPaneOf(x) === k).length} traces</span>}</div>
      {k === 0 && notesEl}
      <DigitsControl />
      {paneN > 1 && <button class="sp-btn" title={`Remove pane ${k + 1}, its traces join pane ${k === 0 ? 'below' : 'above'}`} aria-label={`Remove pane ${k + 1}`} onClick={() => paneActions.removePane?.(k)}><Icon name="close" size={14} /></button>}
    </>;
  } : undefined;
  return (
    <main class="analysis" aria-label="Analysis" ref={mainRef}>
      <div class="an-bar">
        {/* scrolls with ‹ › arrows when the view is narrow (at 1280 px "Parameter step" was cut and FFT hidden, no sign of it) */}
        <ScrollTabs label="Analysis kind">
          {KINDS.map(k => <button key={k} role="tab" aria-selected={analysisKind.value === k} class={analysisKind.value === k ? 'on' : ''} onClick={() => { analysisKind.value = k; }}>{KIND_LABEL[k]}</button>)}
        </ScrollTabs>
        <span class="grow" />
        {/* (the engine done, the result being put together: no "99 %", HX2-2) */}
        {analysisProgress.value !== null && <span class="an-meta">Running · {analysisProgress.value >= 0.9995 ? 'wrapping up' : `${showPct(analysisProgress.value * 100)} %`}</span>}
        <button class="btn2 sm" onClick={() => openDialog('simsetup')}><Icon name="setup" size={16} />Setup{hotkeyOf('sim.setup') && <> <kbd>{hotkeyOf('sim.setup')}</kbd></>}</button>
        {analysisBusy.value
          ? <button class="btn2 sm" onClick={cancelAnalysis} title="Stop the running simulation">Cancel</button>
          : <button class="btn2 sm pri" disabled={circuitEmpty.value} title={circuitEmpty.value ? EMPTY_RUN : undefined} onClick={runCurrentAnalysis}><Icon name="simgo" size={16} />{runWords()}</button>}
      </div>
      {analysisBusy.value && (() => {
        const s = runStatus.value;
        // ngspice reports its own percentage; a run in the WASM pool its transient progress
        const pct = s?.percent ?? (analysisProgress.value !== null ? analysisProgress.value * 100 : null);
        const secs = s ? s.elapsedMs / 1000 : 0;
        // time left: projected from the recent progress once there is some (state.ts, "at least" while the run slows
        // down), else the estimate made before the run
        const ph = runPhase.value, cnt = analysisCount.value;
        const st = runStep(s, pct, ph);
        // every phase still to come counts (timeLeft.ts): the simulation left and the wrap-up, "at least" where one is not timed
        const lf = timeLeft({ secs, simulating: st.simulating, wrapping: st.step === st.steps, total: s?.proj?.total ?? s?.estimate ?? null, lowerBound: !!s?.proj?.lowerBound,
          wrapAt: s?.wrapAt, recvAt: s?.recvAt, done: ph?.done, bytes: ph?.total, wrapMeasured: s?.wrapMeasured ?? null });
        return (
          <div class="an-run" role="status" aria-live="polite" data-testid="run-status">
            <div class={'an-run-bar' + (st.frac == null ? ' indet' : '')}><i style={{ width: st.frac == null ? '30%' : `${(st.frac * 100).toFixed(1)}%` }} /></div>
            <span class="an-run-txt">
              {st.steps > 1 ? `Step ${st.step} of ${st.steps}: ` : ''}{st.label}{st.simulating && s?.pspice ? ' in PSpice' : st.simulating && s?.ngspice ? ' in ngspice' : ''}
              {st.detail ? ` · ${st.detail}` : ''}{st.simulating && pct != null ? ` · ${showPct(pct)} %` : ''}{st.simulating && cnt ? ` · ${cnt.n} of ${cnt.of} ${cnt.what}s done` : ''} · {fmtDuration(secs)}
              {lf && secs >= 1 ? ` · ${lf.atLeast ? 'at least' : 'about'} ${fmtDuration(lf.s)} left` : ''}
              {secs > 15 ? ' · Cancel stops it' : ''}
            </span>
          </div>
        );
      })()}
      {!analysisBusy.value && preRun.value && (() => {
        const n = preRun.value!;
        const o = n.offer;
        const step = eng(n.maxStep, 's').replace(/⁠/g, '');
        // an ngspice Keep less keeps the probed signals only, and with no probe it keeps every signal (bs_models
        // save_for_run): not offered then, as the run's memory warning and the E_MEMORY box do not (hunt HN11)
        const noProbeNg = !!n.ngspice && !n.probes;
        return (
          <div class="an-notice" role="alertdialog" aria-label="Before this run" data-testid="pre-run">
            {n.lowerBound
              ? <div data-testid="pre-run-lower-bound"><b>At least {fmtDuration(n.seconds)}</b>: at least {Math.round(n.steps).toLocaleString('en-US')} steps of {step}. A switching circuit makes many more. The run updates this once it starts.</div>
              : n.ratio !== undefined
                ? <div data-testid="pre-run-measured"><b>{n.ratioFinal ? 'About' : 'At least about'} {fmtDuration(n.seconds)}</b>: {n.ratioFinal ? 'about' : 'at least about'} {fmtCount(n.steps)} points{n.ratio >= 1.5 ? ` (${Math.round(n.ratio)} times the stop time over the ${step} step)` : ''}{n.ratioFinal
                  ? ', as the last ngspice run of this circuit made.'
                  : ': from the last ngspice run, which stopped early. It can be more.'}</div>
                : <div><b>{n.measured ? 'About' : 'Up to about'} {fmtDuration(n.seconds)}</b>: {Math.round(n.steps).toLocaleString('en-US')} steps of {step}{n.measured ? ', at the speed of the last run' : ''}.</div>}
            {n.why && <div class="dock-meta" data-testid="pre-run-why">Auto step: {n.why.replace(/⁠/g, '')}.</div>}
            <div>Data: {n.signals} signals x {Math.round(n.steps).toLocaleString('en-US')} steps = {n.lowerBound ? 'at least ' : ''}{fmtBytes(n.allBytes)}.{' '}
              {n.slice != null && !n.desktop
                ? `Too much for the browser engine. Probes keep every step, other signals only the lowest and highest value of every ${eng(n.slice, 's').replace(/⁠/g, '')}. The desktop app keeps every step.`
                : 'Every signal is kept at every step.'}</div>
            {n.slice != null && n.desktop && n.memFree != null && n.allBytes * MEM_FACTOR > n.memFree && (
              <div class="dock-meta" data-testid="pre-run-memory">This needs about {fmtBytes(n.allBytes * MEM_FACTOR)} of memory while the result comes in, and about {fmtBytes(n.memFree)} is free now. {noProbeNg
                ? 'Keep less needs a probe. Add one (P) on each signal you need.'
                : `Keep less needs ${fmtBytes((n.ngspice ? 0 : Math.min(n.allBytes, ALL_BUDGET * 8)) + n.steps * Math.max(1, n.probes) * 8)}.`}</div>
            )}
            {o && <div class="dock-meta">Faster: Gear with a {eng(o.maxStep, 's').replace(/⁠/g, '')} step. {o.saves} {o.drawbacks.join(' ')}</div>}
            <div class="an-notice-btns">
              <button class="btn2 sm pri" onClick={confirmPreRun}>Run</button>
              {n.slice != null && n.desktop && !noProbeNg && <button class="btn2 sm" onClick={thinPreRun} data-testid="pre-run-thin"
                title={n.ngspice
                  ? `The ${n.probes} probed signal${n.probes > 1 ? 's' : ''} at every step (${fmtBytes(n.steps * Math.max(1, n.probes) * 8)}), the other signals left out`
                  : `Probes at every step, ${fmtBytes(n.steps * Math.max(1, n.probes) * 8)}. Other signals as the lowest and highest of every ${eng(n.slice, 's').replace(/⁠/g, '')}, ${fmtBytes(Math.min(n.allBytes, ALL_BUDGET * 8))}.`}>Keep less</button>}
              {o && <button class="btn2 sm" onClick={fasterPreRun}>Gear, {eng(o.maxStep, 's').replace(/⁠/g, '')}</button>}
              <button class="btn2 sm" onClick={cancelPreRun}>Cancel</button>
            </div>
          </div>
        );
      })()}
      {!analysisBusy.value && <KickNotice />}
      {analysisBusy.value && runMemory.value && (() => {
        const w = runMemory.value!;
        const t = memoryWarningText(w);
        return (
          <div class="an-notice" role="alert" data-testid="run-memory">
            <div><b>{t.head}</b></div>
            <div class="dock-meta">{t.detail}</div>
            <div class="dock-meta">{w.probes
              ? `Keep less stops and runs again with only the ${w.probes} probed signal${w.probes > 1 ? 's' : ''}.`
              : 'To keep less, add a probe (P) on each signal you need.'}</div>
            <div class="an-notice-btns">
              {w.probes > 0 && !w.over && <button class="btn2 sm pri" onClick={() => void keepLessRun()} data-testid="run-memory-keep-less">Stop and keep less</button>}
              {!w.over && <button class="btn2 sm" onClick={keepGoingRun} data-testid="run-memory-keep-going">Keep going</button>}
            </div>
          </div>
        );
      })()}
      {analysisBusy.value && runNotice.value && (() => {
        const n = runNotice.value!;
        const o = n.offer;
        return (
          <div class="an-notice" role="status" aria-live="polite" data-testid="run-notice">
            <div><b>This run is estimated to take {n.lowerBound || !n.early ? 'at least ' : 'about '}{fmtDuration(n.seconds)}.</b>{' '}
              <span class="dock-meta">{!n.early ? 'The stop time over the maximum step, at the speed measured for this circuit.'
                : n.lowerBound ? 'From the recent speed, updated as it runs. The run is slowing, so it can take longer.'
                  : 'From the recent speed, updated as it runs.'}</span></div>
            <div>
              {o ? `A faster choice: Gear with a maximum step of ${eng(o.maxStep, 's').replace(/⁠/g, '')}. ${o.saves} It costs this:` : 'The setup is already damped. To speed it up: a larger maximum step or a looser tolerance.'}
            </div>
            {o && <ul class="an-drawbacks">{o.drawbacks.map(d => <li key={d}>{d}</li>)}</ul>}
            <div class="an-notice-btns">
              {o && <button class="btn2 sm" onClick={acceptFasterRun}>Switch to Gear and {eng(o.maxStep, 's').replace(/⁠/g, '')}</button>}
              <button class="btn2 sm pri" onClick={keepSlowRun}>Keep {n.method === 'trap' ? 'trapezoidal' : n.method === 'gear' ? 'Gear' : n.method === 'be' ? 'backward Euler' : n.method}</button>
            </div>
          </div>
        );
      })()}
      {!analysisBusy.value && analysisError.value && <EngineErrorBox message={analysisError.value} />}
      {/* the THD and failure views fill the whole area under the tab row, derating, sensitivity and the transfer function are tables: no plot tools */}
      <div class="an-tools" hidden={r?.kind === 'thd' || analysisKind.value === 'fail'} style={analysisKind.value === 'derate' || analysisKind.value === 'sens' || analysisKind.value === 'tf' ? { display: 'none' } : undefined}>
        {popout
          ? <button class="tb wide-tb" title="Put the Analysis view back in the main window" aria-label="Dock back" onClick={() => dockBack(popout)}><Icon name="dockin" size={14} />Dock back</button>
          : <button class="tb" title="Pop the Analysis view out into its own window" aria-label="Pop out the Analysis view" onClick={() => popOut('analysis')}><Icon name="popout" /></button>}
        {isTran && <button class="tb" title={all ? 'All signals plots every net and part. Turn it off to choose traces.' : 'Add or remove traces on the plot: nets and parts'} aria-label="Add or remove traces" aria-haspopup="menu" disabled={!canPick}
          onClick={e => { const b = (e.currentTarget as HTMLElement).getBoundingClientRect(); setPicker(picker ? null : { x: b.left, y: b.bottom + 4, doc: (e.currentTarget as Node).ownerDocument ?? document }); }}><Icon name="plus" /></button>}
        {viewMode.value === 'split' && <button class="tb" title="Add a probe (P): its trace joins the plot after a run" aria-label="Add a probe" onClick={() => setTool('probe')}><Icon name="probe" /></button>}
        <button class="btn2 sm" title="Keep as a reference, up to 5: later runs draw it dashed and show the difference" disabled={!r || !['tran', 'dc', 'ac'].includes(r.kind) || analysisBusy.value} onClick={keepReference}>Keep as reference</button>
        {[...references.value].sort((a, b) => a.name.localeCompare(b.name)).map(ref => (
          <span key={ref.name} class={'an-ref' + (ref.on ? ' on' : '')}>
            <button class="an-ref-tog" aria-pressed={ref.on} title={`${ref.name}: ${ref.label}. Click to ${ref.on ? 'hide' : 'show'} it on the plot`} onClick={() => toggleReference(ref.name)}>
              <i style={{ borderColor: ref.color }} />{references.value.length > 2 ? ref.name.replace('Ref ', '') : ref.name}</button>
            <button class="an-ref-x" aria-label={`Delete ${ref.name}`} title={`Delete ${ref.name}`} onClick={() => dropReference(ref.name)}>×</button>
          </span>
        ))}
        {isTran && <MathButton store={anMathStore} fft />}
        <button class="tb" title="Zoom in" aria-label="Zoom in" disabled={!view} onClick={() => zoomBy(1)}><Icon name="zin" /></button>
        <button class="tb" title="Zoom out" aria-label="Zoom out" disabled={!view} onClick={() => zoomBy(-1)}><Icon name="zout" /></button>
        <button class={'tb' + (cursors ? ' on' : '')} title="Cursors" aria-label="Cursors" aria-pressed={cursors} onClick={() => { anCursors.value = !cursors; }}><Icon name="cursor" /></button>
        <button class={'tb' + (split ? ' on' : '')} title={custom ? 'A pane that holds volts and amps: one row per unit' : 'One pane per unit'} aria-label="One pane per unit" aria-pressed={split} onClick={() => { anSplit.value = !split; }}><Icon name="pane" /></button>
        <button class={'tb wide-tb keep-label' + (fitY ? ' on' : '')} title="When zoomed: fit the vertical axis to the traces in view. Off: the axis of the whole run." aria-label="Fit Y to view" aria-pressed={fitY} disabled={!view} onClick={() => setFitY(!fitY)}>Fit Y</button>
        <button class="tb" title="Fit" aria-label="Fit" onClick={resetZoom}><Icon name="fit" /></button>
        <button class="tb" title="Export CSV" aria-label="Export CSV" disabled={(!view && r?.kind !== 'op') || !!live} onClick={r?.kind === 'op' ? exportOpCsv : exportCsv}><Icon name="download" /></button>
        <button class="tb wide-tb" title="Save the plot as a PNG image" aria-label="Export PNG" disabled={!view || !!live} onClick={exportPng}>PNG</button>
        <button class={'btn2 sm' + (all ? ' on' : '')} aria-pressed={all} disabled={!canAll && !all} title={all ? 'Plot only the probes again' : 'Plot every node voltage and current of the run. Off: only the probes.'}
          onClick={() => setShowAll(!all)}>{all ? 'Probes only' : `All signals${allCount ? ` (${allCount})` : ''}`}</button>
        {overlayable && !stackedEff && (
          <span class="sp-seg" role="radiogroup" aria-label="Currents">
            <span class="sp-seg-l">Currents:</span>
            <button role="radio" aria-checked={!overlay && split} title="Currents in a row of their own, below the voltages" onClick={() => { anCurrents.value = 'own'; anSplit.value = true; }}>Own row</button>
            <button role="radio" aria-checked={overlay} title="Currents in the voltages' row, with their own scale on the right" onClick={() => { anCurrents.value = 'overlay'; }}>Right axis</button>
          </span>
        )}
        {extraProbes.value.length > 0 && <button class="btn2 sm" onClick={removeExtraTraces}>Remove {extraProbes.value.length} probed trace{extraProbes.value.length > 1 ? 's' : ''}</button>}
        {(() => {
          // the live view and Simulate can differ for these parts: say which one a plot comes from
          const ns = noticeSummary(modelDiags.value);
          if (!ns.generic.length && !ns.retired.length) return null;
          // (the browser's Simulate is the built-in engine: this plot then has the generic device too)
          const desk = D.isDesktop();
          return <span class="chip an-livenote" role="note" title={`${ns.generic.length ? `There are no fitted values for the vendor model of ${ns.generic.join(', ')}: the live view runs a generic device there, ${desk ? 'while Simulate runs the vendor model' : 'and so does Simulate in the browser. The desktop app runs the vendor model'}. ` : ''}${ns.retired.length ? `${ns.retired.join(', ')}: the catalog model was retired, see Diagnostics for the reason.` : ''}`}>
            {ns.generic.length > 0 && (desk ? <>Simulate uses the vendor model of {ns.generic.join(', ')}; the live view uses a generic one</> : <>Generic device for {ns.generic.join(', ')}: the vendor model runs in the desktop app</>)}
            {ns.generic.length > 0 && ns.retired.length > 0 && ' · '}
            {ns.retired.length > 0 && <>Retired model on {ns.retired.join(', ')}</>}
          </span>;
        })()}
        {live && <span class="chip an-live" role="status" data-testid="live-run" title="The run so far, thinned. The full result replaces it when the run ends.">
          In progress · {eng(live.live.upTo, 's').replace(/\u2060/g, '')} of {eng(live.live.stop, 's').replace(/\u2060/g, '')}</span>}
        {r && !live && (() => {
          // which run the plot shows (this tab's own), and whether the circuit changed since
          const lr = lastRun.value, rt = root.value, edited = !!lr && !sameCircuit(lr, rt);
          const when = lr ? new Date(lr.at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : '';
          const took = r.elapsedMs < 1000 ? `${r.elapsedMs.toFixed(0)} ms` : `${(r.elapsedMs / 1000).toFixed(1)} s`;
          // (the whole caption is also the tooltip: the bar cuts it with an ellipsis when the window is narrow)
          const capText = `${KIND_LABEL[lr?.kind ?? r.kind]}${lr?.desc ? ` · ${lr.desc}` : ''}${when ? ` · ${when}` : ''} · ${took}`;
          return <>
            {edited && <span class="chip an-edited" title="Parts or wires changed after this run: Run again for the current circuit">Circuit edited since this run</span>}
            {r.predictor && !view && predChip}
            <span class="an-cap" title={`${capText}${points ? ` · ${points.toLocaleString('en-US')} points` : ''}${r.synthetic ? ' (preview data)' : ''}`}>
              {capText}</span>
          </>;
        })()}
        {(() => { const hint = `${viewMode.value === 'split' ? 'Alt+click a net or part on the schematic to add its trace · ' : ''}Drag to zoom a box · wheel zooms · Ctrl drag pans · double-click resets`; return <span class="an-hint" title={hint}>{hint}</span>; })()}
      </div>
      {isTran && anMathStore.open.value && <MathPanel store={anMathStore} sigs={mathSigs} results={mathRes} fft />}
      {r?.kind === 'ac' && (() => { const m = bodeMargins(r.bode); if (!m) return null; return (
        <div class="an-margins">
          <span>{(() => { const n = (r.bode.series.find(x => /out/i.test(x.name)) ?? r.bode.series[r.bode.series.length - 1])?.name ?? ''; return ov.rename[n] ?? prettyName(n); })()}</span>
          {m.corners && m.corners.length > 0 && <span>−3 dB at <b>{m.corners.map(f => eng(f, 'Hz')).join(' and ')}</b></span>}
          <span>Gain crossover <b>{m.fc !== undefined ? eng(m.fc, 'Hz') : 'none'}</b></span>
          {m.pm !== undefined && <span>Phase margin <b class={m.pm < 45 ? 'warnfig' : ''}>{m.pm.toFixed(1)}°</b></span>}
          <span>Phase crossover <b>{m.f180 !== undefined ? eng(m.f180, 'Hz') : 'none'}</b></span>
          {m.gm !== undefined && <span>Gain margin <b class={m.gm < 6 ? 'warnfig' : ''}>{m.gm.toFixed(1)} dB</b></span>}
        </div>); })()}
      {tranReadoutInfo.value && (() => {
        const i = tranReadoutInfo.value;
        const part = i.netsSaved === i.nets && i.partsSaved === i.parts ? 'every net and part current is in the run' : `the run saved ${i.netsSaved} of ${i.nets} nets and ${i.partsSaved} of ${i.parts} part currents. The rest read –`;
        return <div class="an-readout" role="status">Schematic, Measurements and Inspector show this run at <b>{eng(i.t, 's', 5)}</b> ({part}). <button class="linkbtn" onClick={() => { anPlayhead.value = null; }}>Back to live</button></div>;
      })()}
      <div class={'an-body' + (listMode ? ' has-siglist' : '') + (isTran && mathRes.some(x => (x.fft || x.xy) && x.row.on) ? ' has-mfft' : '')} onDragStart={e => { if (e.dataTransfer?.types.includes(AN_DRAG)) anDragging.value = true; }} onDragEnd={() => { anDragging.value = false; }} onDrop={() => { anDragging.value = false; }}>
        {!r && (analysisBusy.value
          ? (() => {
              const s = runStatus.value;
              const pct = s?.percent ?? (analysisProgress.value !== null ? analysisProgress.value * 100 : null);
              const st = runStep(s, pct, runPhase.value);
              return <div class="an-empty" role="status" data-testid="run-empty"><b>{st.steps > 1 ? `Step ${st.step} of ${st.steps}: ` : ''}{st.label}</b>
                <span class="dock-meta">{st.simulating && pct != null ? `${showPct(pct)} %${analysisCount.value ? ` · ${analysisCount.value.n} of ${analysisCount.value.of} ${analysisCount.value.what}s done` : ''}` : st.detail ? st.detail[0].toUpperCase() + st.detail.slice(1) : 'Running'}</span>
                <div class={'an-run-bar big' + (st.frac == null ? ' indet' : '')}><i style={{ width: st.frac == null ? '30%' : `${(st.frac * 100).toFixed(1)}%` }} /></div>
                <span><button class="btn2 sm" onClick={cancelAnalysis}>Cancel</button></span></div>;
            })()
          : <div class="an-empty"><b>{`No ${kindInText(analysisKind.value)} result yet`}</b><span><button class="btn2 sm pri" disabled={circuitEmpty.value} title={circuitEmpty.value ? EMPTY_RUN : undefined} onClick={runCurrentAnalysis}><Icon name="simgo" size={16} />{runWords()}</button></span></div>)}
        {r?.kind === 'op' && <OpTable rows={r.op.rows} note={r.note} />}
        {r?.kind === 'tol' && <TolView r={r} />}
        {r?.kind === 'fail' && <FailView rep={r.fmea} circuit={docTitle.value.replace(/\.bsc$/i, '')} signals={Object.fromEntries((((root.value as { measurements?: { name: string; signal: string }[] }).measurements) ?? []).map(m => [m.name, m.signal]))} editRates={() => openDialog('simsetup')} first={analysisParams.value.fail?.prop} />}
        {r?.kind === 'derate' && (() => {
          const p = analysisParams.value.derate, show = { power: p.power !== 'off', voltage: p.voltage !== 'off', current: p.current !== 'off', temperature: p.temperature !== 'off' };
          return <DerateResultView result={r.derate} title={docTitle.value.replace(/[.]bsc$/i, '')} show={show} parts={root.value.parts} onAddToReport={() => addToReport('derate')} onExportCsv={() => saveCsv('derating.csv', derateCsv(r.derate, show))} />;
        })()}
        {r?.kind === 'noise' && <NoiseView r={r} />}
        {r?.kind === 'pz' && <PzView r={r} />}
        {r?.kind === 'tf' && <TfView r={r.tf} circuit={docTitle.value.replace(/[.]bsc$/i, '')} why={(() => { const c = roleParts(); return tfWhy(c.parts, netByName(r.tf.output, c.names), r.tf.source, r.tf.v_out); })()} onExportCsv={() => saveCsv('transfer-function.csv', tfCsv(r.tf))} />}
        {r?.kind === 'sens' && <SensView r={r.sens} circuit={docTitle.value.replace(/[.]bsc$/i, '')} wtol={analysisParams.value.sens.wtol} parts={root.value.parts} roles={(() => { const c = roleParts(); return partRoles(c.parts, netByName(r.sens.output, c.names)); })()} onExportCsv={() => saveCsv('sensitivity.csv', sensCsv(r.sens))} />}
        {r?.kind === 'loop' && <LoopView r={r} />}
        {r?.kind === 'thd' && <ThdView r={r} />}
        {listMode && shown && !shown.series.length && <div class="an-empty" role="status"><b>Nothing is plotted</b><span>Click signals in the list to plot them.</span></div>}
        {r && r.kind !== 'tol' && r.kind !== 'derate' && r.kind !== 'fail' && r.kind !== 'noise' && r.kind !== 'pz' && r.kind !== 'tf' && r.kind !== 'sens' && r.kind !== 'loop' && r.kind !== 'thd' && !listMode && shown && !shown.series.length && (
          <div class="an-empty an-noprobe" role="status"><b>{NO_PROBES_HINT}</b>
            <span>{r.missing?.length ? `The run has no signal for ${r.missing.map(missingText).join(', ')}. ` : ''}{canAll && !all ? <>Or <button class="linkbtn" onClick={() => setShowAll(true)}>show all signals{allCount ? ` (${allCount})` : ''}</button>.</> : ''}</span></div>
        )}
        {view && <WaveView x={view.x} xUnit={view.xUnit} xLog={view.xLog} panes={view.panes} cursors={cursors} resetKey={reset} viewKey={viewKey} zoomCmd={zoom} fitY={fitY} yResetKey={anFitYNow.value} onRangeChange={setVis} rangeLag={stats || scaleMode === 'fixed' || scaleMode === 'manual' ? 0 : 120} onContextMenu={(e, hot) => setMenu({ x: e.clientX, y: e.clientY, doc: (e.target as Node).ownerDocument ?? document, ...(hot ? { only: hot } : {}) })} legend={!tranHeads} paneHead={paneHead} newPane={tranHeads ? { armed: dragging, next: paneN + 1, onDrop: d => dropNames(d, paneN) } : undefined} linked legendItems={listMode && !legendItems ? <></> : legendItems} playhead={isTran ? ph : undefined} onPlayhead={isTran ? (t => { anPlayhead.value = t; }) : undefined} nameOf={labelOf} onSeriesHover={hoverTrace} dropType={isTran ? AN_DRAG : undefined} onDrop={isTran ? ((k, data) => dropNames(data, view.paneOf ? view.paneOf[k] ?? k : k)) : undefined}
          paneClose={i => { if (!isTran || paneN < 2) return null; const k = view.paneOf ? view.paneOf[i] : i; if (k === undefined || (i > 0 && (view.paneOf ? view.paneOf[i - 1] : i - 1) === k)) return null; return `Remove pane ${k + 1}, its traces join pane ${k === 0 ? 'below' : 'above'}`; }}
          onPaneClose={isTran ? (i => paneActions.removePane?.(view.paneOf ? view.paneOf[i] ?? i : i)) : undefined} legendExtra={<>
          {notesEl}
          {/* the readout digits, beside the trace values they set (the toolbar row has no room left at 1600 px) */}
          <DigitsControl />
        </>} scrub={!view.xLog && view.xUnit === 's'} />}
        {isTran && view && <MathFftPane store={anMathStore} results={mathRes} pane={paneN + 1} />}
        {isTran && view && <MathXyPane store={anMathStore} results={mathRes} pane={paneN + 1} />}
        {listWaves && (() => {
          const w = listWaves, all0 = w.all!, onNames = pickedNames(all0, probeSigs, pick);
          const set = (names: string[]) => { allPick.value = pickList(all0, names); };
          return <SignalList items={sigItems!} x={w.allT ?? w.t} on={new Set(onNames)} colour={n => colourOf.get(n) ?? 'var(--accent)'} playhead={ph} cut={Math.max(0, onNames.length - MAX_PLOT)}
            onToggle={n => (onNames.includes(n) ? removeNames([n]) : set([...onNames, n]))}
            onSet={(names, on) => (on ? set([...onNames, ...names]) : removeNames(names))} />;
        })()}
        {view && (scaleMode !== 'auto' || !fitY) && (
          <div class="scope-flags an-flags">{scaleMode === 'max' && <span>Max</span>}{scaleMode === 'fixed' && <span>Fixed</span>}{scaleMode === 'manual' && <span>Manual</span>}{scaleMode === 'auto' && !fitY && <span>Fit Y off</span>}</div>
        )}
        {view?.empty && <div class="wave-empty" style={{ pointerEvents: 'none' }} role="status">All traces hidden or removed. Right-click the plot &gt; Traces to bring them back.</div>}
        {statTable && statTable.rows.length > 0 && (
          <table class={'scope-stats an-stats' + (cursors ? ' with-read' : '')} aria-label="Statistics of the visible window">
            <thead><tr><th />{statTable.cols.map(c => <th key={c}>{STAT_HEAD[c]}</th>)}</tr></thead>
            <tbody>{statTable.rows.map((row, i) => (
              <tr key={row.name + i}><td><i style={{ background: row.color }} />{labelOf(row.name)}</td>{statTable.cols.map(c => <td key={c}>{statCell(c, row.stats, row.unit)}</td>)}</tr>
            ))}</tbody>
          </table>
        )}
      </div>
      {r && r.kind !== 'sens' && r.kind !== 'tf' && <MeasurePanel r={r} />}
      {picker && canPick && <TracePicker heading="Plot: click to add, click a ticked one to take it off" label="Add or remove traces on the plot" at={picker} doc={picker.doc} row={rowOf} onToggle={it => { void togglePick(it); }} onClose={() => setPicker(null)}
        note="Nets and parts the run did not save are added by a new run: a quick one starts at once, a long one waits for Run again." />}
      {menu && view && <AnalysisMenu at={menu} doc={menu.doc} traces={menuTraces} only={menu.only} removed={ov.removed.length} scale={scaleMode} fitY={fitY} limits={limits} stacked={stackedEff} panes={isTran ? { n: paneCount, custom } : undefined} split={split} overlay={overlay} canOverlay={overlayable}
        stats={stats} cursors={cursors} zoomed={vis !== null} hasData={!view.empty} actions={menuActions} onClose={() => setMenu(null)} />}
    </main>
  );
}
