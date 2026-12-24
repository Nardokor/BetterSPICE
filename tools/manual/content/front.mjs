// Front matter: Start here (one page, five doors) and Quick start (two pages, no choices).
import { meta, callout, fig, k, m, ref, see, ifsee, steps, tip } from '../lib.mjs';

// ------------------------------------------------------------------ Start here
const startHere = () => `
<h1 class="h2">Start here</h1>
<p class="lead">Pick the line that sounds like you. Each one is a link.</p>
<div class="doors">
  <div class="door"><div class="q"><span>New to BetterSPICE</span>I want to see it work</div>
    <div class="go"><div>${ref('quick', 'Quick start: a running circuit in five minutes')}</div><div>${ref('t1', 'Tutorial 1: draw an RC filter and watch it run')}</div><div>${ref('install', 'Install and start')}</div></div></div>
  <div class="door"><div class="q"><span>Know what you want</span>I want to get something done</div>
    <div class="go"><div>${ref('tasks', 'Task index: every "How do I" in your words')}</div><div>${ref('howto-sim#Find the frequency response and the phase margin', 'Find the phase margin of a loop')}</div><div>${ref('howto-parts#Make a part from a datasheet', 'Make a part from a datasheet')}</div><div>${ref('howto-io#Import a KiCad or EasyEDA Pro design', 'Import a KiCad or EasyEDA Pro design')}</div></div></div>
  <div class="door stuck"><div class="q"><span>Something is wrong</span>It stopped, reads 0 V or looks wrong</div>
    <div class="go"><div>${ref('trouble', 'Troubleshooting by symptom, with the exact messages')}</div><div>${ref('diagnostics', 'Diagnostics: every E_ and W_ code and its fix')}</div><div>${ref('trouble#Reporting a problem', 'Reporting a problem')}</div></div></div>
  <div class="door"><div class="q"><span>Looking something up</span>I need a key, a value or a setting</div>
    <div class="go"><div>${ref('card', 'Quick reference card (one page)')}</div><div>${ref('shortcuts', 'Keyboard shortcuts by task')}</div><div>${ref('analyses', 'Every analysis and its setup fields')}</div><div>${ref('dev-passive', 'Every part and its parameters')}</div><div>${ref('files', 'File formats')}</div></div></div>
  <div class="door"><div class="q"><span>Curious</span>I want to understand why</div>
    <div class="go"><div>${ref('concepts', 'How BetterSPICE thinks: live simulation and Simulate')}</div><div>${ref('concepts#When to trust which result', 'When to trust which result')}</div><div>${ref('glossary', 'Glossary')}</div></div></div>
</div>
<div class="howto-find">
  <div><span class="hf">Search</span>Press ${k('Ctrl+F')} in your PDF viewer. The ${ref('glossary', 'glossary')} and the ${ref('tasks', 'task index')} list the words other simulators use too. The same manual is online, with a search box, at <b>bspicesim.com/manual/</b>.</div>
  <div><span class="hf">Read the signs</span>Labels on screen are in <b>bold</b>. Keys look like ${k('Ctrl+S')}. Menu paths look like ${m('File', 'Save as')}. What you type looks like <code>4k7</code>.</div>
  <div><span class="hf">Ask the app</span>${k('?')} lists every shortcut. ${k('Ctrl+K')} finds any command or part. ${k('E')} opens 1,007 example circuits that run as they open.</div>
</div>
`;

// ------------------------------------------------------------------ Quick start
const quickStart = () => `
<div class="kicker">Five minutes · no drawing</div>
<h1 class="h2">Quick start</h1>
<p class="lead">Open a filter that's already built, change one value while it runs, and read its frequency response. You need BetterSPICE installed (${ref('install')}) and nothing else.</p>
${fig('qs-example', 'The example <b>RC low-pass, 1.6 kHz</b> running: the circuit on the canvas, V in and V out on the scope below it. The library is to the left of the canvas and the inspector to the right.', '', { width: 120, crop: false })}
<h3>Open a running circuit</h3>
${steps([
  'Start BetterSPICE from the Start menu.' + see('A demonstration circuit opens, named <b>Rectifier and LDO · example</b>. The wires are coloured and dots move along them: the circuit is already running.'),
  'Press ' + k('E') + '.' + see('The example browser opens.'),
  'Type <code>rc low</code>, select <b>RC low-pass, 1.6 kHz</b> and press ' + k('Enter') + '.' + see('A new tab named <b>RC low-pass, 1.6 kHz · example</b> opens. The scope at the bottom shows two traces: <b>V in</b>, a 200 Hz sine with a fast 20 kHz ripple on it, and <b>V out</b>, the same slow sine with almost none of the ripple.') + ifsee('<b>paused</b> in the status bar,', 'press ' + k('Ctrl+R') + '.'),
])}
<h3>Change a value while it runs</h3>
${steps([
  'Click the capacitor <b>C1</b>.' + see('The inspector on the right shows C1 with <b>Capacitance</b> 100 nF and a slider under it.'),
  'Drag the <b>Capacitance</b> slider to the right.' + see('V out gets smaller and later, and the last of the ripple disappears. The circuit never stops: the change applies at once.'),
  'Press ' + k('Ctrl+Z') + '.' + see('Capacitance is back to 100 nF. The whole drag was one undo step.'),
])}
<h3>Read the frequency response</h3>
${steps([
  'Press ' + k('F7') + '.' + see('The example already has an AC setup (V1, 1 Hz to 1 MHz), so the sweep runs at once. The window splits: the schematic on top, the Analysis view below with the Bode plot, flat, then falling 20 dB per decade. The strip above the plot reads <b>−3 dB at 1.59 kHz</b>, which is 1 / (2π × 1 kΩ × 100 nF).') + ifsee('the <b>Simulation setup</b> dialog instead,', 'the circuit has no AC setup yet. Click <b>Run AC sweep</b> in it: the setup is saved, and ' + k('F7') + ' runs it from then on.'),
  'Press ' + k('Ctrl+1') + '.' + see('The schematic fills the window again, still running.'),
])}
${tip('Where next.', `Draw a circuit of your own in ${ref('t1')}. Look up a job in the ${ref('tasks', 'task index')}. If a step didn't work, go to ${ref('trouble')}.`)}
`;

export const FRONT = [
  { key: 'start', title: 'Start here', body: startHere },
  { key: 'quick', title: 'Quick start', body: quickStart },
];
