// Examples index: examples/index.json + examples/*.bsc from the repo (AG5), bundled sample as fallback.
import { signal, computed } from '@preact/signals';
import sample from '@/shell/samples/examples.json';
import sampleCircuit from '@/shell/samples/rectifier_ldo.json';
import { openDoc, type Doc } from '@/shell/adapters';
import { markExample } from '@/state/circuit';
import { showToast, closeDialog, docSaved } from '@/state/ui';
import * as D from '@/agent/desktop';
import { IS_WEB_APP } from '@/web/mode';
import { MSG_VENDOR_MISSING } from '@/web/vendorModels';

export interface ExampleEntry { path: string; name: string; category: string; description: string; thumb?: string; tags?: string[]; /** web build: the circuit names a vendor model that the web app does not ship */ needsVendor?: boolean }

/** The example needs a vendor chip model: the web build looks at the circuit itself (a chip with our own generic model runs
 *  there), the desktop app goes by the example's tag (Simulate runs the vendor model). */
export const needsVendorModel = (e: ExampleEntry): boolean => IS_WEB_APP ? !!e.needsVendor : !!e.tags?.includes('vendor-models');

const indexFiles = import.meta.glob('../../../../examples/index.json', { import: 'default' });
const bscFiles = import.meta.glob('../../../../examples/**/*.bsc', { query: '?raw', import: 'default' });

type RawIndex = { examples?: unknown[]; categories?: unknown[] } | unknown[];

function norm(r: Record<string, unknown>): ExampleEntry {
  const s = (v: unknown) => (typeof v === 'string' ? v : '');
  let path = s(r.path ?? r.file);
  if (path && !path.startsWith('examples/')) path = 'examples/' + path;
  return { path, name: s(r.name ?? r.title) || path, category: s(r.category) || 'Other', description: s(r.description ?? r.summary), thumb: s(r.thumb) || undefined, needsVendor: r.needsVendor === true || undefined, tags: Array.isArray(r.tags) ? r.tags.filter((t): t is string => typeof t === 'string') : undefined };
}

export const examples = signal<ExampleEntry[]>((sample.examples as Record<string, unknown>[]).map(norm));
export const examplesSource = signal<'sample' | 'repo'>('sample');
/** Preferred category order from the index (counts are always computed from the entries). */
const order = signal<string[]>(sample.categories.map(c => c.name));

export const categories = computed(() => {
  const counts = new Map<string, number>();
  for (const e of examples.value) counts.set(e.category, (counts.get(e.category) ?? 0) + 1);
  const names = [...order.value.filter(n => counts.has(n)), ...[...counts.keys()].filter(n => !order.value.includes(n))];
  return names.map(name => ({ name, count: counts.get(name) ?? 0 }));
});

let loaded = false;
export async function loadExamples() {
  if (loaded) return; loaded = true;
  if (D.isDesktop()) {
    try {
      const list = await D.listExamples();
      if (list.length) { examples.value = list.map(x => ({ path: x.path, name: x.name, category: x.category || 'Other', description: x.description })); examplesSource.value = 'repo'; return; }
    } catch { /* fall back to the bundled index */ }
  }
  const key = Object.keys(indexFiles)[0];
  if (!key) return;
  try {
    const raw = (await indexFiles[key]()) as RawIndex;
    const list = Array.isArray(raw) ? raw : raw.examples ?? [];
    if (list.length) {
      examples.value = (list as Record<string, unknown>[]).map(norm);
      examplesSource.value = 'repo';
      if (!Array.isArray(raw) && Array.isArray(raw.categories))
        order.value = (raw.categories as unknown[]).map(c => (typeof c === 'string' ? c : String((c as { name?: string }).name ?? '')));
    }
  } catch { /* keep sample */ }
}

async function loadBsc(path: string): Promise<Doc | null> {
  if (D.isDesktop() && /^([a-zA-Z]:)?[\\/]/.test(path)) return JSON.parse(await D.readText(path)) as Doc;
  const key = Object.keys(bscFiles).find(k => k.endsWith('/' + path));
  if (key) return JSON.parse((await bscFiles[key]()) as string) as Doc;
  try {
    const r = await fetch('/' + path);
    if (r.ok && (r.headers.get('content-type') ?? '').includes('json')) return (await r.json()) as Doc;
  } catch { /* fall through */ }
  return null;
}

export async function openExample(e: ExampleEntry, replace: boolean) {
  closeDialog();
  let d = await loadBsc(e.path);
  if (!d) {
    if (examplesSource.value === 'repo') { showToast(`Could not load ${e.path}`); return; }
    d = { ...(structuredClone(sampleCircuit) as unknown as Doc), name: e.name, category: e.category, description: e.description };
  }
  // Shift+Enter replaces the open circuit, but never one with unsaved changes: replacing clears its undo history
  const keep = replace && !docSaved.peek();
  // an unsaved copy, as the agent's open_example opens it: a bare file name made the menu bar say "saved" and was taken
  // for a location (the desktop report resolved it against the app's working folder)
  // the tab is named by the example's title and reads "example" until it is saved
  if (openDoc(d, undefined, { newTab: !replace || keep })) markExample();
  if (keep) showToast('The open circuit has unsaved changes, so the example opened in a new tab.', 5000);
  // the web app does not ship this example's vendor chip model: say so once, the part itself carries the same notice
  if (IS_WEB_APP && needsVendorModel(e)) showToast(MSG_VENDOR_MISSING, 12000);
}
