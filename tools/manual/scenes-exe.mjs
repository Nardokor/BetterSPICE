// Scenes for capture-exe.mjs: DS = the 0.4.x docs-shots scenes (they replace capture.mjs scenes of the same name), NEW = 0.5.0 / 0.6.0.
import { readFileSync } from 'node:fs';
import path from 'node:path';

export function helpers(h) {
  const { ev: e, wait, sleep, run } = h;
  const look = l => run('view.look.' + l);
  const box = (x, y, width, height) => () => ({ x, y, width, height });
  const openOnly = name => async p => {
    await p.evaluate(() => { const b = [...document.querySelectorAll('aside.lib button, aside.lib a, aside.lib .back')].find(x => /^←/.test(x.innerText.trim())); if (b) b.click(); });
    await sleep(600);
    for (let i = 0; i < 6; i++) {
      const n = await p.evaluate(name => {
        const cats = [...document.querySelectorAll('aside.lib .cat')];
        const want = c => c.innerText.includes(name);
        const bad = cats.find(c => (c.classList.contains('open') && !want(c) && !/My parts/.test(c.innerText)) || (!c.classList.contains('open') && want(c)));
        if (bad) bad.click();
        return !!bad;
      }, name);
      if (!n) break;
      await sleep(500);
    }
  };
  const idle = async p => { for (let i = 0; i < 900; i++) { if (!(await p.evaluate(() => window.__bs.A?.analysisBusy.value))) return; await sleep(100); } };
  const A_ = (k, params = {}) => [...Object.entries(params).map(([pp, v]) => e((k, pp, v) => window.__bs.A.setParam(k, pp, v), k, pp, v)), e(k => window.__bs.runAnalysis(k), k), wait(1800)];
  const dsDockClip = p => p.evaluate(() => ({ x: 280, y: Math.round(innerHeight * 0.62), width: 1000, height: Math.round(innerHeight * 0.38) - 26 }));
  const noProbes = f => [...h.ex(f), e(() => { const d = JSON.parse(JSON.stringify(window.__bsState.C.doc.peek())); d.probes = []; window.__bs.openDocJson(d, 'no-probes.bsc'); }), wait(900)];
  const typeLib = text => async p => { await p.click('aside.lib input'); await p.keyboard.type(text); await sleep(1500); };
  const g2s = (gx, gy) => p => p.evaluate((gx, gy) => { const ed = window.__bsEditor, r = ed.canvas.getBoundingClientRect(); return [r.left + ed.ox + gx * 20 * ed.scale, r.top + ed.oy + gy * 20 * ed.scale]; }, gx, gy);
  return { look, box, openOnly, idle, A_, dsDockClip, noProbes, typeLib, g2s };
}

