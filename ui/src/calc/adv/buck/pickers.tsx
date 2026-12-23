// The two library pickers of the buck / boost Advanced view (mockup the design mockup): inductor and
// regulator. Each ranks every library part by running the whole design with it (model.ts rankLib / rankRegs); no cost
// or score column, the rank follows the engineering figures (loss, temperature rise, footprint, margins).
import { useMemo } from 'preact/hooks';
import { PickerShell, Card, Group, F2, Sub, Num, Pills, Check, Checks, Spec, Warn, Note, Table, Legend, Plot, Btn, Acts, Tag, Tiles, Icon, Pre, type SrcTag } from '../kit';
import * as M from './model';
import type { Design, Result } from './model';
import type { Libs } from './lib';
import type { AdvViewProps, CalcContext } from '../../types';
import { benchSpec, compareSpec } from './place';
import { regPlacement, regPlaceable } from './regplace';

type PlaceFn = AdvViewProps['place'];

const { eng, pct } = M;
type SetFn = (p: Record<string, any>) => void;
const sizeTxt = (q: M.LibInd) => q.sz.map(x => (isFinite(x) ? x : '?')).join('×');
const simTag = (q: M.LibInd) => (q.sim === 'pspice' ? <Tag src={{ c: 'a', t: 'PSpice' }} /> : q.satModel ? <Tag src={{ c: 'm', t: 'saturates' }} /> : <Tag src={{ c: 'd', t: 'no sat.' }} />);
const stOf = (x: { fail: boolean; warn: boolean | number }) => (x.fail ? 'bad' : x.warn ? 'warn' : 'ok') as 'ok' | 'warn' | 'bad';
const word = (s: 'ok' | 'warn' | 'bad') => <span class={s}>{{ ok: 'Passes', warn: 'Marginal', bad: 'Fails' }[s]}</span>;
const Stat = ({ a, b, c }: { a: string; b: string; c?: string }) => <><div class="adv-buck-stat"><span>{a}</span><span>{b}</span></div>{c ? <div class="adv-buck-statn">{c}</div> : null}</>;

