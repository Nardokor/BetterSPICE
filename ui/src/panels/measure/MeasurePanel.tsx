// Named measurements of the Analysis view: a table of the circuit's measurements on the shown result (value, limits, PASS or
// FAIL), an editor, and a CSV export. A parameter step shows one column per value. Saved in the circuit as `measurements`.
import { useMemo, useState } from 'preact/hooks';
import { signal } from '@preact/signals';
import { root, applyOps } from '@/state/circuit';
import { eng, parseEng } from '@/shell/format';
import { readout as readVal } from '@/shell/readDigits';
import { csvField } from '@/shell/files';
import { showToast } from '@/state/ui';
import { saveCsv } from '@/panels/analysis/AnalysisView';
import type { AnalysisResult } from '@/panels/analysis/types';
import { badgeOf, evalAll, isFourierKind, KINDS, setFourier, type MData, type MeasureDef, type MeasureResult } from './measure';
import { loadWasmModule } from '@/engine/wasm';
import './measure.css';

/** The panel is open (module signal: it survives a switch of the analysis kind). Closed at the start so the plot has
 *  the room; the header still shows the count and the PASS / FAIL badge, and Add measurement opens it. */
const open = signal(false);

/** THD and THD+N read the engine's Fourier core: the WASM engine's `fourier` export, set when it has loaded (the table
 *  shows "still loading" until then and redraws once it is in). */
const fourierIn = signal(false);
loadWasmModule().then(m => {
  if (typeof m.fourier === 'function') setFourier(m.fourier); else setFourier(null, 'This engine has no Fourier core. Update the app.');
  fourierIn.value = true;
}).catch(() => { setFourier(null, 'The engine did not load, so THD cannot be measured here.'); fourierIn.value = true; });

export function savedMeasurements(): MeasureDef[] {
  const m = root.value.measurements as MeasureDef[] | undefined;
  return Array.isArray(m) ? m.filter(x => x && typeof x.name === 'string' && typeof x.kind === 'string') : [];
}
function save(list: MeasureDef[], summary: string) {
  applyOps({ op: 'doc', key: 'measurements', value: list } as never, 'user', { summary, merge: 'measurements' } as never);
}

/** The data each measurement reads in a shown result: one entry normally, one per value of a parameter step. */
export function dataOf(r: AnalysisResult): { label: string; data: MData }[] {
  // a stepped AC sweep or operating point (parameter, temperature, corners): one column per run, by the run's label
  if (r.kind === 'ac') {
    const g = byRun(r.bode.series);
    return g ? g.map(([label, series]) => ({ label, data: { kind: 'ac', f: r.bode.f, series } as MData })) : [{ label: '', data: { kind: 'ac', f: r.bode.f, series: r.bode.series } }];
  }
  if (r.kind === 'op') {
    const g = byRun(r.op.rows);
    return g ? g.map(([label, rows]) => ({ label, data: { kind: 'op', rows } as MData })) : [{ label: '', data: { kind: 'op', rows: r.op.rows } }];
  }
  if (r.kind === 'tran' || r.kind === 'dc') return [{ label: '', data: { kind: 'time', x: r.waves.t, series: r.waves.series, ...(r.waves.all ? { all: r.waves.all, ...(r.waves.allT ? { allX: r.waves.allT } : {}) } : {}), ...(r.kind === 'dc' ? { sweep: true } : {}) } }];
  if (r.kind === 'step') {
    const groups = new Map<string, { name: string; unit: string; values: ArrayLike<number> }[]>();
    for (const s of r.waves.series) {
      const m = / · (.+)$/.exec(s.name);
      if (!m) continue;
      const g = groups.get(m[1]) ?? [];
      g.push({ name: s.name.slice(0, m.index), unit: s.unit, values: s.values });
      groups.set(m[1], g);
    }
    return [...groups].map(([label, series]) => ({ label, data: { kind: 'time', x: r.waves.t, series } as MData }));
  }
  return [];
}

