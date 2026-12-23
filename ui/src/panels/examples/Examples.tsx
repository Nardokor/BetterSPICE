// Examples mega-menu (menu Examples / key E): categories with counts, search, thumbnails, Enter opens in a new tab.
import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import { closeDialog } from '@/state/ui';
import { Icon } from '@/shell/icons';
import { examples, categories, loadExamples, needsVendorModel, openExample, type ExampleEntry } from './data';
import { exCategory, exQuery } from './state';
import { Thumb } from './thumbs';
import { IS_WEB_APP } from '@/web/mode';
import { MSG_VENDOR_MISSING } from '@/web/vendorModels';

const firstSentence = (s: string) => { const m = /^(.+?[.;:])(\s|$)/.exec(s); return m ? m[1].replace(/[;:]$/, '') : s; };

export function Examples() {
  useEffect(() => { loadExamples(); }, []);
  const input = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [sel, setSel] = useState(0);
  // the last search is kept; selected, so typing starts a new one (it used to append: "rc lowvoltage divider")
  useEffect(() => { input.current?.focus(); input.current?.select(); }, []);

  const cats = categories.value;
  const cat = exCategory.value ?? cats[0]?.name ?? null;
  const q = exQuery.value.trim().toLowerCase();
  const list = useMemo<ExampleEntry[]>(() => {
    // every word has to be in the name, description or category, in any order ("regulator buck", "op amp filter" found nothing
    // as one phrase while a dozen examples had all the words)
    if (q) { const words = q.split(/\s+/); return examples.value.filter(e => { const t = `${e.name} ${e.description} ${e.category} ${(e.tags ?? []).join(' ')}`.toLowerCase(); return words.every(w => t.includes(w)); }); }
    return examples.value.filter(e => e.category === cat);
  }, [q, cat, examples.value]);
  useEffect(() => { setSel(0); }, [q, cat]);
  // while searching, each category counts its matches (the totals did not change as you typed)
  const hits = useMemo(() => {
    if (!q) return null;
    const n = new Map<string, number>();
    for (const e of list) n.set(e.category, (n.get(e.category) ?? 0) + 1);
    return n;
  }, [q, list]);
  useEffect(() => { listRef.current?.querySelector('.ex-item.on')?.scrollIntoView({ block: 'nearest' }); }, [sel]);

  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); setSel(s => Math.min(list.length - 1, s + 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setSel(s => Math.max(0, s - 1)); }
    else if (e.key === 'ArrowRight' && !q) { e.preventDefault(); const i = cats.findIndex(c => c.name === cat); exCategory.value = cats[Math.min(cats.length - 1, i + 1)]?.name ?? cat; }
    else if (e.key === 'ArrowLeft' && !q) { e.preventDefault(); const i = cats.findIndex(c => c.name === cat); exCategory.value = cats[Math.max(0, i - 1)]?.name ?? cat; }
    else if (e.key === 'Enter' && list[sel]) { e.preventDefault(); openExample(list[sel], e.shiftKey); }
    else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeDialog(); }
  };

  return (
    <div class="ex-back" onMouseDown={e => { if (e.target === e.currentTarget) closeDialog(); }}>
      <div class="ex" role="dialog" aria-label="Examples" onKeyDown={onKey}>
        <div class="ex-h">
          <b>Examples</b>
          <label class="srch"><Icon name="search" size={18} />
            <input ref={input} placeholder={`Search ${examples.value.length} example circuits`} aria-label="Search examples" value={exQuery.value}
              onInput={e => { exQuery.value = (e.currentTarget as HTMLInputElement).value; }} />
          </label>
        </div>
        <div class="ex-cats" role="tablist" aria-label="Example categories">
          {cats.map(c => (
            <button key={c.name} role="tab" aria-selected={!q && c.name === cat} class={!q && c.name === cat ? 'on' : ''}
              onClick={() => { exCategory.value = c.name; exQuery.value = ''; input.current?.focus(); }}>
              <span>{c.name}</span><em>{hits ? hits.get(c.name) ?? 0 : c.count}</em>
            </button>
          ))}
        </div>
        <div class="ex-list" ref={listRef} role="listbox" aria-label="Examples">
          {list.map((e, i) => (
            <button key={e.path} role="option" aria-selected={i === sel} class={'ex-item' + (i === sel ? ' on' : '')}
              onMouseMove={() => setSel(i)} onClick={ev => openExample(e, ev.shiftKey)} title={e.description}>
              <Thumb e={e} /><b>{e.name}{needsVendorModel(e) && (IS_WEB_APP
              ? <i class="ex-tag" data-ex-vendor title={MSG_VENDOR_MISSING}>needs a vendor model</i>
              : <i class="ex-tag" title="Simulate runs the vendor chip model from the BetterSPICE Model library. Without that library Simulate reports that the Model library is not installed, and the live view leaves the chip's pins open.">needs the model library</i>)}</b><span>{firstSentence(e.description)}</span>
            </button>
          ))}
          {list.length === 0 && <div class="ex-none">No example matches “{exQuery.value}”.</div>}
        </div>
        <div class="ex-f"><span>{q ? `${list.length} result${list.length === 1 ? '' : 's'} · ` : ''}Up and Down to browse · Left and Right to change category · Enter opens in a new tab · Shift Enter replaces</span><span>Every example is verified to converge</span></div>
      </div>
    </div>
  );
}