export function DS(h) {
  const { ev: e, wait, sleep, ex, pause, run, dock, warm, select, clipSel, menu, clickText, view } = h;
  const { look, box, openOnly, idle, A_, dsDockClip, noProbes, typeLib, g2s } = helpers(h);
  const HP = 'filters/active-high-pass.bsc';
  const hoverWire = async p => {
    const w = await p.evaluate(() => { const d = window.__bsState.C.doc.peek(); const w = [...d.wires].sort((a, b) => (Math.abs(b[0] - b[2]) + Math.abs(b[1] - b[3])) - (Math.abs(a[0] - a[2]) + Math.abs(a[1] - a[3])))[0]; return [(w[0] + w[2]) / 2, (w[1] + w[3]) / 2]; });
    const [x, y] = await g2s(w[0], w[1])(p); await p.mouse.move(x, y); await sleep(700);
  };
  const hoverPin = type => async p => {
    const pin = await p.evaluate(type => window.__bsState.C.doc.peek().parts.find(q => q.type === type).pins[1], type);
    const [x, y] = await g2s(pin[0], pin[1])(p); await p.mouse.move(x, y); await sleep(700);
  };
  const BJT = 'transistor-amplifiers/bjt-bias-fixed-vs-divider.bsc';
  const CANVAS = box(280, 84, 1000, 654);
  const menuClip = clipSel('nav.menu .drop, nav.menu .mbtn[aria-expanded=true]', 10);
  return [
    // 0.4.0 docs-shots
    { name: 'live-run', steps: [openOnly('Passives'), ...ex(HP), look('new'), warm(0.02), wait(1500)] },
    { name: 'live-look-classic', steps: [...ex('power-and-drives/push-pull-inverter-12v-to-120v.bsc'), look('classic'), warm(0.004), wait(1200)], clip: CANVAS },
    { name: 'live-look-new', steps: [...ex('power-and-drives/push-pull-inverter-12v-to-120v.bsc'), look('new'), warm(0.004), wait(1200)], clip: CANVAS },
    { name: 'library', steps: [pause, openOnly('Analog ICs'), wait(1200), e(() => { const c = document.querySelector('aside.lib .cat.open'); if (c) c.scrollIntoView({ block: 'start' }); }), wait(700)], clip: clipSel('aside.lib', 0, 600) },
    { name: 'library-showall', steps: [pause, openOnly('Analog ICs'), wait(700), clickText('^Show all', '.sall'), wait(1500)], clip: clipSel('aside.lib', 0, 600) },
    { name: 'insp-groups', steps: [...ex('basics/rc-integrator-differentiator-square-wave.bsc'), pause, e(() => { const d = window.__bsState.C.doc.peek(); const p = d.parts.find(p => p.type === 'vsquare'); window.__bs.select([p.id]); window.__bsState.C.applyOps({ op: 'set', id: p.id, key: 'freq', value: 82000 }, 'user', { summary: 'Changed the frequency' }); }), wait(1200)], clip: clipSel('aside.side', 0, 620) },
    { name: 'scope-suggest', steps: [...noProbes('switching-converters/buck-12v-to-5v.bsc'), dock('scope'), run('view.scope'), wait(2500)], clip: dsDockClip },
    { name: 'setup-auto', steps: [...ex('oscillators/opamp-relaxation.bsc'), pause, e(() => { window.__bs.A.setParam('tran', 'maxStep', ''); window.__bs.A.setParam('tran', 'stop', '20m'); window.__bs.setup('tran'); }), wait(1000)], clip: clipSel('.dlg', 0) },
    { name: 'statusbar', steps: [...ex('filters/rc-low-pass.bsc'), warm(0.05), e(() => window.__bs.runAnalysis('tran')), idle, wait(1500)], clip: p => p.evaluate(() => ({ x: 0, y: innerHeight - 30, width: innerWidth, height: 30 })) },
    { name: 'logic', steps: [openOnly('Passives'), ...ex('digital-and-mixed/binary-counter-leds.bsc'), warm(0.02), dock('logic'), wait(2000), p => p.mouse.move(1000, 300)] },
    { name: 'kick-offer', steps: [...ex('oscillators/opamp-relaxation.bsc'), pause, e(() => { window.__bs.A.setParam('tran', 'maxStep', ''); window.__bs.A.setParam('tran', 'stop', '20m'); window.__bs.run('view.analysis'); }), wait(500), e(() => window.__bs.runAnalysis('tran')), idle, wait(2500)], clip: box(280, 84, 1000, 560) },
    { name: 'window', regions: true, steps: [openOnly('Passives'), e(() => { document.querySelectorAll('aside.lib *').forEach(el => { if (el.scrollTop) el.scrollTop = 0; }); }), dock('scope'), warm(0.12), select(['U1']), wait(1500)] },
    { name: 'window-light', steps: [openOnly('Passives'), e(() => { document.querySelectorAll('aside.lib *').forEach(el => { if (el.scrollTop) el.scrollTop = 0; }); }), dock('scope'), run('view.theme.light'), warm(0.12), select(['C1']), wait(1500)] },
    { name: 'window-graphite', steps: [openOnly('Passives'), e(() => { document.querySelectorAll('aside.lib *').forEach(el => { if (el.scrollTop) el.scrollTop = 0; }); }), dock('scope'), run('view.theme.graphite'), warm(0.12), select(['C1']), wait(1500)] },
    { name: 'window-slate', steps: [openOnly('Passives'), e(() => { document.querySelectorAll('aside.lib *').forEach(el => { if (el.scrollTop) el.scrollTop = 0; }); }), dock('scope'), run('view.theme.slate'), warm(0.12), select(['C1']), wait(1500)] },
    { name: 'window-gray', steps: [openOnly('Passives'), e(() => { document.querySelectorAll('aside.lib *').forEach(el => { if (el.scrollTop) el.scrollTop = 0; }); }), dock('scope'), run('view.theme.gray'), warm(0.12), select(['C1']), wait(1500)] },
    { name: 'library-search', steps: [pause, typeLib('TLV9062')], clip: clipSel('aside.lib', 0, 600) },
    { name: 'library-search-mosfet', steps: [pause, typeLib('IRLZ44')], clip: clipSel('aside.lib', 0, 600) },
    { name: 'live-quality', steps: [...ex('switching-converters/buck-12v-to-5v.bsc'), e(() => window.__bsState.S.setSpeed(1)), wait(5000)], clip: box(280, 44, 1000, 480) },
    { name: 'move-pins', steps: [...ex(HP), pause, select(['U1']), wait(500), run('part.movePins'), wait(2500)] },
    { name: 'analysis-tran', steps: [...ex(HP), warm(0.01), ...A_('tran', { stop: '20m' }), idle, wait(800)] },
    { name: 'analysis-ac', steps: [...ex(HP), ...A_('ac'), idle, wait(500)] },
    { name: 'analysis-dc', steps: [...ex('basics/voltage-divider.bsc'), ...A_('dc'), idle, wait(500)] },
    { name: 'analysis-op', steps: [...ex(HP), ...A_('op'), idle, wait(500)] },
    { name: 'analysis-step', steps: [...ex('basics/rc-charge.bsc'), e(() => { const r = window.__bs.firstPartOfType(['res']); window.__bs.A.setParam('step', 'param', r + '.r'); window.__bs.A.setParam('step', 'values', '1k, 2.2k, 4.7k, 10k'); }), ...A_('step'), idle, wait(500)] },
    { name: 'analysis-fft', steps: [...ex('oscillators/wien-bridge-diode-limited.bsc'), ...A_('fft'), idle, wait(500)] },
    { name: 'simulate-f5', steps: [...ex(HP), pause, async p => { await p.keyboard.press('F5'); await sleep(4500); }] },
    { name: 'split-crossprobe', steps: [...ex(HP), warm(0.01), ...A_('tran', { stop: '20m' }), idle, view('split'), wait(600), e(() => window.__bs.crossProbe()), wait(1800)] },
    { name: 'analysis-cursors', steps: [...ex(HP), warm(0.01), ...A_('tran', { stop: '5m' }), idle, clickText('^Cursors$', 'button'), wait(1200)] },
    { name: 'analysis-goto', steps: [...ex(HP), warm(0.01), ...A_('tran', { stop: '5m' }), idle, async p => { await p.click('#ws-time', { clickCount: 3 }); await p.type('#ws-time', '2.5m'); await p.keyboard.press('Enter'); await sleep(800); }] },
    { name: 'analysis-step-ac', steps: [...ex(HP), e(() => { const c = window.__bs.firstPartOfType(['cap']); window.__bs.A.setParam('step', 'param', c + '.c'); window.__bs.A.setParam('step', 'values', '10n, 22n, 47n, 100n'); window.__bs.A.setParam('step', 'base', 'ac'); }), ...A_('step'), idle, wait(500)] },
    { name: 'analysis-edited', steps: [...ex(HP), warm(0.01), ...A_('ac'), idle, e(() => { const r = window.__bs.firstPartOfType(['res']); window.__bsState.C.applyOps({ op: 'set', id: r, key: 'r', value: 2200 }, 'user', { summary: 'Changed a resistor' }); }), wait(1200)] },
    { name: 'analysis-notrun', steps: [...ex(HP), warm(0.01), ...A_('ac'), idle, run('analysis.show.fft'), wait(1200)] },
    { name: 'analysis-fit-y', steps: [...ex(HP), warm(0.01), ...A_('tran', { stop: '20m' }), idle, async p => { const b = await p.$('canvas[aria-label="Waveform plot"]'); const r = await b.boundingBox(); for (let i = 0; i < 3; i++) { await p.mouse.move(r.x + r.width * 0.6, r.y + r.height * 0.5); await p.mouse.wheel({ deltaY: -300 }); await sleep(400); } await sleep(800); }] },
    { name: 'ltspice-import', steps: [e(j => { window.__bs.openDocJson(j, 'astable (LTspice import)'); }, JSON.parse(readFileSync('D:/BetterSPICE-temp/agents/docs/ltspice-astable.bsc', 'utf8'))), wait(1500), e(() => { const C = window.__bsState.C, d = C.doc.peek(); const ops = ['Q1', 'Q2'].map(id => d.parts.find(p => p.id === id)).filter(Boolean).map(q => ({ op: 'probe', probe: { label: q.id + ' collector', kind: 'v', at: q.pins[0] } })); C.applyOps(ops, 'user'); }), e(() => { window.__bs.A.setParam('tran', 'stop', '25m'); window.__bs.A.setParam('tran', 'maxStep', '2u'); }), e(() => window.__bs.runAnalysis('tran')), wait(1500), idle, view('split'), wait(1200), e(() => window.__bsEditor.fit(false)), wait(1500)] },
    // 0.4.1 docs-shots
    { name: 'analysis-noise', steps: [...ex('transistor-amplifiers/common-emitter-noise.bsc'), pause, ...A_('noise'), idle, wait(1500)] },
    { name: 'analysis-pz', steps: [...ex('filters/sallen-key-poles-zeros.bsc'), pause, ...A_('pz'), idle, wait(1500)] },
    { name: 'analysis-loop', steps: [...ex('op-amp-circuits/opamp-capacitive-load-loop-gain.bsc'), pause, ...A_('loop'), idle, wait(2000)] },
    { name: 'setup-noise', steps: [...ex('transistor-amplifiers/common-emitter-noise.bsc'), pause, e(() => window.__bs.setup('noise')), wait(1000)], clip: clipSel('.dlg', 0) },
    { name: 'setup-loop', steps: [...ex('op-amp-circuits/opamp-capacitive-load-loop-gain.bsc'), pause, e(() => window.__bs.setup('loop')), wait(1000)], clip: clipSel('.dlg', 0) },
    { name: 'logic-decoders', clip: dsDockClip, steps: [openOnly('Passives'), ...ex('digital-control/mcu-can-two-nodes.bsc'), e(() => window.__bsState.S.setSpeed(1)), warm(0.02), pause, dock('logic'), wait(2500), clickText('^Table$', 'button'), wait(1500), p => p.mouse.move(1000, 300)] },
    { name: 'live-hover-wire', steps: [...ex(BJT), look('new'), warm(0.02), hoverWire], clip: CANVAS },
    { name: 'live-hover-pin', steps: [...ex(BJT), look('new'), warm(0.02), hoverPin('npn')], clip: CANVAS },
    { name: 'op-on-schematic', steps: [...ex(BJT), pause, ...A_('op'), idle, wait(800), view('schematic'), run('view.opOnSchematic'), wait(1500), p => p.mouse.move(5, 500), wait(500)], clip: CANVAS },
    { name: 'pin-probe', steps: [...ex(BJT), e(() => { const d = window.__bsState.C.doc.peek(); const q = d.parts.find(q => q.type === 'npn'); window.__bsState.C.applyOps([{ op: 'probe', probe: { label: 'I ' + q.id + ' B', kind: 'i', part: q.id, pin: 1 } }], 'user'); }), warm(0.02), dock('scope'), wait(2500)] },
    { name: 'mosfet-hint', steps: [...ex('power-and-drives/inductive-load-flyback.bsc'), pause, e(() => { const m = window.__bs.firstPartOfType(['nmos']); window.__bs.select([m]); }), wait(1200), clickText('^PARAMETERS$', 'aside.side *'), wait(800), e(() => { const el = [...document.querySelectorAll('aside.side *')].find(x => x.children.length === 0 && /Set from rating/.test(x.textContent || '')); if (el) el.scrollIntoView({ block: 'center' }); else [...document.querySelectorAll('aside.side *')].forEach(x => { if (x.scrollHeight > x.clientHeight + 20) x.scrollTop = 99999; }); }), wait(600)], clip: clipSel('aside.side', 0, 700) },
    { name: 'seg7x4', steps: [...ex('displays/seven-segment-4-digit-multiplex.bsc'), look('new'), warm(0.0015), wait(800)], clip: CANVAS },
    { name: 'model-compare', steps: [...ex('power-and-drives/inductive-load-flyback.bsc'), pause, e(() => { const m = window.__bs.firstPartOfType(['nmos']); window.__bs.model(m, 'library'); }), wait(2500), async p => { await p.click('.dlg.mdl input[aria-label="Search compatible models"]'); await p.keyboard.type('BSS'); await sleep(1500); for (const n of [0, 1, 2]) { await p.evaluate(n => { const c = [...document.querySelectorAll('.dlg.mdl input[type=checkbox]')][n]; if (c) c.click(); }, n); await sleep(600); } await sleep(2000); }], clip: clipSel('.dlg.mdl', 0) },
    { name: 'library-protection', steps: [pause, openOnly('Protection'), wait(1200), clickText('^TVS diodes$', 'aside.lib *'), wait(1200), e(() => { const hh = [...document.querySelectorAll('aside.lib *')].find(x => x.children.length === 0 && /^TVS/i.test((x.textContent || '').trim())); if (hh) hh.scrollIntoView({ block: 'start' }); }), wait(700)], clip: clipSel('aside.lib', 0, 700) },
  ];
}

