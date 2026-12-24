// Typed wrappers over the desktop app's Tauri commands (src-tauri/src/commands.rs). Owned by AG2.
// Every function works in the browser too: it rejects with an exact message instead of crashing.
import type { Diag } from '../engine/types';

export interface OpenedFile { path: string; text: string }
export interface ExampleInfo { path: string; file: string; name: string; category: string; description: string }
export interface FileFilter { name: string; extensions: string[] }

/** True inside the Tauri desktop window. */
export function isDesktop(): boolean {
  return typeof window !== 'undefined' && !!(window as any).__TAURI_INTERNALS__;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isDesktop()) throw new Error(`"${cmd}" needs the BetterSPICE desktop app. This page runs in a plain browser.`);
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<T>(cmd, args);
}

/** A desktop command by name, for code that has its own types (the updates dialog). */
export const tauriInvoke = call;

/** Folder the native file dialogs start in: the open file's, else the last one a dialog returned (remembered). */
const LAST_DIR = 'bs.lastDir';
const folderOf = (p: string) => p.replace(/[\\/][^\\/]*$/, '');
async function startDir(): Promise<string | undefined> {
  const f = (await import('../state/circuit')).filePath.peek();
  if (f && /[\\/]/.test(f)) return folderOf(f);
  try { return localStorage.getItem(LAST_DIR) ?? undefined; } catch { return undefined; }
}
function remember<T>(p: T): T {
  const path = typeof p === 'string' ? p : (p as { path?: string } | null)?.path;
  if (path) try { localStorage.setItem(LAST_DIR, folderOf(path)); } catch { /* storage blocked */ }
  return p;
}
/** Native Open dialog. Resolves null when the user cancels. */
export const openFile = async (title?: string, filters?: FileFilter[]) => remember(await call<OpenedFile | null>('open_file', { title, filters, directory: await startDir() }));
/** Native Open dialog that only returns the chosen path (the file is not read). Null on cancel. */
export const pickFile = async (title?: string, filters?: FileFilter[]) => remember(await call<string | null>('pick_file', { title, filters, directory: await startDir() }));
/** Write to `path`, or show the Save dialog when `path` is omitted. Resolves the path, or null on cancel. */
export const saveFile = async (text: string, path?: string | null, suggestedName?: string, filters?: FileFilter[]) =>
  remember(await call<string | null>('save_file', { text, path: path ?? undefined, suggestedName, filters, directory: path ? undefined : await startDir() }));
/** Save binary content (base64) through the Save dialog. Resolves the path, or null on cancel. */
export const saveBytes = async (base64: string, suggestedName?: string, filters?: FileFilter[], title?: string) =>
  remember(await call<string | null>('save_bytes', { base64, suggestedName, filters, title, directory: await startDir() }));
export const readText = (path: string) => call<string>('read_text', { path });
export const writeText = (path: string, text: string) => call<void>('write_text', { path, text });
/** A module file (a sheet's file) of the circuit at `circuit`: read and written only inside that circuit's folder, links resolved. */
export const readSheetText = (circuit: string, file: string) => call<string>('read_sheet_text', { circuit, file });
export const writeSheetText = (circuit: string, file: string, text: string) => call<void>('write_sheet_text', { circuit, file, text });
export const listExamples = () => call<ExampleInfo[]>('list_examples');

/** Native engine on a worker thread. analysis: op | tran | ac | dc. Rejects with Diag[] (engine diagnostics). */
/** Circuits with vendor models (p.model + p.lib / p.modelId, subckt parts) run in ngspice with the same result shape
 *  (`engine: "ngspice"`, `netlist`); `path` (default: the open file) resolves relative model files. */
/** `typed`: the result's long number arrays come as Float64Array views of the reply (no copy), for the Analysis view. */
export async function simulate(json: string, analysis: string, params: Record<string, unknown> = {}, path?: string | null, opts: { typed?: boolean } = {}): Promise<any> {
  try {
    const file = path === undefined ? (await import('../state/circuit')).filePath.peek() : path;
    const args = { json: await engineInputJson(json), analysis, params, path: file ?? undefined };
    return await withNamedPins(await simulateTransfer(args, !!opts.typed), json);
  } catch (e) {
    throw normalizeDiags(e);
  }
}

/** The result with the open pins named that a vendor part needs (neededPins.ts). Read only when Simulate says a pin is open, and only the
 *  two kinds that have them: every kind is tens of MB. An id the catalog has since merged into another keeps Simulate's own message (the
 *  alias list would double the 0.1 s this takes on the first run). */
