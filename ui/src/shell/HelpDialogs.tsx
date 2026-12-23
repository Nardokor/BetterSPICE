// Keyboard shortcuts and About dialogs.
import { dialog, closeDialog, openDialog, showToast } from '@/state/ui';
import { commandsVersion } from './commands';
import { Shortcuts } from './KeyBindings';
import { appInfo } from '@/agent/desktop-shell';
import { openWebsite, WEBSITE_NAME } from './website';
import { IS_WEB_APP } from '@/web/mode';

export function HelpDialogs() {
  commandsVersion.value;
  if (dialog.value === 'about') {
    return (
      <div class="backdrop" onMouseDown={e => { if (e.target === e.currentTarget) closeDialog(); }}>
        <div class="dlg about" role="dialog" aria-label="About BetterSPICE">
          <div class="dlg-h"><h2>BetterSPICE</h2><span class="x">Esc to close</span></div>
          <div class="about-b">
            <p>A live circuit simulator with a real MNA engine, accurate SPICE runs through ngspice, a part standard you can fill from a datasheet, and an AI agent that works in the same view you do.</p>
            <p class="about-web">Website: <a href="https://bspicesim.com" onClick={e => { e.preventDefault(); void openWebsite(); }}>{WEBSITE_NAME}</a>, with the live demo, the online manual and the calculators.</p>
            {IS_WEB_APP && <p class="about-web">This is the web app. The makers' model files are in the desktop app. <a href="/notices.html" target="_blank" rel="noopener" data-about-notices>Licences and notices</a></p>}
            <AboutVersions />
          </div>
          <div class="dlg-f"><span class="grow" /><button class="btn2 pri" onClick={closeDialog}>Close</button></div>
        </div>
      </div>
    );
  }
  if (dialog.value === 'contact') return <ContactDialog />;
  if (dialog.value !== 'shortcuts') return null;
  return <Shortcuts />;
}

/** Versions of the app, engines and runtime (desktop: from the Tauri `app_info` command, AG14). */
function AboutVersions() {
  const v = appInfo.value;
  const rows: [string, string | undefined][] = [
    ['Version', `${v.version}${v.mode === 'browser' ? ' (browser)' : ''}`],
    ['Engine', v.engine],
    ['ngspice', v.ngspice],
    ['WebView2', v.webview],
    ['Tauri', v.tauri],
    ['System', v.os],
    ['Settings and parts', v.configDir],
  ];
  return (
    <table class="about-v muted" style={{ fontSize: '12px', borderCollapse: 'collapse', marginTop: '8px' }}>
      <tbody>{rows.filter(r => r[1]).map(([k, val]) => <tr key={k}><td style={{ paddingRight: '14px', whiteSpace: 'nowrap' }}>{k}</td><td style={{ userSelect: 'text', wordBreak: 'break-all' }}>{val}</td></tr>)}</tbody>
    </table>
  );
}

/** Help > Contact: the four bspicesim.com addresses (all reach Arwid), each with Copy. Same list as the website's
 *  contact page and footer (the design mockup). */
export const CONTACTS: { what: string; addr: string; note?: string }[] = [
  { what: 'Questions', addr: 'info@bspicesim.com' },
  { what: 'Bugs', addr: 'bugs@bspicesim.com', note: 'Report a problem… sends the version and log with your note.' },
  { what: 'Press and reviews', addr: 'promo@bspicesim.com' },
  { what: 'Working together', addr: 'collab@bspicesim.com' },
];

function ContactDialog() {
  const copy = (a: string) => {
    const ok = () => showToast(`Copied ${a}.`, 3000);
    const no = () => showToast(`Could not copy. The address is ${a}.`, 8000);
    try { navigator.clipboard ? navigator.clipboard.writeText(a).then(ok, no) : no(); } catch { no(); }
  };
  return (
    <div class="backdrop" onMouseDown={e => { if (e.target === e.currentTarget) closeDialog(); }}>
      <div class="dlg contact" role="dialog" aria-label="Contact">
        <div class="dlg-h"><h2>Contact</h2><span class="x">Esc to close</span></div>
        <div class="about-b">
          {CONTACTS.map(c => (
            <div class="contact-row" key={c.addr}>
              <span class="k">{c.what}</span>
              <span class="a" data-testid="contact-addr">{c.addr}</span>
              <button class="btn2 sm" onClick={() => copy(c.addr)}>Copy</button>
              {c.note && <span class="s">{c.note}</span>}
            </div>
          ))}
        </div>
        <div class="dlg-f"><button class="btn2" onClick={() => openDialog('problem')}>Report a problem…</button><span class="grow" /><button class="btn2 pri" onClick={closeDialog}>Close</button></div>
      </div>
    </div>
  );
}