export function NEW(h) {
  const { ev: e, wait, sleep, ex, pause, run, dock, warm, select, clipSel, menu, clickText, view } = h;
  const { look, box, openOnly, idle, A_, dsDockClip } = helpers(h);
  const HP = 'filters/active-high-pass.bsc';
  const CANVAS = box(280, 84, 1000, 654);
  const menuClip = clipSel('nav.menu .drop, nav.menu .mbtn[aria-expanded=true]', 10);
  // hover a menu row so its submenu opens
  const hoverRow = text => async p => {
    const xy = await p.evaluate(t => { const el = [...document.querySelectorAll('nav.menu .drop *')].find(x => x.children.length <= 2 && (x.innerText || '').trim().startsWith(t)); if (!el) return null; const r = el.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }, text);
    if (!xy) throw new Error('no menu row ' + text);
    await p.mouse.move(xy[0], xy[1], { steps: 3 }); await sleep(800);
  };
  const subClip = p => p.evaluate(() => {
    const els = [...document.querySelectorAll('nav.menu .drop, nav.menu .mbtn[aria-expanded=true], nav.menu .sub, nav.menu [role=menu]')].filter(x => { const r = x.getBoundingClientRect(); return r.width > 0 && r.height > 0; });
    const rs = els.map(x => x.getBoundingClientRect());
    const x = Math.max(0, Math.min(...rs.map(r => r.left)) - 10), y = Math.max(0, Math.min(...rs.map(r => r.top)) - 10);
    return { x, y, width: Math.min(innerWidth - x, Math.max(...rs.map(r => r.right)) - x + 10), height: Math.min(innerHeight - y, Math.max(...rs.map(r => r.bottom)) - y + 10) };
  });
  const bandOn = e(() => window.__bs.run('view.tolBand'));
  return [
    // the live tolerance band on the scope (0.5.0)
    { name: 'tol-band', steps: [openOnly('Passives'), ...ex(process.env.TB_EX ?? 'filters/rc-low-pass.bsc'), bandOn, warm(0.03), dock('scope'), run('view.scope'), wait(4000)] },
    { name: 'tol-band-scope', steps: [openOnly('Passives'), ...ex('filters/rc-low-pass.bsc'), bandOn, warm(0.03), dock('scope'), run('view.scope'), wait(4000)], clip: dsDockClip },
    // the notes chip at the end of the legend, and its panel (0.6.0)
    { name: 'analysis-notes', steps: [...ex(process.env.NOTES_EX ?? 'switching-converters/buck-12v-to-5v.bsc'), pause, ...A_('tran', JSON.parse(process.env.NOTES_P ?? '{}')), idle, wait(1500)] },
    { name: 'analysis-notes-open', steps: [...ex(process.env.NOTES_EX ?? 'switching-converters/buck-12v-to-5v.bsc'), pause, ...A_('tran', JSON.parse(process.env.NOTES_P ?? '{}')), idle, wait(1500), e(() => document.querySelector('.an-notes-chip')?.click()), wait(900)] },
    // menus with their 0.5.0 / 0.6.0 rows open
    { name: 'menu-view-plot', steps: [pause, menu('View')[0], hoverRow('Plot drawing')], clip: subClip },
    { name: 'menu-file-session', steps: [pause, menu('File')[0]], clip: menuClip },
    // a heavy board on the native live engine: its status bar
    { name: 'statusbar-native', steps: [e(d => window.__bs.openDocJson(d, 'rc-ladder-150.bsc'), LADDER), wait(1500), warm(0.0005), wait(4000)], clip: p => p.evaluate(() => ({ x: 0, y: innerHeight - 30, width: innerWidth, height: 30 })) },
    { name: 'ladder-native', steps: [e(d => window.__bs.openDocJson(d, 'rc-ladder-150.bsc'), LADDER), wait(1500), warm(0.0005), wait(4000)] },
    // everything rotates: grounds, flags, test points turned
    { name: 'rotate-all', steps: [e(d => window.__bs.openDocJson(d, 'rotate.bsc'), ROT), wait(900), e(() => {
      const C = window.__bsState.C, ops = [];
      for (let r = 0; r < 4; r++) {
        const x = 6 + r * 8;
        ops.push({ op: 'add', part: { type: 'gnd', at: [x, 4], rot: r } });
        ops.push({ op: 'add', part: { type: 'tp', at: [x, 10], rot: r } });
        ops.push({ op: 'power', net: 'VCC', at: [x, 16], style: 'bar', rot: r });
        ops.push({ op: 'add', part: { type: 'conn', at: [x, 22], rot: r } });
      }
      C.applyOps(ops, 'user', { summary: 'Turned parts' });
    }), wait(600), e(() => window.__bsEditor.fit(false)), wait(800), pause, p => p.mouse.move(5, 500), wait(400)], clip: CANVAS },
    // Classic look with orange and blue voltage colours (runs after capture.mjs's own scene of this name and replaces it)
    { name: 'voltage-colours', steps: [look('classic'), wait(300), run('view.vcolor'), warm(0.12), wait(1200)] },
    // All signals on a class-D amplifier, a few plotted, values at the pointer
    { name: 'signal-list', steps: [...ex('audio/class-d-amplifier-half-bridge.bsc'), pause, ...A_('tran'), idle, wait(800), clickText('^All signals', 'button'), wait(1500),
      async p => { for (const n of [2, 4]) { await p.evaluate(n => { const r = [...document.querySelectorAll('.sl-row')].filter(x => x.getAttribute('aria-checked') === 'false')[n]; r?.click(); }, n); await sleep(700); } },
      async p => { const b = await p.$('canvas[aria-label="Waveform plot"], .wave-plot'); const r = await b.boundingBox(); await p.mouse.move(r.x + r.width * 0.55, r.y + r.height * 0.4); await sleep(1200); }] },
    // README: an MCU running, its pins coloured by state, its code beside it (the description text kept out of view)
    { name: 'mcu-pins', steps: [...ex('digital-control/mcu-pot-pwm-fan.bsc'), warm(0.4), select(['U1']), wait(600), e(() => { [...document.querySelectorAll('.insp-tabs button')].find(x => x.textContent === 'Code')?.click(); const m = document.querySelector('.meas-panel'); if (m) m.style.display = 'none'; }), wait(800),
      e((z, mx) => { const p = window.__bsState.C.doc.peek().parts.find(x => x.id === 'U1'); const xs = p.pins.map(q => q[0]), ys = p.pins.map(q => q[1]); const cx = (Math.min(...xs) + Math.max(...xs)) / 2, cy = (Math.min(...ys) + Math.max(...ys)) / 2; window.__bsState.C.view.value = { zoom: z, cx: cx + mx, cy }; }, Number(process.env.MCU_ZOOM ?? 2.2), Number(process.env.MX ?? 0)), run('view.vlegend'), wait(1500), e(sy => { const el = [...document.querySelectorAll('aside.side *')].find(x => x.scrollHeight > x.clientHeight + 20 && getComputedStyle(x).overflowY !== 'visible'); if (el) el.scrollTop = sy; }, Number(process.env.SY ?? 0)), wait(600), p => p.mouse.move(5, 500), wait(800)] },
    // the Newton predictor in the Transient setup
    { name: 'setup-tran', steps: [...ex(HP), pause, e(() => window.__bs.setup('tran')), wait(1000)], clip: clipSel('.dlg', 0) },
  ];
}
// an RC ladder of 150 parts: a heavy board, so the desktop app runs its live view on the native engine
const LADDER = (() => {
  const parts = [{ id: 'V1', type: 'vsin', pins: [[0, 0], [0, 4]], p: { amp: 1, freq: 1000 } }, { id: 'G0', type: 'gnd', pins: [[0, 4]] }];
  const wires = [];
  for (let i = 0; i < 75; i++) {
    const x = i * 4;
    parts.push({ id: 'R' + (i + 1), type: 'res', pins: [[x, 0], [x + 4, 0]], p: { r: 100 } });
    parts.push({ id: 'C' + (i + 1), type: 'cap', pins: [[x + 4, 0], [x + 4, 4]], p: { c: 1e-8 } });
    wires.push([x, 4, x + 4, 4]);
  }
  return { bsc: 1, name: 'rc-ladder-150', sim: { dt: 1e-6, speed: 0.001, vRange: 2 }, parts, wires, labels: [{ name: 'OUT', at: [300, 0] }], probes: [{ label: 'V IN', kind: 'v', at: [0, 0] }, { label: 'V OUT', kind: 'v', at: [300, 0] }] };
})();
const ROT = { bsc: 1, name: 'rotate', sim: { dt: 1e-6, speed: 0.01, vRange: 10 }, parts: [], wires: [], labels: [], probes: [] };