/* ---------------------------------------------------------------- inductor */
export function IndPicker({ d, r, a, set, full, libs, onClose, place }: { d: Design; r: Result; a: any; set: SetFn; full: boolean; libs: Libs | null; onClose: () => void; place: PlaceFn }) {
  const pick = a.pick ?? {};
  const pk: M.Pick = { ...pick, vend: pick.vend ?? {}, ...(pick.auto !== false ? M.pickWindow(r.lReq) : {}) };
  const rows = useMemo(() => (libs ? M.rankLib(d, libs.inds, pk) : []), [r, libs, JSON.stringify(pk)]);
  const B = r.B, p = d.p, compact = !full;
  const sel = rows.find(x => x.q.id === pk.sel) ?? rows.find(x => !x.fail && !x.noData) ?? rows[0];
  const nPass = rows.filter(x => !x.fail && !x.noData).length;
  const list = pk.hideFail ? rows.filter(x => !x.fail) : rows;
  const vendors = libs ? [...new Set(libs.inds.map(q => q.vendor))] : [];
  const num = (k: keyof M.Pick, label: string, unit: string, scale = 1) => <Num label={label} value={pk[k] as number} unit={unit} scale={scale} digits={3} onChange={x => set({ [`pick.${k}`]: x, ...(k === 'lmin' || k === 'lmax' ? { 'pick.auto': false, 'pick.lmin': pk.lmin, 'pick.lmax': pk.lmax, [`pick.${k}`]: x } : {}) })} />;
  const filters = <>
    <Group title="Filters from the design" badge={`${nPass} pass`} badgeState="ok">
      <F2>{num('lmin', 'L from', 'µH', 1e-6)}{num('lmax', 'L to', 'µH', 1e-6)}{num('isatM', '30 % drop ≥ limit ×', '×')}{num('irmsM', 'Rated ≥ RMS ×', '×')}{num('side', 'Largest side', 'mm')}{num('hmax', 'Height', 'mm')}</F2>
      <Sub>Vendor</Sub>
      <span class="adv-pills">{vendors.map(v => { const on = pk.vend[v] !== false; return <button key={v} class={'adv-pill sm' + (on ? ' on' : '')} aria-pressed={on} onClick={() => set({ 'pick.vend': { ...pk.vend, [v]: !on } })}>{v}</button>; })}</span>
      <div class="adv-buck-mt"><Check label="Saturation in the model only" on={!!pk.satOnly} onChange={x => set({ 'pick.satOnly': x })} /><Check label="Parts with no Isat in the catalog" on={!!pk.noIsat} onChange={x => set({ 'pick.noIsat': x })} /><Check label="Hide parts that fail" on={!!pk.hideFail} onChange={x => set({ 'pick.hideFail': x })} /></div>
    </Group>
    <Group title="Library">{libs ? <>{libs.indStats.map(([x, y, z]) => <Stat key={x} a={x} b={y} c={z} />)}<Note>{libs.indFrom === 'sample' ? `Sample in this view: ${libs.inds.length} catalog parts.` : `${libs.inds.length.toLocaleString('en-US')} power inductors from the model catalog.`}</Note></> : <Note>Loading the library.</Note>}</Group>
    <Group title="Sources">
      <div class="adv-buck-src"><Tag src="m" /> the vendor SPICE model<br /><Tag src="d" /> datasheet value<br /><Tag src="h" /> model header, description or case code<br /><Tag src="a" /> estimate: one rating in the catalog</div>
      <Note>Ranked by inductor loss, temperature rise, footprint and Isat margin. Parts that fail a check are last.</Note>
    </Group>
  </>;
  let n = 0;
  const head = compact ? ['#', 'Part', 'L', 'I 30 % hot', 'Irms', 'L at limit', 'Loss', 'ΔT', ''] : ['#', 'Part', 'L', 'I 30 % hot', 'Irms', 'DCR', 'L at limit', 'Loss', 'ΔT', 'Eff.', 'Simulate', ''];
  const body = list.map(x => {
    const q = x.q, part = <span class="adv-buck-pn">{q.mpn}<span class="sub">{q.vendor} {q.fam} · {sizeTxt(q)} mm{x.sizeBad ? <span class="warn"> · size {x.sizeBad === 'unknown' ? 'unknown' : 'implausible'}</span> : null}</span></span>;
    if (x.noData) return [<span />, part, eng(q.L, 'H'), <span class="adv-buck-muted">no Isat or Irms in the catalog</span>, ...Array(head.length - 4).fill('')];
    if (!x.fail) n++;
    const isrc = q.isat?.src ?? 'a', rsrc = q.irms?.src ?? 'a';
    return [x.fail ? '–' : String(n), part, <>{eng(q.L, 'H', 2)} <span class="sub">±{q.tol} %</span></>,
      <>{eng(x.i30hot, 'A')}<Tag src={{ c: isrc, t: isrc === 'a' ? '?' : isrc.toUpperCase() }} /></>, <>{eng(q.irms!.v, 'A')}<Tag src={{ c: rsrc, t: rsrc === 'a' ? '?' : rsrc.toUpperCase() }} /></>, ...(compact ? [] : [eng(q.dcr, 'Ω')]),
      <span class={x.Llim < 0.5 ? 'bad' : x.Llim < 0.7 ? 'warn' : ''}>{pct(x.Llim, 0)}</span>, eng(x.r!.Pind, 'W'), `${x.r!.dTind.toFixed(0)} °C`,
      ...(compact ? [] : [pct(x.r!.C[1].eta), simTag(q)]), <Icon st={stOf(x)} />];
  });
  const table = <Card title="Ranked parts" right={<span class="ok">{nPass} of {rows.length} pass</span>} scroll>
    {libs ? <Table head={head} rows={body} left={[1]} onRow={i => set({ 'pick.sel': list[i].q.id, 'pick.place': false })} rowCls={i => [list[i].fail ? 'fail' : '', list[i] === sel ? 'sel' : ''].join(' ')} title={i => list[i].why.join('. ')} /> : <Note>Loading the library.</Note>}
    {libs && !rows.length ? <Note>No part matches the filters. Widen the L window, the size or the vendors.</Note> : null}
  </Card>;
  const detail = <Card title={sel ? <span class="adv-buck-ttl">{sel.q.mpn} <span>{sel.q.vendor}</span></span> : 'Part'} right={sel && !sel.noData ? word(stOf(sel)) : undefined} scroll>
    {sel ? <IndDetail x={sel} r={r} ta={p.ta} pk={pk} set={set} place={place} onUse={() => { set({ ind: { ...M.indFromLib(sel.q), mpn: sel.q.mpn }, picker: '' }); onClose(); }} /> : <Note>Pick a row.</Note>}
  </Card>;
  const plot = <Card title="L vs I(L), top parts" fit>{libs ? <LibPlot rows={rows} r={r} sel={sel} fill w={compact ? 520 : 700} h={compact ? 260 : 270} /> : null}</Card>;
  const cmp = <Card title="Top 3, curve against the vendor model" scroll><LibCompare d={d} rows={rows} r={r} compact={compact} place={place} /></Card>;
  const need = <>{B ? 'Boost' : 'Buck'} {eng(r.vins[0], 'V')} to {eng(r.vins[2], 'V')} in, {eng(p.vout, 'V')} out, {eng(p.ioutMax, 'A')}, {eng(p.fs, 'Hz')} · L ≥ <b>{eng(r.lReq, 'H')}</b> · peak <b>{eng(r.wPk.Ipk, 'A')}</b> full load, <b>{eng(r.IpkLim, 'A')}</b> at the limit · RMS <b>{eng(r.ILrmsW, 'A')}</b></>;
  const right = <span class="adv-hp"><span class="l">Rank for</span><Pills value={pk.prio ?? 'bal'} options={Object.entries(M.PRIO).map(([k, v]) => [k, v.t]) as [string, string][]} onChange={v => set({ 'pick.prio': v })} /></span>;
  return <PickerShell title="Inductor from library" need={need} right={right} onBack={onClose} filters={filters} table={table} detail={detail} bottomLeft={plot} bottomRight={cmp} />;
}
function IndDetail({ x, r, ta, pk, set, onUse, place }: { x: M.Ranked; r: Result; ta: number; pk: M.Pick; set: SetFn; onUse: () => void; place: PlaceFn }) {
  const q = x.q, c = q.curve;
  const sat = c ? (c.k === 'tanh' ? <>{eng(M.iAtDrop(c, 0.1), 'A')} at 10 % · {eng(M.iAtDrop(c, 0.2), 'A')} at 20 % · {eng(M.iAtDrop(c, 0.3), 'A')} at 30 %<Tag src={{ c: 'm', t: 'model tanh' }} /></> : q.ck === 'assume' ? <>Imax {eng(q.isat!.v, 'A')} (drop not stated)<Tag src="a" /></> : <>{q.isat?.i10 ? `${eng(q.isat.i10, 'A')} at 10 % · ` : ''}{q.isat ? `${eng(q.isat.v, 'A')} at ${q.isat.drop} %` : `${eng(M.iAtDrop(c, 0.3), 'A')} at 30 %`}<Tag src={q.ck === 'model' ? 'm' : 'd'} /></>) : 'not in the catalog';
  const rows: { k: string; v: any }[] = [
    { k: 'Inductance', v: <>{eng(q.L, 'H')} ±{q.tol} %{q.Lm !== q.L ? ` · model ${eng(q.Lm, 'H')}` : ''}<Tag src={q.vendor === 'Murata' ? 'h' : 'm'} /></> },
    { k: 'Saturation', v: sat },
    { k: 'Rated current (40 K)', v: q.irms ? <>{eng(q.irms.v, 'A')}<Tag src={q.irms.src} /></> : '–' },
    { k: 'DCR', v: <>{eng(q.dcr, 'Ω')} typ<Tag src={q.vendor === 'Murata' ? 'h' : 'm'} /> · {eng(q.dcrMax ?? q.dcr * M.DCR_MAX, 'Ω')} max{q.dcrMax ? <Tag src="d" /> : <Tag src={{ c: 'a', t: 'est.' }} />}</> },
    { k: 'Cp, Rp (model)', v: q.cp ? <>{eng(q.cp, 'F')}, {eng(q.rp ?? Infinity, 'Ω')} · SRF {eng(1 / (2 * Math.PI * Math.sqrt(q.Lm * q.cp)), 'Hz')}<Tag src="m" /></> : 'inside the encrypted model' },
    { k: 'Size', v: <>{sizeTxt(q)} mm<Tag src={{ c: q.szSrc as any, t: q.szSrc === 'h' ? (q.szHow ?? (q.vendor === 'Vishay' ? 'case code' : 'header')) : q.szSrc === 'd' ? 'datasheet' : q.szSrc === 'm' ? 'model' : 'est.' }} /></> },
    { k: 'Simulate', v: q.sim === 'pspice' ? 'vendor model in PSpice (encrypted)' : q.sim === 'broken' ? 'the vendor model does not run' : q.satModel ? 'vendor model, saturates' : 'vendor model has no saturation' },
    { k: 'Live view', v: q.live === 'none' ? 'no equivalent' : `${q.live}: ${q.liveHow}` },
  ];
  return <>
    <Spec rows={rows} />
    {x.noData ? null : <div class="adv-buck-mt"><Tiles items={[
      { k: 'L at full load', v: pct(x.Lpk, 0), s: `100 °C, ${eng(r.wPk.Ipk, 'A')}` },
      { k: 'L at the limit', v: pct(x.Llim, 0), state: x.Llim < 0.5 ? 'bad' : x.Llim < 0.7 ? 'warn' : undefined, s: `100 °C, ${eng(x.r!.IpkLim, 'A')}` },
      { k: 'Loss in L', v: eng(x.r!.Pind, 'W'), s: `${x.lossPct.toFixed(1)} % of Pout` },
      { k: 'Rise', v: `${x.r!.dTind.toFixed(0)} °C`, state: ta + x.r!.dTind > 105 ? 'warn' : undefined, s: `hot spot ${(ta + x.r!.dTind).toFixed(0)} °C` },
    ]} /></div>}
    {!x.noData && x.why.length ? <Warn items={[`${x.why.map(w => w[0].toUpperCase() + w.slice(1)).join('. ')}.`]} /> : null}
    <Acts>{q.curve && q.irms ? <Btn pri onClick={onUse}>Use this part</Btn> : null}<Btn onClick={() => { const b = benchSpec(q, r); place(`Measure L(I) of ${q.mpn}`, (c: CalcContext) => b.ops(c), b.open); }} title={q.sim === 'pspice' ? 'The model is encrypted: Simulate runs the bench only in PSpice for TI' : 'A 1 A/µs current ramp through the vendor model'}>Measure L(I)</Btn><Btn onClick={() => set({ 'pick.place': !pk.place })}>{pk.place ? 'Hide the placement' : 'Placement'}</Btn></Acts>
    {q.sim === 'pspice' ? <Note>The model is encrypted: Simulate runs it, and the L(I) bench, only in PSpice for TI.</Note> : null}
    {pk.place ? <>
      {/^W[üu]rth/.test(q.vendor) ? <div class="adv-buck-mt"><Pills small value={pk.placeAs ?? 'fit'} options={[['fit', 'Fitted inductor with saturation'], ['vendor', 'Vendor model as is']]} onChange={v => set({ 'pick.placeAs': v })} /></div> : null}
      <Pre>{placeText(q, pk.placeAs ?? 'fit')}</Pre>
    </> : null}
  </>;
}
/** what the part is placed as: the fitted built-in inductor (vendor network plus the curve as lisat) or the vendor model */
export function placeText(q: M.LibInd, placeAs: string): string {
  const fit = { l: q.Lm.toExponential(3), dcr: +q.dcr.toPrecision(3), cp: (q.cp ?? 0).toExponential(3), rp: q.rp ?? 1e12 };
  const lis = q.curve ? JSON.stringify(M.lisatPts(q.curve)) : 'none (no Isat in the catalog)';
  const head = `"modelId": "${q.id}", "model": "${q.model}",\n "lib": "${q.lib}"`;
  if (/^W[üu]rth/.test(q.vendor) && placeAs === 'fit') return `{ "type": "ind", "id": "L1", "p": {\n "l": ${fit.l}, "dcr": ${fit.dcr}, "cp": ${fit.cp}, "rp": ${fit.rp},\n "lisat": ${lis},\n "tol": ${q.tol}, "mpn": "${q.mpn}", ${head} } }\nSimulate and the live view run the vendor model's\nnetwork plus the datasheet saturation.`;
  if (q.sim === 'pspice') return `{ "type": "subckt", "id": "L1", "p": { ${head},\n "libSource": "raw", "pinmap": [0, 1] } }\nSimulate runs the encrypted model in PSpice for TI.\nThe live view has no equivalent.`;
  return `{ "type": "subckt", "id": "L1", "p": { ${head},\n "libSource": "raw", "pinmap": [0, 1],\n "equiv": { "type": "ind", "p": { "l": ${fit.l}, "dcr": ${fit.dcr}, "cp": ${fit.cp}, "rp": ${fit.rp},\n   "lisat": ${lis} } } } }\nSimulate runs the vendor model${q.satModel ? ' (it saturates)' : ' (no saturation)'}. The live view runs the\nequivalent${q.curve ? ' with the lisat curve' : ''}.`;
}
function LibPlot({ rows, r, sel, fill, w, h }: { rows: M.Ranked[]; r: Result; sel?: M.Ranked; fill?: boolean; w: number; h: number }) {
  const top = rows.filter(x => !x.fail && !x.noData).slice(0, 4);
  if (sel && !sel.noData && sel.q.curve && !top.includes(sel)) top.push(sel);
  const cols = ['#3B82F6', '#A783E3', '#FFE14D', '#22C55E', '#EF4444'];
  if (!top.length) return <Note>No part passes. Widen the filters.</Note>;
  const I1 = Math.max(r.IpkLim * 1.9, ...top.map(x => Math.min(M.iAtDrop(x.q.curve!, 0.3) * 1.15, r.IpkLim * 3)));
  const series = top.map((x, k) => { const pts: [number, number][] = []; for (let i = 0; i <= 80; i++) { const I = I1 * i / 80; pts.push([I, x.q.L * M.curveRatio(x.q.curve!, I / M.MAT[x.q.mat].t100) * 1e6]); }
    return { pts, c: x === sel ? '#FF6B00' : cols[k], w: x === sel ? 2.6 : 1.6, dash: x.q.ck === 'model' ? '' : x.q.ck === 'assume' ? '2 3' : '6 3' }; });
  const lmax = Math.max(...top.map(x => x.q.L)) * 1.12e6;
  return <>
    <Legend items={top.map((x, k) => [x === sel ? '#FF6B00' : cols[k], x.q.mpn, x.q.ck !== 'model'] as [string, string, boolean])} />
    <Plot fill={fill} o={{ w, h, series, xl: 'I(L) (A), 100 °C', yl: 'L (µH)', fx: v => String(+v.toPrecision(3)), fy: v => String(+v.toPrecision(3)), yr: [0, lmax], xr: [0, I1],
      vl: [{ x: r.wPk.Ipk, c: '#22C55E', t: `full load ${eng(r.wPk.Ipk, 'A')}` }, { x: r.IpkLim, c: '#F59E0B', t: `limit ${eng(r.IpkLim, 'A')}`, dy: 14 }, { x: r.IpkSS, c: '#888', t: `start-up ${eng(r.IpkSS, 'A')}`, dy: 28 }],
      hl: [{ y: r.lReq * 1e6, c: '#888', t: `needed ${eng(r.lReq, 'H')}` }] }} />
    <Note>Solid: the vendor model's curve. Dashed: datasheet 10 % and 30 % points. Dotted: one rating. Currents at 100 °C.</Note>
  </>;
}
function LibCompare({ d, rows, r, compact, place }: { d: Design; rows: M.Ranked[]; r: Result; compact?: boolean; place: PlaceFn }) {
  const res = useMemo(() => M.libCompare(d, rows, r), [rows]);
  if (!res.length) return <Note>No part passes. Widen the filters.</Note>;
  const w = r.wPk, cmp = useMemo(() => compareSpec(d, r, rows), [rows]);
  const cell = (a: number, b: number | null | undefined, u: string) => <>{eng(a, u)}<span class="sub">{b === null || b === undefined ? 'PSpice' : eng(b, u)}</span></>;
  return <>
    <Note>The three best parts at the worst-peak corner, Vin {eng(w.vin, 'V')}, {eng(w.iout, 'A')}. Top line: the calculator with the part's curve. Second line: the vendor model in Simulate.</Note>
    <Table head={['Part', 'Peak I(L)', 'Ripple', 'L at peak', 'Loss in L', ...(compact ? [] : ['Simulate'])]} left={[0]} rows={res.map(({ x, calc, asIs }) => [
      <span class="adv-buck-pn">{x.q.mpn}<span class="sub">{x.q.vendor} {x.q.fam}</span></span>, cell(calc.Ipk, asIs?.Ipk, 'A'), cell(calc.dI, asIs?.dI, 'A'), cell(calc.L, asIs?.L, 'H'), cell(calc.Pdcr + calc.Pcore, asIs ? asIs.Pdcr + asIs.Pcore : null, 'W'), ...(compact ? [] : [simTag(x.q)])])} />
    {res.some(o => o.asIs && !o.x.q.satModel) ? <Warn items={['A Würth or TDK vendor model has no saturation, so Simulate shows a lower peak than the part reaches. Place it as the fitted inductor to see the real peak.']} /> : null}
    <Acts><Btn pri disabled={!cmp} onClick={() => cmp && place('Compare the top 3 in simulation', (c: CalcContext) => cmp.ops(c), cmp.open)}>Compare top 3 in simulation</Btn></Acts>
    {cmp ? <Note>Places the stage three times, with {cmp.run.map(x => x.q.mpn).join(', ')} as their vendor models, and runs one transient. Limits come from the second line.{cmp.skipped.length ? ` PSpice only, left out: ${cmp.skipped.map(x => x.q.mpn).join(', ')}.` : ''}</Note> : <Note>None of the passing parts runs without PSpice.</Note>}
  </>;
}