/** Items named "V OUT · 85 °C" grouped by their run ("85 °C"), each under its own name ("V OUT"), in run order; null when
 *  none is a run's (a plain sweep or operating point). */
function byRun<T extends { name: string; ref?: boolean }>(all: T[]): [string, T[]][] | null {
  // (a kept reference's traces are named "ref · V OUT": not a run)
  const items = all.filter(x => !x.ref);
  if (!items.some(x => / · .+$/.test(x.name))) return null;
  const groups = new Map<string, T[]>();
  for (const x of items) {
    const m = / · (.+)$/.exec(x.name);
    if (!m) continue;
    const g = groups.get(m[1]) ?? [];
    g.push({ ...x, name: x.name.slice(0, m.index) });
    groups.set(m[1], g);
  }
  return [...groups];
}

const names = (r: AnalysisResult): string[] => r.kind === 'ac' ? [...new Set(r.bode.series.map(s => s.name.replace(/ · .*$/, '')))] : r.kind === 'op' ? [...new Set(r.op.rows.map(x => x.name.replace(/ · .*$/, '')))] : r.kind === 'step' ? [...new Set(r.waves.series.map(s => s.name.replace(/ · .*$/, '')))] : r.kind === 'tol' ? [] : r.waves.series.map(s => s.name);

const val = (m: MeasureResult) => m.value === null ? '–' : readVal(m.value, m.unit === 'deg' ? '°' : m.unit, 3);
const limits = (m: MeasureDef, unit: string) => {
  const u = unit === 'deg' ? '°' : unit;
  return [m.min !== undefined ? `min ${eng(m.min, u)}` : '', m.max !== undefined ? `max ${eng(m.max, u)}` : ''].filter(Boolean).join(', ');
};

export function measuresCsv(defs: MeasureDef[], rows: { label: string; res: MeasureResult[] }[]): string {
  const head = ['Measurement', 'Kind', 'Unit', 'Min', 'Max', ...rows.map(r => r.label ? `Value (${r.label})` : 'Value'), ...rows.map(r => r.label ? `Result (${r.label})` : 'Result')];
  const lines = [head.map(csvField).join(',')];
  defs.forEach((d, i) => {
    const u = rows[0]?.res[i]?.unit ?? '';
    lines.push([d.name, d.kind, u, d.min ?? '', d.max ?? '', ...rows.map(r => r.res[i]?.value ?? ''), ...rows.map(r => { const p = r.res[i]?.pass; return p === null || p === undefined ? '' : p ? 'PASS' : 'FAIL'; })].map(x => csvField(String(x))).join(','));
  });
  return lines.join('\n');
}

/** A measurement of an AC result needs an AC sweep, every other one a transient, DC sweep, step or operating point. */
const fits = (d: MeasureDef, r: AnalysisResult) => (KINDS.find(k => k.kind === d.kind)?.data === 'ac') === (r.kind === 'ac');