// ---- 0.7.0: pictures of the new features (calculators, curve editor, fuses, probe names, power flags, editable shortcuts)
export function NEW070(h) {
  const { ev: e, wait, sleep, run, select, clickText, clipSel, warm, pause, key, ex, HP } = h;
  const PF = { bsc: 1, name: 'power-flag', sim: { dt: 1e-6, speed: 0.001, vRange: 4 }, parts: [
    { id: 'R1', type: 'res', pins: [[12, 6], [12, 12]], p: { r: 330 } }, { id: 'D1', type: 'led', pins: [[12, 12], [12, 18]], p: {} }, { id: 'GND1', type: 'gnd', pins: [[12, 18]] }],
    wires: [], labels: [], probes: [{ label: 'V R1', kind: 'v', at: [12, 6] }], power: [{ net: 'VCC', at: [12, 6], style: 'bar', v: 3.3 }] };
  const CAPB = { bsc: 1, name: 'cap-bias', sim: { dt: 1e-6, speed: 0.001, vRange: 10 }, parts: [
    { id: 'X1', type: 'cap', pins: [[10, 6], [10, 14]], p: { c: 1e-6, cbias: [[0, 1], [5, 0.8], [10, 0.45], [16, 0.25]] } },
    { id: 'R1', type: 'res', pins: [[16, 6], [16, 14]], p: { r: 1000 } }, { id: 'GND', type: 'gnd', pins: [[10, 14]] }],
    wires: [[10, 6, 16, 6], [10, 14, 16, 14]], labels: [], probes: [] };
  const calcItem = name => clickText('^' + name, '.calc-item, .calc-cc');
  const FULL = null;
  return [
    { name: 'calc-picker', steps: [...ex(HP), pause, async p => { await p.keyboard.down('Control'); await p.keyboard.down('Shift'); await p.keyboard.press('c'); await p.keyboard.up('Shift'); await p.keyboard.up('Control'); await sleep(500); }, wait(300), async p => { await p.keyboard.type('fil'); await sleep(500); }], clip: clipSel('.calc-pbox', 14) },
    { name: 'calc-window', steps: [...ex('filters/rc-low-pass.bsc'), pause, run('tools.calcWindow'), wait(700), calcItem('Low pass'), wait(1000)] },
    { name: 'calc-overview', steps: [pause, run('tools.calcWindow'), wait(700), calcItem('All calculators'), wait(900)] },
    { name: 'calc-pcb', steps: [pause, run('tools.calcWindow'), wait(700), calcItem('Trace current'), wait(1200)] },
    { name: 'insp-curve', steps: [e(d => window.__bs.openDocJson(d, 'cap-bias.bsc'), CAPB), wait(900), pause, select(['X1']), wait(1200), e(() => { document.querySelector('.insp-panel [data-curve]')?.scrollIntoView({ block: 'center' }); }), wait(600)], clip: clipSel('aside.side', 0, 800) },
    { name: 'fuse-pop', steps: [...ex('protection/fuse-blow-on-short.bsc'), warm(0.05), wait(500), select(['F1']), wait(1000)] },
    { name: 'fuse-inspector', steps: [...ex('protection/fuse-blow-on-short.bsc'), warm(0.06), wait(1500), pause, select(['F1']), wait(1000)], clip: clipSel('aside.side', 0, 560) },
    { name: 'probe-name', steps: [...ex(HP), warm(0.01), pause, e(() => { const C = window.__bsState.C, p = C.doc.peek().probes[0]; C.applyOps({ op: 'set', id: C.probeId(p), key: 'name', value: 'Filter output' }, 'user', { summary: 'Named a probe' }); window.__bs.select([C.probeId(p)]); }), wait(1200)] },
    { name: 'power-flag', steps: [e(d => window.__bs.openDocJson(d, 'power-flag.bsc'), PF), wait(900), warm(0.003), select(['pw:VCC@12,6']), wait(1200)] },
    { name: 'keys-edit', steps: [pause, key('?'), wait(700), e(() => { const b = [...document.querySelectorAll('.dlg button')].find(x => /^Edit$/.test(x.textContent.trim())); b?.click(); }), wait(600)] },
  ];
}