/* ---------------------------------------------------------------- regulator */
export function RegPicker({ d, r, a, set, full, libs, onClose, place }: { d: Design; r: Result; a: any; set: SetFn; full: boolean; libs: Libs | null; onClose: () => void; place: PlaceFn }) {
  const rp: M.RegPick = { vinM: 1.1, rect: 'any', kind: 'any', simOnly: false, hideFail: false, sel: null, ...(a.rp ?? {}) };
  const rows = useMemo(() => (libs ? M.rankRegs(d, libs.regs, rp) : []), [r, libs, JSON.stringify(rp), d.stage]);
  const B = r.B, p = d.p, compact = !full;
  const sel = rows.find(x => x.q.id === rp.sel) ?? rows.find(x => !x.fail) ?? rows[0];
  const nPass = rows.filter(x => !x.fail).length;
  const list = rp.hideFail ? rows.filter(x => !x.fail) : rows;
  const filters = <>
    <Group title="Filters" badge={`${nPass} pass`} badgeState="ok">
      <Sub>Topology</Sub><Pills small value="t" options={[['t', B ? 'Boost' : 'Buck']]} onChange={() => undefined} />
      <div class="adv-buck-mt"><F2><Num label="Vin max margin" value={rp.vinM} unit="×" onChange={x => set({ 'rp.vinM': x })} /></F2></div>
      <Sub>Rectifier</Sub><Pills small value={rp.rect} options={[['any', 'Any'], ['sync', 'Synchronous'], ['diode', 'Diode']]} onChange={v => set({ 'rp.rect': v })} />
      <Sub>Type</Sub><Pills small value={rp.kind} options={[['any', 'Any'], ['conv', 'Converter'], ['ctrl', 'Controller']]} onChange={v => set({ 'rp.kind': v })} />
      <div class="adv-buck-mt"><Check label="Runs in ngspice" on={!!rp.simOnly} onChange={x => set({ 'rp.simOnly': x })} /><Check label="Hide failing parts" on={!!rp.hideFail} onChange={x => set({ 'rp.hideFail': x })} /></div>
    </Group>
    <Group title="Library">{libs ? <>{libs.regStats.map(([x, y]) => <Stat key={x} a={x} b={y} />)}<Note>{libs.regFrom === 'sample' ? `Sample of ${libs.regs.length} parts in this view.` : `${libs.regs.length.toLocaleString('en-US')} switching regulators from the model catalog.`}</Note></> : <Note>Loading the library.</Note>}</Group>
    <Group title="Sources">
      <div class="adv-buck-src"><Tag src={{ c: 'd', t: 'D' }} /> ti.com product page<br /><Tag src={{ c: 'h', t: 'H' }} /> model pins or header<br /><Tag src={{ c: 'm', t: 'M' }} /> averaged model<br /><Tag src={{ c: 'a', t: 'est.' }} /> estimate</div>
      <Note>Ranked by total loss at Vin nominal, then warnings. Each row runs the design with that part.</Note>
    </Group>
  </>;
  const head = compact ? ['#', 'Part', 'Vin', 'Iout / limit', 'fs', 'Eff.', ''] : ['#', 'Part', 'Vin', 'Iout / limit', 'fs', 'Control', 'Rds(on)', 'Comp.', 'Eff.', 'Simulate', ''];
  let n = 0;
  const src = (q: M.Reg, f: string, def: 'm' | 'd' | 'h' | 'a' = 'd'): SrcTag => { const c = (q.src?.[f] as any) || def; return { c, t: String(c).toUpperCase() === 'A' ? 'est.' : String(c).toUpperCase() }; };
  const body = list.map(x => {
    const q = x.q;
    if (!x.fail) n++;
    const cur = q.kind === 'ctrl' ? 'ext. FETs' : B ? (q.ilim ? `${eng(q.ilim, 'A')} sw` : 'n/s') : q.iout ? eng(q.iout, 'A') : 'n/s';
    return [x.fail ? '–' : String(n), <span class="adv-buck-pn">{q.mpn}<span class="sub">{q.kind === 'ctrl' ? 'controller' : 'converter'}, {q.sync ? 'sync' : 'diode'} · {q.pkg}</span></span>,
      <>{q.vin[0]} to {q.vin[1]} V<Tag src={src(q, 'vin')} /></>, cur, M.fsTxt(q), ...(compact ? [] : [M.ctlTxt(q.ctl)]),
      ...(compact ? [] : [q.kind === 'ctrl' ? 'ext.' : q.rds[0] ? `${eng(q.rds[0], 'Ω', 2)}${q.rds[1] ? ' / ' + eng(q.rds[1], 'Ω', 2) : ''}` : 'n/s', q.comp === 'ext' ? 'COMP' : 'int.']),
      pct(x.eta), ...(compact ? [] : [q.st === 'pspice' ? <Tag src={{ c: 'a', t: 'PSpice' }} /> : q.st === 'converted' ? <Tag src={{ c: 'm', t: 'conv.' }} /> : q.st === 'broken' ? <Tag src={{ c: 'a', t: 'broken' }} /> : <Tag src={{ c: 'm', t: 'ngspice' }} />]),
      <Icon st={x.fail ? 'bad' : x.warn > 2 ? 'warn' : 'ok'} />];
  });
  const table = <Card title="Ranked regulators" right={<span class="ok">{nPass} of {rows.length} pass</span>} scroll>
    {libs ? <Table head={head} rows={body} left={[1]} onRow={i => set({ 'rp.sel': list[i].q.id })} rowCls={i => [list[i].fail ? 'fail' : '', list[i] === sel ? 'sel' : ''].join(' ')} title={i => list[i].why.join('. ')} /> : <Note>Loading the library.</Note>}
    {libs && !rows.length ? <Note>{`No ${B ? 'boost' : 'buck'} regulator matches the filters.`}</Note> : null}
  </Card>;
  const q = sel?.q;
  const use = () => { if (!sel) return; const d2 = sel.d; set({ p: d2.p, sw: d2.sw, rect: d2.rect, ctl: d2.ctl, reg: sel.q, picker: '' }); onClose(); };
  const detail = <Card title={q ? <span class="adv-buck-ttl">{q.mpn} <span>{q.vendor}</span></span> : 'Part'} right={sel ? word(sel.fail ? 'bad' : 'ok') : undefined} scroll>
    {q ? <>
      <Spec rows={[
        { k: 'Input', v: <>{q.vin[0]} to {q.vin[1]} V</>, src: src(q, 'vin') }, { k: 'Output', v: <>{q.vout[0] || 0} to {q.vout[1] >= 1e9 ? 'n/s' : q.vout[1]} V</>, src: src(q, 'vout') },
        { k: q.kind === 'ctrl' ? 'Current' : B ? 'Switch current limit' : 'Output current', v: q.kind === 'ctrl' ? 'external FETs' : B ? (q.ilim ? `${eng(q.ilim, 'A')}${q.ilimProg ? ', set by RILIM' : ''}` : 'not in catalog') : (q.iout ? eng(q.iout, 'A') : 'not in catalog'), src: q.kind === 'ctrl' ? undefined : src(q, B ? 'ilim' : 'iout') },
        { k: 'Switching frequency', v: M.fsTxt(q), src: src(q, 'fs') }, { k: 'Control', v: M.ctlTxt(q.ctl), src: q.ctl ? src(q, 'ctl') : undefined }, { k: 'Rectifier', v: q.sync ? 'synchronous' : 'external diode', src: src(q, 'sync') },
        { k: 'Rds(on)', v: q.kind === 'ctrl' ? 'external FETs' : q.rds[0] ? `${eng(q.rds[0], 'Ω')}${q.rds[1] ? ' / ' + eng(q.rds[1], 'Ω') : ''}` : 'n/s', src: q.rds[0] && q.kind !== 'ctrl' ? src(q, 'rds') : undefined },
        { k: 'Min on-time', v: q.ton ? eng(q.ton, 's') : 'not in catalog', src: q.ton ? src(q, 'ton', 'm') : undefined }, { k: 'Compensation', v: q.comp === 'ext' ? 'external, COMP pin' : 'internal', src: src(q, 'comp', 'h') },
        { k: 'Soft-start', v: q.ss }, { k: 'Vref', v: q.vref ? `${q.vref} V` : 'n/s', src: q.vref ? src(q, 'vref', (q.vrefSrc as any) || 'd') : undefined }, { k: 'Package', v: q.pkg, src: src(q, 'pkg') },
        { k: 'Model', v: `${q.model}${q.avg ? `, averaged ${q.avg}` : ''}` }, { k: 'Simulate', v: M.simTxt(q) },
      ]} />
      {sel!.why.length ? <Warn items={[`${sel!.why.join('. ')}.`]} /> : null}
      <Acts><Btn pri onClick={use}>Use this part</Btn></Acts>
    </> : <Note>No part matches the filters.</Note>}
  </Card>;
  const checks = <Card title="Chip checks" scroll>{sel ? <>
    <Checks rows={sel.rows} />
    <Note>With {sel.q.mpn}: fs {eng(sel.d.p.fs, 'Hz')}, limit {eng(sel.d.p.ilim, 'A')}, {sel.d.rect === 'sync' ? 'synchronous' : 'diode'}, {M.ctlTxt(sel.d.ctl).toLowerCase()}. Inductor check: {sel.ind.bad ? 'fails' : sel.ind.warn ? 'marginal' : 'passes'}.</Note>
  </> : null}</Card>;
  const vref: number | null = sel ? (sel.q.vref ?? (a.rp?.vrefIn?.[sel.q.id] ?? null)) : null;
  const pc = sel ? regPlaceable(sel.q, d.stage, vref) : null;
  const plc = sel && pc?.ok ? regPlacement(sel.d, sel.r, sel.q, vref) : null;
  const circuit = <Card title="Circuit" scroll>{sel ? <>
    <Pre>{M.regPlaceLines(sel.d, sel.q).join('\n')}</Pre>
    {sel.q.vref || sel.q.kind === 'ctrl' ? null : <div class="adv-buck-mt"><F2><Num label="Vref (datasheet)" value={vref ?? NaN} unit="V" onChange={x => set({ [`rp.vrefIn.${sel.q.id}`]: x })} /></F2></div>}
    <Acts><Btn pri disabled={!plc} title={pc?.why} onClick={() => plc && place(`Place ${sel.q.mpn}`, (c: CalcContext) => plc.ops(c), plc.open)}>Place with this model</Btn></Acts>
    {pc && !pc.ok ? <Warn items={[pc.why!]} /> : null}
    {pc?.ok && pc.open.length ? <Note>Left open: {pc.open.join(', ')}. Set them as the datasheet says.</Note> : null}
    <Note>{sel.q.st === 'pspice' ? 'The model is encrypted: Simulate runs it only in PSpice for TI.' : sel.q.st === 'broken' ? 'The model does not run in ngspice.' : `The model loads in ngspice${sel.q.st === 'converted' ? ' after the BetterSPICE conversion' : ''}. No tested bench for this circuit. If ngspice finds no operating point, set Start from initial conditions to Yes in Setup (F6).`}{sel.q.avg ? ` The averaged model ${sel.q.avg} gives the loop response in seconds.` : ''} The live view keeps the ideal-switch stage of the Verify tab.</Note>
  </> : null}</Card>;
  const need = <>{B ? 'Boost' : 'Buck'} {eng(r.vins[0], 'V')} to {eng(r.vins[2], 'V')} in, {eng(p.vout, 'V')} out, {eng(p.ioutMax, 'A')} · Vin max <b>{eng(r.vins[2] * rp.vinM, 'V')}</b> with margin · peak <b>{eng(r.wPk.Ipk, 'A')}</b> · fs <b>{eng(p.fs, 'Hz')}</b></>;
  return <PickerShell title="Regulator from library" need={need} onBack={onClose} filters={filters} table={table} detail={detail} bottomLeft={checks} bottomRight={circuit} />;
}
