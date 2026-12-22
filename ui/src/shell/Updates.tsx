// The app's own updates (src-tauri/src/update.rs, crates/bs-update): a quiet check after the
// start, an "Update x.y.z" pill in the menu bar when there is one, and one dialog through every step: what changed, the
// download, the check, the install, then Restart. Help > Install patch file takes a patch by hand, no server needed.
// Going back (REL-12): a patch only goes forward, so "Go back to <version>" (the version before the last update this app
// installed, update.rs previous_version) says how to put the earlier full setup over this copy and opens its release page.
import { signal } from '@preact/signals';
import { useEffect } from 'preact/hooks';
import { dialog, openDialog, closeDialog, showToast } from '@/state/ui';
import { isDesktop, tauriInvoke as invoke } from '@/agent/desktop';
import { isBrowserMode } from '@/shell/browserMode';

export interface UpdateInfo { version: string; date: string; commit: string; notes: string; prerelease: boolean; package: { asset: string; kind: string; size: number } | null }
interface Status { version: string; platform: string; how: string; asks?: boolean; root: string; access: boolean; repo: string; recovered?: { rolled_back?: string | null; finished?: { version: string; from: string; changed: number } | null; not_put_back?: { version: string; from: string; files: string[] } | null; start_again?: boolean } | null; previous?: string | null }
interface CheckResult { ok: boolean; update: UpdateInfo | null; latest: string; error: string; warning: string; rate_limited?: boolean }
interface PatchInfo { version: string; date: string; commit: string; notes: string; files: number; removed: number; size: number; refusal: string | null; same: boolean }
type Step =
  | { s: 'idle' } | { s: 'checking' } | { s: 'none'; latest: string } | { s: 'error'; error: string }
  | { s: 'found' } | { s: 'work'; stage: 'download' | 'install'; done: number; total: number }
  | { s: 'patch'; path: string; info: PatchInfo }
  | { s: 'restart'; message: string; canRestart: boolean }
  | { s: 'back'; version: string | null };

const AUTO_KEY = 'bs.update.auto';
export const update = signal<UpdateInfo | null>(null);
const status = signal<Status | null>(null);
const step = signal<Step>({ s: 'idle' });
const warning = signal('');