// 0.8.0: the Digits control and offset axis labels, the scope header's Digits, the divider's Solve mode, an Inspector slider
// range, the vendor-run memory warning (needs BSPICE_MODELS; BSPICE_MAX_MEMORY=3G makes the warning come early).
export function NEW080(h) {
  const { ev: e, wait, sleep, run, select, clickText, clipSel, pause } = h;
  const { idle, dsDockClip } = helpers(h);
  const UV = { bsc: 1, name: 'uV on 15 V', sim: { dt: 1e-6, speed: 1e-3, vRange: 20, simulate: { stop: 2e-4, maxStep: 2e-7 } },
    parts: [{ id: 'V1', type: 'vsin', pins: [[0, 0], [0, 4]], p: { offset: 15.0579922634, amp: 5e-6, freq: 1e4 } },
      { id: 'R1', type: 'res', pins: [[0, 0], [6, 0]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[0, 4]] }],
    wires: [], labels: [{ name: 'OUT', at: [6, 0] }], probes: [{ label: 'V OUT', kind: 'v', at: [6, 0] }] };
  const openUV = [e(async d => { await window.__bs.openDocJson(d, 'uv-on-15v.bsc'); window.__bs.run('view.schematic'); }, UV), wait(1200)];
  const more = sel => async p => { for (let i = 0; i < 2; i++) { await p.click(sel + ' .dig-ctl button[aria-label="More digits"]'); await sleep(350); } };
  const SL = { bsc: 1, name: 'slider-range', sim: { dt: 1e-5, speed: 0.01, vRange: 30 }, parts: [
    { id: 'V1', type: 'vdc', pins: [[6, 4], [6, 10]], p: { v: 20.6 }, sliders: { v: { min: -10, max: 30, log: false } } },
    { id: 'R1', type: 'res', pins: [[12, 4], [12, 10]], p: { r: 1000 } }, { id: 'G1', type: 'gnd', pins: [[6, 10]] }],
    wires: [[6, 4, 12, 4], [6, 10, 12, 10]], labels: [], probes: [] };
  const dv = async (p, key, text) => { await p.click(`#calc-f-divider-${key}`, { clickCount: 3 }); await p.keyboard.type(text); await p.keyboard.press('Enter'); await sleep(300); };
  const FLY = 'vendor-chip-regulators/offline-flyback-uc3843-230vac-12v.bsc';
  return [
    { name: 'analysis-digits', steps: [...openUV, e(() => window.__bs.run('sim.simulate')), wait(800), idle, e(() => window.__bs.run('view.analysis')), wait(1200),
      async p => { await p.click('#ws-time', { clickCount: 3 }); await p.keyboard.type('100u'); await p.keyboard.press('Enter'); await sleep(700); },
      more('.wave-legend'), wait(600)] },
    { name: 'scope-digits', steps: [...openUV, e(() => { window.__bs.run('view.scope'); window.__bsState.S.play(); }), wait(3000), pause, wait(600),
      more('.sp-head'), wait(600)], clip: dsDockClip },
    { name: 'insp-slider-range', steps: [e(d => window.__bs.openDocJson(d, 'slider-range.bsc'), SL), wait(1000), pause, select(['V1']), wait(1200)], clip: clipSel('aside.side', 0, 520) },
    { name: 'calc-divider', steps: [pause, e(() => { try { sessionStorage.removeItem('bs.calc.session'); } catch { /* none */ } }), e(() => window.__bs.run('calc.divider')), wait(1200),
      clickText('^Reset to the defaults$', '.calc-view button'), wait(400),
      e(() => { const f = document.querySelector('#calc-f-divider-r1')?.closest('.calc-field'); f?.querySelector('.calc-solve')?.click(); }), wait(400),
      async p => { await dv(p, 'vs', '5'); await dv(p, 'r2', '10k'); await dv(p, 'vo', '3V3'); }, wait(900)] },
    { name: 'run-memory', steps: [e(f => window.__bs.openExamplePath(f), FLY), wait(4000), e(() => window.__bs.run('view.analysis')), wait(800),
      e(() => { window.__runP = window.__bs.runAnalysis('tran').catch(() => {}); }),
      async p => { for (let i = 0; i < 900; i++) { if (await p.evaluate(() => !!document.querySelector('[data-testid="run-memory"]')?.innerText)) break; await sleep(250); } await sleep(6000); }] },
  ];
}

