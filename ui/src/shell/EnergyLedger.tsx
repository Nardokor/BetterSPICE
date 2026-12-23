// Energy view panel: the loss ledger. Input, output, losses, stored change and what is left over, then the parts by power.
// Shown on the canvas while the Energy view is on (View > Energy view). The numbers come from state/energy.ts.
import { signal } from '@preact/signals';
import { energyAverage, energyPanel, energyView, setEnergyAverage } from '@/editor/signals';
import { ledger, loadOverride, toggleLoad } from '@/state/energy';
import type { LedgerRow } from '@/editor/energy';
import { selection } from './adapters';
import { eng } from './format';

const ROLE: Record<string, string> = { source: 'source', load: 'load', loss: 'heat', cap: 'capacitor', ind: 'inductor', magnetic: 'magnetic', module: 'module' };
const SHOWN = 8;
/** The user's choice to fold or unfold the panel; null: follow the canvas, which folds it when the circuit leaves no room (editor.placeEnergyPanel) */
const userFold = signal<boolean | null>(null);

function Row({ k, v, hint, cls }: { k: string; v: string; hint?: string; cls?: string }) {
  return <div class={'en-row ' + (cls ?? '')} title={hint}><span>{k}</span><b>{v}</b></div>;
}

function PartRow({ r, sel }: { r: LedgerRow; sel: boolean }) {
  const canLoad = r.type === 'res' || r.type === 'pot' || r.role === 'load';
  const isLoad = r.role === 'load';
  // a part that only dissipates cannot give power: a small negative figure is the sampling, shown as zero
  const p = ((r.role === 'loss' || r.role === 'load') && r.p < 0 ? 0 : r.p) + (r.sw ?? 0);
  return (
    <div class={'en-part' + (sel ? ' sel' : '')} onClick={() => { selection.value = [r.pick ?? r.id]; }}>
      <span class="en-id">{r.id}</span>
      <span class="en-role">{ROLE[r.role] ?? r.role}</span>
      <span class="en-p" title={r.sw !== undefined ? 'conduction and switching loss' : r.p < 0 ? 'gives this power to the circuit' : 'takes this power from the circuit'}>{eng(p, 'W')}</span>
      {canLoad
        ? <button class={'en-load' + (isLoad ? ' on' : '')} aria-pressed={isLoad} title={isLoad ? 'Counted as output power. Click to count it as a loss.' : 'Click to count this part as output power (the load).'}
            onClick={e => { e.stopPropagation(); toggleLoad(r.id, !isLoad); }}>Load</button>
        : <span />}
    </div>
  );
}

export function EnergyLedger() {
  if (!energyView.value) return null;
  const avg = energyAverage.value, L = ledger.value, pos = energyPanel.value;
  const folded = { value: userFold.value ?? pos.folded };
  loadOverride.value; // a Load toggle re-reads the ledger on the next frame
  const sel = new Set(selection.value);
  return (
    <aside class={'en-panel en-' + pos.corner} aria-label="Energy ledger">
      <header>
        <b>Energy</b>
        {folded.value && L && <span class="en-brief" title="Unfold the ledger for the rest">{L.measurable ? `${eng(L.input, 'W')} in${L.efficiency === null ? '' : ' · ' + (L.efficiency * 100).toFixed(0) + ' %'}` : 'not measurable'}</span>}
        {!folded.value && <span class="en-modes" role="group" aria-label="Figures">
          <button class={avg ? 'on' : ''} aria-pressed={avg} title="Moving average over about a second: switching circuits read steadily" onClick={() => setEnergyAverage(true)}>Average</button>
          <button class={!avg ? 'on' : ''} aria-pressed={!avg} title="The values of each frame, ripple included" onClick={() => setEnergyAverage(false)}>Instant</button>
        </span>}
        <button class="en-x" aria-label={folded.value ? 'Show the ledger' : 'Fold the ledger'} aria-expanded={!folded.value} title={folded.value ? 'Show the ledger' : 'Fold the ledger to its header'} onClick={() => { userFold.value = !folded.value; }}>{folded.value ? '+' : '−'}</button>
        <button class="en-x" aria-label="Turn the Energy view off" title="Turn the Energy view off (Alt+E)" onClick={() => { energyView.value = false; }}>×</button>
      </header>
      {folded.value ? null : !L ? <div class="en-empty">Run the circuit to see where its power goes.</div> : !L.measurable ? <>
        <div class="en-sum">
          <Row k="Residual" v={eng(L.residual, 'W')} cls={L.balanced ? 'ok' : 'bad'} hint="Input minus output, losses and stored change" />
          <Row k="Energy held" v={eng(L.energy, 'J')} hint="1/2 C V² and 1/2 L I² summed over the capacitors and inductors" />
        </div>
        <div class="en-state bad">Not measurable at this timebase</div>
        <div class="en-check">{L.reason} Slow the timebase, or read Instant.</div>
      </> : <>
        <div class="en-sum">
          <Row k="Input" v={eng(L.input, 'W')} hint="Net power the sources deliver" />
          <Row k="Output" v={L.load > 0 || L.rows.some(r => r.role === 'load') ? eng(L.load, 'W') : 'no load marked'} hint="Power taken by the loads (LEDs, motors, speakers, resistors named RL or marked Load)" />
          <Row k="Losses" v={eng(L.loss, 'W')} hint="Heat in resistors, switches, diodes, transistors and ICs, and in the ESR and DCR of capacitors and inductors" />
          {L.switching !== null && <Row k="Switching loss" v={eng(L.switching, 'W')} hint="From the loss models, not part of the input." />}
          <Row k="Stored change" v={eng(L.stored, 'W')} hint="Rate at which capacitors, inductors and magnetics gain energy (negative: they give it back)" />
          <Row k="Residual" v={eng(L.residual, 'W') + (L.balanced ? '' : ` (${(L.residualRel * 100).toPrecision(2)} %)`)} cls={L.balanced ? 'ok' : 'bad'}
            hint="Input minus output, losses and stored change. Zero when every pin current is accounted for" />
          <Row k="Efficiency" v={L.efficiency === null ? '–' : (L.efficiency * 100).toFixed(1) + ' %'} hint={L.switching === null ? 'Output / input' : 'Output / input with the switching loss'} />
          <Row k="Energy held" v={eng(L.energy, 'J')} hint="1/2 C V² and 1/2 L I² summed over the capacitors and inductors" />
        </div>
        <div class={'en-state ' + (L.balanced ? 'ok' : 'bad')}>{L.balanced ? 'Balanced' : 'Does not balance'}</div>
        {L.check && <div class="en-check" title="The energy 1/2 C V² and 1/2 L I² differentiated over successive frames, against the power into those parts">
          Check: stored energy changes at {eng(L.check.dEdt, 'W')}, the parts take {eng(L.check.storedPower, 'W')}{L.check.rel > 0.03 ? ' (the frames are too far apart for this circuit: slow the timebase)' : ''}
        </div>}
        {L.unread.length > 0 && <div class="en-check bad">No pin currents for {L.unread.slice(0, 4).join(', ')}{L.unread.length > 4 ? ` and ${L.unread.length - 4} more` : ''}</div>}
        <div class="en-parts">
          {L.rows.filter(r => Math.abs(r.p) > 1e-12 || r.role === 'load').slice(0, SHOWN).map(r => <PartRow key={r.id} r={r} sel={sel.has(r.pick ?? r.id)} />)}
          {L.rows.length > SHOWN && <div class="en-more">{L.rows.length - SHOWN} more parts: see the Measurements table</div>}
        </div>
      </>}
    </aside>
  );
}