export function MeasurePanel({ r }: { r: AnalysisResult }) {
  const defs = savedMeasurements();
  const datas = useMemo(() => dataOf(r), [r]);
  // a measurement for the other kind of result is not judged here (no FAIL for a rise time on an AC sweep)
  const rows = useMemo(() => datas.map(d => ({ label: d.label, res: evalAll(defs, d.data).map((m, i) => (fits(defs[i], r) ? m : { ...m, pass: null, note: `Applies to ${KINDS.find(k => k.kind === defs[i].kind)?.data === 'ac' ? 'an AC sweep' : 'a transient, DC sweep or operating point'}.` })) })), [datas, defs, r, fourierIn.value]);
  const [edit, setEdit] = useState<{ at: number; def: MeasureDef } | null>(null);
  // a result with no data the measurements read (its own view: FFT, THD, failure estimate ...) has no panel
  if (!datas.length || r.kind === 'fft' || r.kind === 'tol' || r.kind === 'derate' || r.kind === 'noise' || r.kind === 'pz' || r.kind === 'loop') return null;
  const sigNames = names(r);
  const anyLimit = defs.some(d => fits(d, r) && (d.min !== undefined || d.max !== undefined)), badge = badgeOf(rows.map(x => x.res), anyLimit);
  const add = () => { const def = r.kind === 'ac' ? { name: '', kind: 'gain', signal: sigNames[0] ?? '' } : { name: '', kind: 'max', signal: sigNames[0] ?? '' }; setEdit({ at: -1, def }); open.value = true; };
  const done = (def: MeasureDef) => {
    const list = [...defs];
    const d = { ...def, name: def.name.trim() || autoName(def) };
    if (list.some((x, i) => x.name === d.name && i !== edit!.at)) { showToast(`There is already a measurement named ${d.name}.`, 4000); return; }
    if (edit!.at < 0) list.push(d); else list[edit!.at] = d;
    save(list, `Measurement ${d.name}`);
    setEdit(null);
  };
  const remove = (i: number) => { save(defs.filter((_, k) => k !== i), `Removed measurement ${defs[i].name}`); };
  return (
    <section class="ms" aria-label="Measurements">
      <header class="ms-h">
        <button class="linkbtn ms-t" aria-expanded={open.value} onClick={() => { open.value = !open.value; }}>{open.value ? '▾' : '▸'} Measurements{defs.length ? ` (${defs.length})` : ''}</button>
        {badge && <span class={'ms-badge ' + badge} role="status">{badge === 'pass' ? 'All PASS' : 'FAIL'}</span>}
        <span class="grow" />
        {defs.length > 0 && <button class="btn2 sm" onClick={() => saveCsv('measurements.csv', measuresCsv(defs, rows))}>Export CSV</button>}
        <button class="btn2 sm" onClick={add}>Add measurement</button>
      </header>
      {open.value && (
        <div class="ms-b">
          {!defs.length && !edit && <p class="ms-empty">No measurements yet. Add one to get a value with PASS or FAIL.</p>}
          {defs.length > 0 && (
            <table class="ms-tab">
              <thead><tr><th>Name</th><th>Limits</th>{rows.map((x, k) => <th key={k}>{x.label || 'Value'}</th>)}<th /></tr></thead>
              <tbody>{defs.map((d, i) => (
                <tr key={d.name + i}>
                  <td title={KINDS.find(k => k.kind === d.kind)?.help}>{d.name}</td>
                  <td class="ms-lim">{limits(d, rows[0]?.res[i]?.unit ?? '')}</td>
                  {rows.map((x, k) => {
                    const m = x.res[i];
                    return <td key={k} class="ms-val" title={m?.note}>{m ? val(m) : '–'} {m?.pass === true && <b class="ms-badge pass">PASS</b>}{m?.pass === false && <b class="ms-badge fail">FAIL</b>}{m?.value === null && m?.note ? <span class="ms-note"> {m.note}</span> : null}</td>;
                  })}
                  <td class="ms-act"><button class="linkbtn" onClick={() => setEdit({ at: i, def: { ...d } })}>Edit</button><span class="ms-sep" aria-hidden="true">·</span><button class="linkbtn" onClick={() => remove(i)}>Remove</button></td>
                </tr>))}</tbody>
            </table>
          )}
          {edit && <Editor def={edit.def} adding={edit.at < 0} acRun={r.kind === 'ac'} signals={sigNames} xUnit={r.kind === 'ac' ? 'Hz' : r.kind === 'tran' || r.kind === 'step' ? 's' : r.kind === 'dc' ? r.waves.xUnit ?? 'V' : ''} onDone={done} onCancel={() => setEdit(null)} />}
        </div>
      )}
    </section>
  );
}

function autoName(d: MeasureDef): string {
  const k = KINDS.find(x => x.kind === d.kind)?.label ?? d.kind;
  return `${k}${d.signal ? ` of ${d.signal}` : ''}`;
}