// ---- 0.8.1: the calculators' Simple and Advanced views, full screen, the library pickers and Verify in simulation
export function NEW081(h) {
  const { ev: e, wait, sleep } = h;
  const IDS = ['divider', 'filter', 'lc', 'reactance', 'tau', 'atten', 'led', 'opamp', 'timer555', 'buck', 'crystal', 'thermal', 'trace', 'via', 'impedance', 'wire', 'db'];
  const until = (fn, ms = 15000) => async p => { const t0 = Date.now(); while (Date.now() - t0 < ms) { if (await p.evaluate(fn)) return; await sleep(150); } throw new Error('timed out: ' + String(fn).slice(0, 80)); };
  const btn = (sel, src) => async p => { const ok = await p.evaluate((sel, src) => { const r = new RegExp(src); const b = [...document.querySelectorAll(sel)].find(b => r.test(b.textContent.trim()) && b.getBoundingClientRect().width > 0); b?.click(); return !!b; }, sel, src); if (!ok) throw new Error(`no button ${src} in ${sel}`); await sleep(500); };
  const full = want => async p => { const on = await p.evaluate(() => !!document.querySelector('.calc-win.full')); if (on !== want) { await p.keyboard.press('F11'); await sleep(1200); } };
  const open = id => [e(() => { try { sessionStorage.removeItem('bs.calc.session'); } catch { /* none */ } }), e(id => window.__bs.run('calc.' + id), id), until(() => !!document.querySelector('.calc-main .calc-head')), wait(600)];
  const adv = id => [...open(id), btn('.calc-viewsw button', '^Advanced$'), until(() => !!document.querySelector('.calc-main .adv')), wait(900)];
  const simple = id => [...open(id), full(false), btn('.calc-viewsw button', '^Simple$'), until(() => !!document.querySelector('.calc-view')), wait(700)];
  const blank = e(() => window.__bsState.C.openDoc({ bsc: 1, name: 'calc', sim: {}, parts: [], wires: [], labels: [], probes: [] }));
  const verify = (id, re) => [blank, wait(600), ...adv(id), full(false), wait(800), e(() => { const b = [...document.querySelectorAll('.calc-main button')].find(x => /Back$/.test(x.textContent.trim())); b?.click(); }), wait(900), until(() => !!document.querySelector('.adv-tabs')), btn('.adv-tabs button', 'Verify in simulation'), btn('.calc-main .adv-btn', re),
    until(() => /all pass/i.test(document.body.innerText), 120000), wait(1500)];
  return [
    { name: 'calc-switch', steps: [...simple('divider')] },
    ...IDS.map(id => ({ name: 'calc-adv-' + id, steps: [...adv(id), full(true), wait(1200)] })),
    { name: 'calc-adv-window', steps: [...adv('buck'), full(false), wait(800)] },
    { name: 'calc-pick-ind', steps: [...adv('buck'), full(false), btn('.calc-main button', '^Inductor from library$'), wait(3000)] },
    { name: 'calc-pick-reg', steps: [...adv('buck'), full(false), btn('.calc-main button', '^Regulator from library$'), wait(2500)] },
    { name: 'calc-pick-opamp', steps: [...adv('opamp'), full(false), btn('.calc-main button', '^Op-amp from library$'), wait(4000)] },
    { name: 'calc-verify-lc', steps: verify('lc', '^Place circuit and run AC$') },
    { name: 'calc-verify-buck', steps: verify('buck', '^Place circuit and run$') },
  ];
}