async function withNamedPins(r: any, json: string): Promise<any> {
  const { saysOpenPins, nameOpenPins } = await import('../panels/library/neededPins');
  if (!saysOpenPins(r?.diags)) return r;
  try {
    const { ensureEquivs, lookupIn } = await import('../panels/library/equivs');
    const [amps, comps] = await Promise.all([ensureEquivs('opamp'), ensureEquivs('comparator')]);
    r.diags = nameOpenPins(r.diags, JSON.parse(json), id => (lookupIn(amps, id) ?? lookupIn(comps, id))?.needs);
  } catch { /* no catalog: Simulate's own message stays */ }
  return r;
}

/** Long results come back as one binary buffer (simulate_packed: ~8 bytes per number instead of ~19 of JSON text,
 *  no JSON.parse of tens of MB); an older desktop build without that command answers through `simulate`. */
let packedMissing = false;
/** How the last big result came over (pieces, bytes, compressed or not, time): the exe checks read it. */
export let lastTransfer: (import('./packed').TransferStats & { ms: number }) | null = null;
async function simulateTransfer(args: Record<string, unknown>, typed = false): Promise<any> {
  if (!packedMissing) {
    try {
      const r = await call<unknown>('simulate_packed', args);
      if (r instanceof ArrayBuffer) {
        const P = await import('./packed');
        const { runPhase } = await import('../state/runPhase');
        // over 256 MB the reply is a ticket and the buffer comes in pieces: the Analysis view counts them. The pieces may
        // come compressed when that is quicker (packed.ts); localStorage bs.xferZ = on / off forces it (the exe checks)
        const zPref = (() => { try { return localStorage.getItem('bs.xferZ'); } catch { return null; } })();
        const stats = {} as import('./packed').TransferStats;
        const t0 = performance.now();
        const whole = await P.fetchTicketed(r, async (id, offset, len, z) => {
          const total = Number(new DataView(r).getBigUint64(16, true));
          runPhase.value = { label: 'receiving the result', done: offset, total };
          return call<ArrayBuffer>('simulate_chunk', z ? { id, offset, len, z } : { id, offset, len });
        }, undefined, { z: zPref === 'on' ? true : zPref === 'off' ? false : undefined, stats });
        if (whole) (globalThis as any).__bsLastTransfer = lastTransfer = { ...stats, ms: performance.now() - t0 };
        runPhase.value = { label: 'reading the result' };
        return P.unpackResult(whole ?? r, typed);
      }
      if (r && typeof r === 'object' && !Array.isArray(r)) return r; // already an object (IPC without binary support)
      throw new Error('simulate_packed returned an unexpected value');
    } catch (e) {
      // only "no such command" falls back; a simulation error (Diag[]) is the answer
      if (!/simulate_packed.*not found|command .*not found|unknown command/i.test(String((e as any)?.message ?? e))) throw e;
      packedMissing = true;
    }
  }
  return call<any>('simulate', args);
}
/** The transient in flight so far (packed.rs simulate_live): `{ t, series: [{name, unit, values}], engine, thinned }` with
 *  Float64Array columns, or null while there is nothing yet (or in an older desktop build). `names` and `width` (the time
 *  slice of the thinning, s) arm it: call once with them before the run starts, then without them to look again. */
export async function simulateLive(names?: string[], width?: number, id: number | null = uiRun): Promise<{ t: Float64Array; series: { name: string; unit: string; values: Float64Array }[]; engine: string; thinned: boolean } | null> {
  try {
    // (the window's run: its own, also while another run goes beside it, HX2-5)
    const r = await call<unknown>('simulate_live', { ...(names ? { names, width } : {}), ...(id ? { id } : {}) });
    if (!(r instanceof ArrayBuffer) || r.byteLength < 8) return null;
    return (await import('./packed')).unpackResult(r, true);
  } catch { return null; }
}
/** End the view of the run in flight (packed.rs keeps nothing after it). */
/** `id`: the run whose view ends (each run has its own view, HX2-9). */
export const simulateLiveStop = (id: number | null = uiRun) => call<unknown>('simulate_live', { stop: true, ...(id ? { id } : {}) }).catch(() => null);
/** A CSV written in pieces: the Save dialog and the first piece (`path`: a file in the temp folder instead of the dialog,
 *  for the exe QA scripts). Resolves the path, or null on cancel. */
export const csvBegin = async (text: string, suggestedName: string, path?: string) =>
  remember(await call<string | null>('csv_begin', { text, suggestedName, directory: path ? undefined : await startDir(), ...(path ? { path } : {}) }));