/** Which fields show a percent (stored as a fraction). */
const PCT = new Set(['band', 'low', 'high']);
const LABEL: Record<string, string> = { signal: 'Signal', signal2: 'Signal 2', from: 'From', to: 'To', at: 'At', band: 'Band', low: 'Lower threshold', high: 'Upper threshold', level: 'Level', edge: 'Edge', f0: 'Fundamental', harmonics: 'Harmonics', periods: 'Periods', settle: 'Settle', bw: 'Bandwidth', high_pass: 'High-pass' };
const NUMS = ['from', 'to', 'at', 'band', 'low', 'high', 'level', 'f0', 'harmonics', 'periods', 'settle', 'bw', 'high_pass'] as const;

function Editor({ def, adding, acRun, signals, xUnit, onDone, onCancel }: { def: MeasureDef; adding: boolean; acRun: boolean; signals: string[]; xUnit: string; onDone: (d: MeasureDef) => void; onCancel: () => void }) {
  const [d, setD] = useState<MeasureDef>(def);
  const [txt, setTxt] = useState<Record<string, string>>(() => {
    const t: Record<string, string> = {};
    for (const k of [...NUMS, 'min', 'max'] as const) {
      // a delay's level is a fraction shown in percent, as the thresholds (Edit showed 0.3 for 30 % and Save made it 0.3 %, HX2-4)
      const v = def[k]; if (typeof v === 'number') t[k] = String(PCT.has(k) || (k === 'level' && def.kind === 'delay') ? +(v * 100).toPrecision(6) : v);
    }
    return t;
  });
  const info = KINDS.find(k => k.kind === d.kind) ?? KINDS[0];
  const kinds = KINDS.filter(k => (k.data === 'ac') === acRun);
  const num = (k: string): number | undefined => { const s = (txt[k] ?? '').trim(); if (!s) return undefined; const v = parseEng(s); return isFinite(v) ? (PCT.has(k) ? v / 100 : v) : NaN; };
  const bad = (k: string) => { const s = (txt[k] ?? '').trim(); return !!s && !isFinite(parseEng(s)); };
  const used = new Set<string>(info.fields);
  const problems = [...used, 'min', 'max'].filter(k => k !== 'signal' && k !== 'signal2' && k !== 'edge' && k !== 'unit' && bad(k));
  const needs = (info.fields.includes('at') && num('at') === undefined) ? 'Give the position.' : !(d.signal ?? '').trim() && d.kind !== 'loss' ? 'Pick a signal.' : (info.fields.includes('signal2') && !(d.signal2 ?? '').trim()) ? 'Fill Signal 2.' : '';
  const build = (): MeasureDef => {
    const out: MeasureDef = { name: d.name, kind: d.kind, signal: (d.signal ?? '').trim() };
    if (info.fields.includes('signal2')) out.signal2 = (d.signal2 ?? '').trim();
    for (const k of NUMS) if (info.fields.includes(k)) { const v = num(k); if (v !== undefined && isFinite(v)) out[k] = d.kind === 'delay' && k === 'level' ? v / 100 : v; }
    if (info.fields.includes('edge') && d.edge === 'fall') out.edge = 'fall';
    if (info.fields.includes('unit') && d.unit === 'dB') out.unit = 'dB';
    // a fundamental saved by name or as auto (no field here) is kept while no f0 is given
    if (isFourierKind(d.kind) && out.f0 === undefined && d.fund !== undefined) out.fund = d.fund;
    const lo = num('min'), hi = num('max');
    if (lo !== undefined && isFinite(lo)) out.min = lo;
    if (hi !== undefined && isFinite(hi)) out.max = hi;
    return out;
  };
  const unitOf = (k: string) => PCT.has(k) || (k === 'level' && d.kind === 'delay') ? '%' : k === 'level' ? 'dB' : (k === 'from' || k === 'to' || k === 'at') ? xUnit : k === 'f0' || k === 'bw' || k === 'high_pass' ? 'Hz' : k === 'settle' ? 's' : '';
  return (
    <form class="ms-ed" onSubmit={e => { e.preventDefault(); if (!problems.length && !needs) onDone(build()); }} aria-label={adding ? 'Add a measurement' : 'Edit the measurement'}>
      <label>Name<input class="input" value={d.name} placeholder={autoName(d)} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setD(x => ({ ...x, name: v })); }} /></label>
      <label>Measure<select class="input" value={d.kind} onChange={e => { const v = (e.currentTarget as HTMLSelectElement).value; setD(x => ({ ...x, kind: v })); }}>{kinds.map(k => <option key={k.kind} value={k.kind}>{k.label}</option>)}</select></label>
      <label>{d.kind === 'efficiency' ? 'Output power' : d.kind === 'loss' ? 'Part' : 'Signal'}
        {d.kind === 'efficiency'
          ? <input class="input" value={d.signal ?? ''} placeholder='"Vout"*"Iout"' spellcheck={false} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setD(x => ({ ...x, signal: v })); }} />
          : <><input class="input" value={d.signal ?? ''} list="ms-sig" spellcheck={false} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setD(x => ({ ...x, signal: v })); }} /><datalist id="ms-sig">{signals.map(s => <option key={s} value={s} />)}</datalist></>}
      </label>
      {info.fields.includes('signal2') && <label>{d.kind === 'efficiency' ? 'Input power' : 'Second signal'}<input class="input" value={d.signal2 ?? ''} list="ms-sig" placeholder={d.kind === 'efficiency' ? '-"Vin"*"Iin"' : ''} spellcheck={false} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setD(x => ({ ...x, signal2: v })); }} /></label>}
      {info.fields.filter(k => k !== 'signal' && k !== 'signal2' && k !== 'edge' && k !== 'unit').map(k => (
        <label key={k}>{LABEL[k]}{unitOf(k) ? ` (${unitOf(k)})` : ''}<input class={'input' + (bad(k) ? ' bad' : '')} value={txt[k] ?? ''} placeholder={k === 'band' ? '2' : k === 'low' ? '10' : k === 'high' ? '90' : k === 'level' && d.kind === 'delay' ? '50' : k === 'from' ? 'start of the run' : k === 'to' ? 'end of the run' : k === 'f0' ? 'from the run' : k === 'harmonics' ? '9' : k === 'periods' ? '1' : k === 'settle' ? '0' : k === 'bw' ? 'whole window' : k === 'high_pass' ? '0' : ''} spellcheck={false} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setTxt(x => ({ ...x, [k]: v })); }} /></label>
      ))}
      {info.fields.includes('edge') && <label>Edge<select class="input" value={d.edge ?? 'rise'} onChange={e => { const v = (e.currentTarget as HTMLSelectElement).value; setD(x => ({ ...x, edge: v })); }}><option value="rise">Rising</option><option value="fall">Falling</option></select></label>}
      {info.fields.includes('unit') && <label>Unit<select class="input" value={d.unit === 'dB' ? 'dB' : '%'} onChange={e => { const v = (e.currentTarget as HTMLSelectElement).value; setD(x => ({ ...x, unit: v === 'dB' ? 'dB' : undefined })); }}><option value="%">%</option><option value="dB">dB</option></select></label>}
      <label>Lowest allowed<input class={'input' + (bad('min') ? ' bad' : '')} value={txt.min ?? ''} placeholder="no limit" spellcheck={false} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setTxt(x => ({ ...x, min: v })); }} /></label>
      <label>Highest allowed<input class={'input' + (bad('max') ? ' bad' : '')} value={txt.max ?? ''} placeholder="no limit" spellcheck={false} onInput={e => { const v = (e.currentTarget as HTMLInputElement).value; setTxt(x => ({ ...x, max: v })); }} /></label>
      <p class="ms-help">{info.help}{d.kind === 'efficiency' || d.kind === 'delay' ? ' Signals are the probe labels.' : ''}{(problems.length || needs) ? <b class="badtxt"> {problems.length ? 'Some fields are not numbers. Use plain values or SI prefixes such as 2m or 1k.' : needs}</b> : null}</p>
      <div class="ms-btns"><button class="btn2 sm pri" type="submit" disabled={problems.length > 0 || !!needs}>{adding ? 'Add' : 'Save'}</button><button class="btn2 sm" type="button" onClick={onCancel}>Cancel</button></div>
    </form>
  );
}