// ---- 0.9.0: Bypass a part, the Step modes Temperature and Corners, the three new imports, the plain part-number search
export function NEW090(h) {
  const { ev: e, wait, sleep, run, select, clipSel, pause, warm } = h;
  const { idle, typeLib } = helpers(h);
  const DIV = 'basics/voltage-divider.bsc';
  const LED = 'basics/led-current-limit.bsc';
  const b64 = f => readFileSync(new URL('../../' + f, import.meta.url)).toString('base64');
  // a file dropped on the window (the same path as File > Import)
  const drop = (name, b64s, mime = 'application/octet-stream') => async p => {
    await p.evaluate((name, b64s, mime) => {
      const bin = Uint8Array.from(atob(b64s), c => c.charCodeAt(0));
      const dt = new DataTransfer(); dt.items.add(new File([bin], name, { type: mime }));
      const ev = t => new DragEvent(t, { dataTransfer: dt, bubbles: true, cancelable: true });
      const T = document.querySelector('main.canvas'); T.dispatchEvent(ev('dragover')); T.dispatchEvent(ev('drop'));
    }, name, b64s, mime);
    for (let i = 0; i < 80; i++) { if (await p.evaluate(() => !!document.querySelector('.dlg, [role=dialog]'))) break; await sleep(250); }
    await sleep(900);
  };
  const CIR = ['* RC low-pass from a SPICE netlist', 'V1 in 0 SIN(0 1 1k)', 'R1 in out 1k', 'C1 out 0 100n', '.tran 10u 5m', '.end', ''].join('\n');
  const stepRun = (params) => [...Object.entries(params).map(([pp, v]) => e((pp, v) => window.__bs.setAnalysisParam('step', pp, v), pp, v)), e(() => window.__bs.runAnalysis('step')), wait(2500), idle, wait(1200)];
  return [
    { name: 'bypass-canvas', steps: [...h.ex(DIV), warm(0.02), e(() => window.__bs.select(['RL'])), run('part.bypass'), e(() => window.__bs.select(['R1'])), run('part.bypassShort'), wait(1500), e(() => window.__bs.select(['RL'])), wait(1200)] },
    { name: 'bypass-inspector', steps: [...h.ex(DIV), warm(0.02), e(() => window.__bs.select(['RL'])), run('part.bypass'), wait(1500)], clip: clipSel('aside.side', 0, 560) },
    { name: 'step-temp-setup', steps: [...h.ex(LED), pause, e(() => { window.__bs.setAnalysisParam('step', 'mode', 'temp'); window.__bs.setup('step'); }), wait(900)], clip: clipSel('.dlg', 0) },
    { name: 'step-corners-setup', steps: [...h.ex(LED), pause, e(() => { window.__bs.setAnalysisParam('step', 'mode', 'corners'); window.__bs.setup('step'); }), wait(900)], clip: clipSel('.dlg', 0) },
    { name: 'analysis-step-temp', steps: [...h.ex(LED), ...stepRun({ mode: 'temp', temps: '-40, 25, 85', base: 'tran' })] },
    { name: 'analysis-step-corners', steps: [...h.ex(LED), ...stepRun({ mode: 'corners', temps: '-40, 85', base: 'tran' })] },
    { name: 'import-cir', steps: [pause, drop('rc-lowpass.cir', Buffer.from(CIR).toString('base64'), 'text/plain')] },
    { name: 'import-multisim', steps: [pause, drop('VoltageDivider.ms13', b64('crates/bs-import/tests/fixtures/multisim/VoltageDivider.ms13'))] },
    { name: 'import-altium', steps: [pause, drop('Buck.SchDoc', b64('crates/bs-import/tests/fixtures/altium/buck/Buck.SchDoc'))] },
    { name: 'library-search-plain', steps: [pause, typeLib('1N5819')], clip: clipSel('aside.lib', 0, 600) },
    { name: 'library-search-plain2', steps: [pause, typeLib('AMS1117')], clip: clipSel('aside.lib', 0, 600) },
  ];
}