/** The next piece of a CSV that csvBegin started (`last` on the final one). */
export const csvAppend = (path: string, text: string, last: boolean) => call<number>('csv_append', { path, text, last });
/** Memory the system can give the app now (bytes); null where unknown or in an older desktop build. */
export const memoryAvailable = () => call<number | null>('memory_available').catch(() => null);
/** Progress of the ngspice run in flight (accurate-mode Simulate). `percent` is null until ngspice reports one. */
export interface SimPrep { step: number; steps: number; label: string; done: number; total: number; step_ms: number }
export interface SimProgress { busy: boolean; queued: number; status: string; percent: number | null; elapsed_ms: number;
  /** the preparation step of an ngspice run before its own percentage (bs_ngspice::prep) */ prep?: SimPrep;
  /** the simulator is done and the result is being packed for the window */ wrap?: string;
  /** an ngspice transient's size so far and where it is heading (bs_ngspice::budget::Memory) */ memory?: SimMemory }
/** The points an ngspice transient has made, its signals, and from 3 % of the run on the whole run's points, result bytes and
 *  memory need at this rate, with the limit it stops at (E_MEMORY). */
export interface SimMemory { points: number; signals: number; projected_points?: number; projected_bytes?: number; projected_need?: number; limit?: number; limit_from?: string }
/** `id`: the `params.runId` of one run (the window's Simulate): its own progress, not another tab's or an agent's run
 *  going at the same time (HX2-5). */
export const simulateProgress = (id?: number | null) => call<SimProgress>('simulate_progress', id ? { id } : {});
/** Cancel the run in flight (its simulate() then rejects with "Simulation cancelled."). False when idle. `id`: only that run. */
export const simulateCancel = (id?: number | null) => call<boolean>('simulate_cancel', id ? { id } : {});
/** The window's Simulate run in flight: its id goes with each simulate call it makes (`params.runId`), set by the Analysis
 *  view while it runs (an agent's simulate through the bridge carries none). */
let uiRun: number | null = null;
export const setUiRun = (id: number | null) => { uiRun = id; };
export const uiRunId = () => uiRun;
/** Cancel only the runs started with this `runGroup` param (the other values of a parameter step when one has failed). */
export const simulateCancelGroup = (group: number) => call<boolean>('simulate_cancel_group', { group });
/**
 * The document as the engines must see it (same as the live engine, state/sim.ts engineInput): hierarchical
 * documents flattened, the extra package pins of custom symbols (symPins: several GND pins, exposed pad) tied to
 * their device pin by labels. Idempotent: an already flattened document (no sheets, aux labels present) is kept.
 */
export async function engineInputJson(json: string): Promise<string> {
  let d: any;
  try { d = JSON.parse(json); } catch { return json; } // the engine reports the JSON error itself
  if (!d || !Array.isArray(d.parts)) return json;
  const needsAux = d.parts.some((p: any) => typeof p?.symbol === 'string') && !(d.labels || []).some((l: any) => String(l?.name).startsWith('~aux:'));
  const needsFlat = Array.isArray(d.sheets) && d.sheets.length > 0 && d.sheets.every((s: any) => s && typeof s.doc === 'object');
  if (!needsAux && !needsFlat) return json;
  const f = await import('../editor/flatten');
  return JSON.stringify(needsFlat ? f.flatten(d).doc : f.withAuxLabels(d));
}
/** The vendor's text of a part's model with what it needs ("Edit a copy of this model"): `{ model, text }`. */
export const modelText = (json: string, partId: string, path?: string | null) => call<{ model: string; text: string }>('model_text', { json, partId, path: path ?? undefined });
/** What a library model draws beyond the generated box (tracker P13, P23): its LTspice symbol (`.asy` read from this computer) as the
 *  symbol document and `symPins` (the symbol pin of each pin of the model's `.subckt` line), else `res`, the resistors of a passive
 *  network ("1-8 2-7": 1-based pins), or null when it has neither. */
export const modelSymbol = (id: string) => call<{ symbol?: Record<string, any>; symPins?: string[]; source?: string; res?: string } | null>('model_symbol', { id });
export const validate = (json: string) => call<Diag[]>('validate', { json }).then(d => normalizeDiags(d));

/** A `file://changed` event carries the path it read. It may be a late one of the file watched before (the Rust side waits
 *  before it reads), so it counts only when it names the file watched now and that file is the one open in the tab.
 *  Case and slash direction are ignored; the Rust side reports the plain path of the canonical one, so a symlinked or
 *  8.3 spelling is judged by the file name alone (the Rust side drops the events of a replaced watch itself). */