const mb = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(n >= 1e8 ? 0 : 1)} MB` : `${Math.ceil(n / 1e3)} kB`);
/** the update server's texts are clause fragments ("this copy has no access ... (HTTP 404)"): shown on their own in the
 *  dialog they start with a capital and end with a full stop (HX3-R2) */
export function sentence(t: string): string {
  const s = t.trim();
  if (!s) return s;
  // a text that starts with a file name or path ("data/notes.txt could not be replaced") keeps it as it is spelled (V5)
  const first = s.split(/\s/)[0];
  const c = /[\\/]|^[^\s.]+\.[A-Za-z0-9]{1,5}:?$/.test(first) ? s : s[0].toLocaleUpperCase() + s.slice(1);
  return /[.!?…]$/.test(c) ? c : c + '.';
}
const lines = (t: string) => t.split('\n').map(l => l.trim().replace(/^[-*]\s*/, '')).filter(Boolean);
export const autoCheck = signal((() => { try { return localStorage.getItem(AUTO_KEY) !== '0'; } catch { return true; } })());
export function setAutoCheck(on: boolean) { autoCheck.value = on; try { localStorage.setItem(AUTO_KEY, on ? '1' : '0'); } catch { /* the choice lasts this run */ } }

async function check(quiet: boolean) {
  if (!quiet) step.value = { s: 'checking' };
  try {
    const r = await invoke<CheckResult>('update_check', { quiet });
    warning.value = r.warning;
    update.value = r.update;
    if (quiet) return;
    if (!r.ok) step.value = { s: 'error', error: r.error };
    else step.value = r.update ? { s: 'found' } : { s: 'none', latest: r.latest };
  } catch (e) { if (!quiet) step.value = { s: 'error', error: String(e) }; else console.warn('update check', e); }
}

/** Menu: Help > Check for updates. */
export function checkForUpdates() { openDialog('update'); void check(false); }
function openFound() { if (step.peek().s !== 'work') step.value = { s: 'found' }; openDialog('update'); }

/** Menu: Help > Install patch file. */
export async function installPatchFile() {
  if (!isDesktop()) { showToast('Patches are for the desktop app'); return; }
  const path = await invoke<string | null>('patch_pick');
  if (!path) return;
  openDialog('update');
  try { step.value = { s: 'patch', path, info: await invoke<PatchInfo>('patch_info', { path }) }; }
  catch (e) { step.value = { s: 'error', error: String(e) }; }
}

async function run(cmd: string, args?: Record<string, unknown>) {
  step.value = { s: 'work', stage: cmd === 'patch_apply' ? 'install' : 'download', done: 0, total: 0 };
  try {
    const r = await invoke<{ restart: boolean; message: string }>(cmd, args);
    update.value = null;
    step.value = { s: 'restart', message: r.message, canRestart: r.restart };
    openDialog('update'); // (Esc may have hidden the dialog while it worked)
  } catch (e) {
    const msg = String(e);
    step.value = msg === 'cancelled' ? { s: 'found' } : { s: 'error', error: msg };
    openDialog('update');
  }
}

/** Once, after the window shows: what the last update left to say, then the quiet check. */
export async function startUpdates() {
  // the window installs updates; a browser tab of the app (browser mode) neither checks nor offers them
  if (!isDesktop() || isBrowserMode()) return;
  const { listen } = await import('@tauri-apps/api/event');
  await listen<{ stage: 'download' | 'install'; done: number; total: number }>('update://progress', ev => {
    if (step.peek().s === 'work') step.value = { s: 'work', ...ev.payload };
  });
  try {
    const st = await invoke<Status>('update_status');
    status.value = st;
    const r = st.recovered;
    if (r?.finished) showToast(`Updated to ${r.finished.version} (from ${r.finished.from})`, 8000);
    // start_again: the running app was the new exe itself, put back on disk while it runs (V5)
    if (r?.rolled_back) showToast(r.start_again ? `An update to ${r.rolled_back} was cut off: the earlier version was put back. Close BetterSPICE and start it again to run it.` : `An update to ${r.rolled_back} was cut off: the earlier version was put back`, r.start_again ? 15000 : undefined);
    // some files could not be put back yet (V5): the old ones are kept and the next start tries again
    // (an all-users copy: this account can't put them back, so the toast's button asks Windows for the rights)
    if (r?.not_put_back && st.asks) showToast(`An update to ${r.not_put_back.version} was cut off.`, 15000, { kind: 'warn', action: { label: 'Put back', run: () => { void repair(); } } });
    else if (r?.not_put_back) showToast(`An update to ${r.not_put_back.version} was cut off, and ${r.not_put_back.files.length === 1 ? 'one file' : `${r.not_put_back.files.length} files`} could not be put back yet (${r.not_put_back.files.map(f => f.split(':')[0]).join(', ')}). Close BetterSPICE and start it again to finish. If this note comes back, install the full setup of ${r.not_put_back.from}.`, 15000, { kind: 'warn' });
    if (autoCheck.peek()) setTimeout(() => { void check(true); }, 2000);
  } catch (e) { console.warn('update status', e); }
}

async function repair() {
  try { showToast(await invoke<string>('update_repair'), 8000); }
  catch (e) { showToast(sentence(String(e)), 10000, { kind: 'error' }); }
}

/** The pill in the menu bar; nothing while there is no newer version. */
export function UpdatePill() {
  const u = update.value;
  if (!u) return null;
  return <button class="update-pill" data-testid="update-pill" title={`BetterSPICE ${u.version} is ready to install`} onClick={openFound}>Update {u.version}</button>;
}

/** How to go back to `v` (the version before the last update), or to any earlier version (null). What the app can do and what
 *  it cannot: it does not download or run an older setup itself, and a patch never goes back. */
/** The last full setup before the releases that hold patches only (on Windows, Debian and Arch). */
const LAST_FULL_SETUP = '0.5.0';

/** True when version `a` is `b` or older (plain x.y.z numbers). */
function atOrBefore(a: string, b: string): boolean {
  const x = a.split('.').map(Number), y = b.split('.').map(Number);
  for (let i = 0; i < 3; i++) { const d = (x[i] ?? 0) - (y[i] ?? 0); if (d) return d < 0; }
  return true;
}

export function goBackSteps(v: string | null, current: string, platform: string): { lead: string; steps: string[]; after: string } {
  const which = v ?? 'an earlier version';
  const win = platform.startsWith('windows');
  const mac = platform.startsWith('macos');
  const pkg = mac ? 'the Mac app (.dmg)' : win ? 'the setup for Windows (the Full setup if you use the vendor model library)' : 'the package for your system (AppImage, .deb or the Arch package)';
  const uninstall = win ? 'When it says a newer version is installed, choose Uninstall before installing. In the uninstaller leave Delete the application data unticked, so your settings stay.' : 'Install it over this copy.';
  // Mac always ships a full app. Elsewhere a version up to 0.5.0 is a full setup too; later ones need 0.5.0 first, then the patch.
  const direct = mac || (v !== null && atOrBefore(v, LAST_FULL_SETUP));
  if (direct) {
    return {
      lead: `An update cannot be undone from inside BetterSPICE: a patch only goes forward. To go back to ${which}, install its full setup over this copy.`,
      steps: [
        `Close BetterSPICE. Download ${pkg}${v ? ` of ${v}` : ''} from the release page below.`,
        win ? `Run it. ${uninstall}` : 'Install it the way you installed this copy.',
        `Turn off Check for updates automatically (below, or in the Help menu), or the next daily check offers ${current} again.`,
      ],
      after: `Your circuits are your own files and are not touched. Circuits saved with ${current} open in ${which}: anything it does not know is ignored there and kept in the file.`,
    };
  }
  const patch = win ? `BetterSPICE-${v ?? '<version>'}-Windows-Patch.exe` : `BetterSPICE-${v ?? '<version>'}-Linux-deb-Patch (or -Arch-Patch on Arch)`;
  return {
    lead: `An update cannot be undone from inside BetterSPICE: a patch only goes forward. To go back to ${which}, install the ${LAST_FULL_SETUP} full setup first, then the patch of ${which}.`,
    steps: [
      `Close BetterSPICE. Download ${pkg} of ${LAST_FULL_SETUP} from the ${LAST_FULL_SETUP} release page on GitHub. Releases since 0.6.0 hold patches only.`,
      `Run the ${LAST_FULL_SETUP} setup. ${uninstall}`,
      `Then install the patch of ${which}: ${patch}, from its release page below.`,
      `Turn off Check for updates automatically (below, or in the Help menu), or the next daily check offers ${current} again.`,
    ],
    after: `Your circuits are your own files and are not touched. Circuits saved with ${current} open in ${which}: anything it does not know is ignored there and kept in the file.`,
  };
}

function Notes({ text }: { text: string }) {
  const l = lines(text);
  if (!l.length) return null;
  return <ul class="update-notes">{l.map((x, i) => <li key={i}>{x}</li>)}</ul>;
}

export function UpdateDialog() {
  useEffect(() => { if (dialog.value === 'update' && status.peek() === null && isDesktop()) void invoke<Status>('update_status').then(s => { status.value = s; }).catch(() => {}); }, []);
  if (dialog.value !== 'update') return null;
  const st = step.value, cur = status.value, u = update.value;
  const busy = st.s === 'work' || st.s === 'checking';
  const close = () => { closeDialog(); if (st.s !== 'work') step.value = { s: 'idle' }; };
  let body: preact.ComponentChildren = null, foot: preact.ComponentChildren = null;
  const closeBtn = (pri = false) => <button class={'btn2' + (pri ? ' pri' : '')} onClick={close}>Close</button>;
  // an all-users copy (Program Files): Windows asks for administrator rights for the patch step
  const asks = cur?.asks ? <p class="muted" data-testid="update-asks">Windows asks for permission.</p> : null;
  const patchBtn = <button class="btn2" onClick={() => { void installPatchFile(); }}>Install patch file…</button>;
  // the way back, offered while nothing is being installed
  const prev = cur?.previous ?? null;
  const backLine = (st.s === 'none' || st.s === 'error' || st.s === 'found') && cur
    ? <p class="muted update-back">{prev ? `You had ${prev} before the last update.` : 'Earlier versions stay on the releases page.'} <button class="btn2 sm" data-testid="update-back" onClick={() => { step.value = { s: 'back', version: prev }; }}>{prev ? `Go back to ${prev}…` : 'Go back to an earlier version…'}</button></p>
    : null;
  if (st.s === 'checking' || st.s === 'idle') {
    body = <p>Asking the releases server…</p>; foot = closeBtn();
  } else if (st.s === 'none') {
    body = <p>You have the newest version ({cur?.version ?? st.latest}).</p>; foot = <>{patchBtn}{closeBtn(true)}</>;
  } else if (st.s === 'error') {
    body = <p class="update-err" role="alert">{sentence(st.error)}</p>; foot = <>{patchBtn}{closeBtn(true)}</>;
  } else if (st.s === 'found' && u) {
    const pkg = u.package;
    const nix = cur?.how === 'nix';
    body = <>
      <p>BetterSPICE <b>{u.version}</b> is ready{u.date ? ` (${u.date})` : ''}. You have {cur?.version}.{u.prerelease ? ' This is a test build.' : ''}</p>
      <Notes text={u.notes} />
      {pkg ? <p class="muted">{pkg.kind === 'patch' ? `A patch of ${mb(pkg.size)}: only what changed. Your circuits, settings and the model library stay.` : pkg.kind === 'setup' ? `This copy is too old for a patch: the full setup, ${mb(pkg.size)}, opens on screen.` : `${mb(pkg.size)} to download.`}</p>
        : nix ? <p class="muted">This copy is installed through Nix, whose files can't be changed from here. The release's flake or closure updates it: see the NixOS README in the release.</p>
          : <p class="muted">There is no package for this kind of install ({cur?.platform}).</p>}
      {pkg?.kind === 'patch' && asks}
    </>;
    foot = <>{closeBtn()}{pkg && <button class="btn2 pri" data-testid="update-go" onClick={() => { void run('update_install'); }}>{pkg.kind === 'setup' ? 'Download and open setup' : 'Update'}</button>}</>;
  } else if (st.s === 'work') {
    // a percent only where the total is known: rounded down and held under 100 while the work goes on (the dialog moves on
    // when it is done); while the signature and the files are checked there is no total, so the bar says "busy", not 0 %
    const known = st.total > 0;
    const pct = known ? Math.min(99, Math.floor(100 * st.done / st.total)) : null;
    body = <>
      <p>{st.stage === 'download' ? 'Downloading' : known ? 'Installing' : 'Checking the signature and the files'}{known ? ` ${mb(st.done)} of ${mb(st.total)} · ${pct} %` : '…'}</p>
      <div class={'update-bar' + (known ? '' : ' indet')} role="progressbar" aria-busy={!known} aria-valuenow={pct ?? undefined} aria-valuemin={0} aria-valuemax={100}><i style={{ width: known ? `${pct}%` : '30%' }} /></div>
      <p class="muted">You can keep working: nothing changes in the open app until it starts again.</p>
    </>;
    foot = st.stage === 'download' ? <button class="btn2" onClick={() => { void invoke('update_cancel'); }}>Cancel</button> : null;
  } else if (st.s === 'patch') {
    const i = st.info;
    body = <>
      <p>Patch to <b>{i.version}</b>{i.date ? ` (${i.date})` : ''}: {i.files} files, {mb(i.size)} once unpacked. You have {cur?.version}.</p>
      <Notes text={i.notes} />
      {i.refusal ? <p class="update-err" role="alert">{sentence(i.refusal)} Nothing will be changed.</p>
        : <p class="muted">{i.same ? 'This copy already has this version: only files that differ are replaced.' : 'Your circuits, settings and the model library stay. If anything goes wrong, every file is put back.'}</p>}
      {!i.refusal && asks}
    </>;
    foot = <>{closeBtn()}{!i.refusal && <button class="btn2 pri" data-testid="patch-go" onClick={() => { void run('patch_apply', { path: st.path }); }}>Install patch</button>}</>;
  } else if (st.s === 'back') {
    const g = goBackSteps(st.version, cur?.version ?? 'this version', cur?.platform ?? '');
    body = <>
      <p>{g.lead}</p>
      <ol class="update-steps">{g.steps.map((x, i) => <li key={i}>{x}</li>)}</ol>
      <p class="muted">{g.after}</p>
    </>;
    foot = <>{closeBtn()}<button class="btn2 pri" data-testid="update-back-open" onClick={() => { void invoke<string>('open_release_page', { version: st.version }).then(u => showToast(`Opened ${u} in your web browser.`, 6000)).catch(e => showToast(`The release page did not open (${e}).`, 8000, { kind: 'error' })); }}>{st.version ? `Open the ${st.version} release page` : 'Open the releases page'}</button></>;
  } else if (st.s === 'restart') {
    body = <p role="status">{st.message}. {st.canRestart ? 'Start BetterSPICE again to use it. If you have unsaved work, it asks first.' : ''}</p>;
    foot = st.canRestart ? <>{closeBtn()}<button class="btn2 pri" data-testid="update-restart" onClick={() => { void invoke('update_restart'); }}>Restart now</button></> : closeBtn(true);
  } else { foot = closeBtn(true); }
  return (
    <div class="backdrop" onMouseDown={e => { if (e.target === e.currentTarget && !busy) close(); }}>
      <div class="dlg update" role="dialog" aria-label="BetterSPICE updates">
        <div class="dlg-h"><h2>Updates</h2>{!busy && <span class="x">Esc to close</span>}</div>
        <div class="about-b">
          {body}
          {warning.value && <p class="muted">{sentence(warning.value)}</p>}
          {backLine}
        </div>
        <div class="dlg-f">
          <label class="update-auto"><input type="checkbox" checked={autoCheck.value} onChange={e => setAutoCheck((e.currentTarget as HTMLInputElement).checked)} /> Check for updates automatically</label>
          <span class="grow" />{foot}
        </div>
      </div>
    </div>
  );
}