// ---- 1.0.0: a quantity probe on a motor, the pulse source's Duty cycle field, the duty printed over a controller's
// GATE pin, the toolbar of an empty schematic and the live view's start-up kick offer
export function NEW100(h) {
  const { ev: e, wait, sleep, run, select, clipSel, pause, warm } = h;
  const MOTOR = 'motors/h-bridge-speed-direction-ramp.bsc';
  const TL494 = 'power-management/tl494-buck-12v-to-5v.bsc';
  // a box around a part on the canvas, in page pixels (pad grid units on each side)
  const around = (id, padX, padY) => p => p.evaluate((id, padX, padY) => {
    const ed = window.__bsEditor, r = ed.canvas.getBoundingClientRect(), s = 20 * ed.scale;
    const q = window.__bsState.C.doc.peek().parts.find(x => x.id === id);
    const xs = q.pins.map(v => v[0]), ys = q.pins.map(v => v[1]);
    const x0 = r.left + ed.ox + (Math.min(...xs) - padX) * s, y0 = r.top + ed.oy + (Math.min(...ys) - padY) * s;
    const x1 = r.left + ed.ox + (Math.max(...xs) + padX) * s, y1 = r.top + ed.oy + (Math.max(...ys) + padY) * s;
    const x = Math.max(r.left, x0), y = Math.max(r.top, y0);
    return { x, y, width: Math.min(r.right, x1) - x, height: Math.min(r.bottom, y1) - y };
  }, id, padX, padY);
  return [
    { name: 'quantity-probe', steps: [...h.ex(MOTOR), e(() => window.__bsState.C.applyOps({ op: 'probe', probe: { kind: 'q', part: 'M1', q: 'rpm' } })), warm(0.5), e(() => window.__bs.select([])), wait(400), pause, wait(300)], clip: around('M1', 9, 6) },
    { name: 'insp-pulse-duty', steps: [e(() => window.__bsState.C.openDoc({ bsc: 1, name: 'pulse', parts: [{ type: 'vpulse', id: 'V1', pins: [[10, 10], [10, 14]], p: { v1: 0, v2: 5, rise: 1e-6, fall: 1e-6, width: 2.6e-4, period: 1e-3 } }, { type: 'res', id: 'R1', pins: [[10, 10], [16, 10]], p: { r: 1000 } }, { type: 'gnd', id: 'G1', pins: [[10, 14]] }, { type: 'gnd', id: 'G2', pins: [[16, 14]] }], wires: [[16, 10, 16, 14]], labels: [], probes: [] })), wait(900), select(['V1']), wait(900), pause, e(() => { const l = [...document.querySelectorAll('aside.side label, aside.side span, aside.side div')].find(x => /^Duty cycle/.test(x.textContent.trim()) && x.children.length < 3); l?.scrollIntoView({ block: 'center' }); }), wait(500)], clip: p => p.evaluate(() => {
      // from the TIMING heading to the Start delay row of the Inspector
      const side = document.querySelector('aside.side').getBoundingClientRect();
      const find = re => [...document.querySelectorAll('aside.side *')].filter(x => x.children.length === 0 && re.test(x.textContent.trim())).map(x => x.getBoundingClientRect()).find(r => r.height > 0);
      const a = find(/^Timing$/i), b = find(/^Start delay$/);
      return a && b ? { x: side.left, y: a.top - 8, width: side.width, height: b.bottom - a.top + 22 } : null;
    }) },
    { name: 'gate-duty', steps: [...h.ex(TL494), warm(0.004), pause, wait(400)], clip: around('U1', 10, 7) },
    { name: 'empty-toolbar', steps: [e(() => window.__bsState.C.openDoc({ bsc: 1, name: 'untitled', parts: [], wires: [], labels: [], probes: [] })), wait(1200)], clip: clipSel('div.tool') },
  ];
}

// 1.1.0: Help > Suggest a feature with one picture added, and library rows with the Unverified and Corrected from datasheet tags.
export function NEW110(h) {
  const { ev: e, wait, sleep, run, pause, clipSel } = h;
  const PIC = 'docs/manual/img/live-look-new.jpg';
  // README picture of the curve editor (the 1.0.0 picture was kept because that build drew a false W_PARAM_KEY tag on cbias)
  const CAPDOC = {
    bsc: 1, name: 'x7r-bias', sim: { dt: 1e-6, speed: 0.001, vRange: 6 },
    parts: [
      { id: 'V1', type: 'vdc', pins: [[10, 8], [10, 12]], p: { v: 5 } }, { id: 'R1', type: 'res', pins: [[16, 8], [20, 8]], p: { r: 1000 } },
      { id: 'C1', type: 'cap', pins: [[26, 8], [26, 12]], p: { c: 1e-6, cbias: [[0, 1], [2, 0.82], [4, 0.58], [6, 0.4], [10, 0.22]] } },
      { id: 'GND1', type: 'gnd', pins: [[10, 15]] }, { id: 'GND2', type: 'gnd', pins: [[26, 15]] },
    ],
    wires: [[10, 8, 16, 8], [20, 8, 26, 8], [10, 12, 10, 15], [26, 12, 26, 15]],
    labels: [{ name: 'OUT', at: [23, 8] }], probes: [{ label: 'V OUT', kind: 'v', at: [23, 8] }],
  };
  const { select, warm } = h;
  return [
    { name: 'curve-editor', steps: [e(d => window.__bs.openDocJson(d, 'x7r.bsc'), CAPDOC), wait(1200), pause, select(['C1']), wait(900),
      e(() => { const el = [...document.querySelectorAll('aside.side *')].find(x => x.children.length === 0 && x.textContent.includes('Capacitance against DC bias')); if (el) el.scrollIntoView({ block: 'start' }); }), wait(600)] },
    { name: 'suggest-dialog', steps: [
      e(() => window.__bs.openExamplePath('basics/rc-charge.bsc')), wait(1200), pause, run('help.suggest'), wait(900),
      async p => {
        await p.click('[data-testid="sg-what"]'); await p.keyboard.type('A Smith chart for the S-parameter plot');
        await p.click('[data-testid="sg-why"]'); await p.keyboard.type('I match antennas and the Bode plot cannot show the impedance as a circle.');
        const inp = await p.$('[data-testid="sg-file"]');
        await inp.uploadFile(path.resolve(process.env.BS_REPO ?? '.', PIC));
        await sleep(2500);
      },
    ], clip: clipSel('.dlg.report-problem', 0) },
    { name: 'unverified-tags', steps: [pause, wait(300), async p => { await p.click('aside.lib input'); await p.keyboard.type('BAS16'); await sleep(2000); }], clip: clipSel('aside.lib', 0, 600) },
  ];
}