export function eventIsForFile(eventPath: string | null | undefined, watched: string, openPath: string | null | undefined): boolean {
  const norm = (p: string) => p.replaceAll('\\', '/').toLowerCase();
  const base = (p: string) => norm(p).split('/').pop() || '';
  const same = (a: string | null | undefined, b: string) => !!a && (norm(a) === norm(b) || base(a) === base(b));
  return same(eventPath, watched) && same(openPath, watched);
}

/** Watch the open file; `cb` runs with the new text on every external write (agent, editor, git). */
let watchGen = 0;
export async function watchFile(path: string, cb: (text: string, path: string) => void, onError?: (message: string, path: string) => void): Promise<() => void> {
  // The Rust side watches one file at a time (a new watch_file replaces the old one). Switching files quickly used
  // to leave the earlier listener registered (its unlisten function was overwritten) and its late unwatch_file could
  // cancel the newer watch: `gen` makes only the newest call live. The listener goes first so no write is missed.
  const gen = ++watchGen;
  const { listen } = await import('@tauri-apps/api/event');
  const un0 = await listen<{ path: string; text: string }>('file://changed', ev => { if (gen === watchGen) cb(ev.payload.text, ev.payload.path); });
  // an external change that cannot be read back (locked, not UTF-8, too large): the window must not keep showing the
  // old circuit as if nothing happened
  const unErr = await listen<{ path: string; message: string }>('file://error', ev => { if (gen === watchGen) onError?.(ev.payload.message, ev.payload.path); });
  const un = () => { un0(); unErr(); };
  try { await call<void>('watch_file', { path }); } catch (e) { un(); throw e; }
  if (gen !== watchGen) { un(); return () => {}; } // superseded while the watch was starting
  // unwatch failing only means the watch already ended (window closing); nothing to tell the user
  return () => { un(); if (gen === watchGen) call('unwatch_file').catch(() => {}); };
}

/** Engine Diag JSON (severity "Error" | "Warning") -> UI Diag. Accepts a thrown string / array / object. */
export function normalizeDiags(e: unknown): Diag[] {
  let v: any = e;
  if (typeof v === 'string') {
    try { v = JSON.parse(v); } catch { return [{ severity: 'error', code: 'E_DESKTOP', message: v, fix: 'See the message.', parts: [], at: [], time: null, source: 'native' }]; }
  }
  if (v instanceof Error) return [{ severity: 'error', code: 'E_DESKTOP', message: v.message, fix: 'See the message.', parts: [], at: [], time: null, source: 'native' }];
  const arr = Array.isArray(v) ? v : Array.isArray(v?.diags) ? v.diags : v ? [v] : [];
  return arr.map((x: any) => ({
    severity: String(x.severity || 'error').toLowerCase() === 'warning' ? 'warning' : 'error',
    code: String(x.code || 'E_ENGINE'),
    message: String(x.message ?? x),
    fix: String(x.fix || ''),
    parts: Array.isArray(x.parts) ? x.parts.map(String) : [],
    at: Array.isArray(x.at) ? x.at : [],
    time: typeof x.time === 'number' ? x.time : null,
    source: 'native',
  }));
}

/* ------------------------------------------------------------ user parts library (files) */
/** %APPDATA%/BetterSPICE/parts (created on first call). Desktop only. */
export const userPartsDir = () => call<string>('user_parts_dir');
/** File names in a folder (sorted, folders skipped). */
export const listDir = (path: string) => call<string[]>('list_dir', { path });
/** Delete one file (a missing file is not an error). */
export const removeFile = (path: string) => call<void>('remove_file', { path });

/**
 * File-backed store for the user parts library (editor/userlib.ts uses the same commands): .bspart / .bssym
 * files in %APPDATA%/BetterSPICE/parts. Resolves null in the browser (IndexedDB is used there).
 */
export async function desktopUserLib(): Promise<{ where: string; list(): Promise<{ file: string; text: string }[]>; write(file: string, text: string): Promise<void>; remove(file: string): Promise<void> } | null> {
  if (!isDesktop()) return null;
  const dir = await userPartsDir();
  const sep = dir.includes('\\') ? '\\' : '/';
  const safe = (file: string) => {
    if (!/^[^\\/:*?"<>|]+\.(bspart|bssym)$/i.test(file)) throw new Error(`"${file}" is not a plain .bspart / .bssym file name. The parts folder holds only those.`);
    return dir + sep + file;
  };
  return {
    where: dir,
    async list() {
      const names = (await listDir(dir)).filter(n => /\.(bspart|bssym)$/i.test(n));
      return Promise.all(names.map(async file => ({ file, text: await readText(dir + sep + file) })));
    },
    write: (file, text) => writeText(safe(file), text),
    remove: file => removeFile(safe(file)),
  };
}
