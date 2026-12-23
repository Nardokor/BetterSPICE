# BetterSPICE user guide

This guide covers what works in the build of BetterSPICE 1.3.0 (December 2026). The sections were checked against the
app. When something is known to be broken, the guide names it.

The BetterSPICE website is **https://bspicesim.com**: a simplified live demo that runs in the browser (**Try it**,
https://bspicesim.com/try.html), the full manual online (https://bspicesim.com/manual/) and the design calculators.
**Help > BetterSPICE website** opens it in your web browser, and **Help > About** links to it.

## 1. The window

| Area | What it is |
|---|---|
| Menu bar | The BetterSPICE wordmark, then File, Edit, View, Place, Simulate, Analysis, Tools, Examples, Help. On the right: **Follow AI**, the file name and saved state, and the view switch **Schematic / Analysis / Split** (Ctrl+1 / Ctrl+2 / Ctrl+3) |
| Toolbar | file and edit buttons, drawing tools, **Run / Pause**, step, reset, sim time, **Timebase** (simulated time per real second), the **Current** dot speed, and the accurate **Simulate** group: *Simulate for*, *max step* (empty means **Auto**, shown as "Auto 50 µs"), **Simulate (F5)**. In a narrow window the timebase shrinks to "10 ms/s ▾" and less-used groups move into **More** |
| Library (left) | search box (**/**), source chips (All, BSPART, LTspice, PSpice, TI, ADI, HSPICE, Verified only, Datasheet checked), then the part tree: families, then sub-groups, each with its **Symbols** (tiles to place) and its **Models** (vendor models) |
| Canvas | the schematic. While it runs, wire colour shows voltage and moving dots show current (see *Live look* in section 3). Hover a part for a V / I / P readout |
| Inspector (right) | the selected part: live V / I / P, model, main parameters in groups with headings (editable while it runs, with a reset button beside a changed value), **Assign model…**, **Quick model from datasheet** (not for resistors and capacitors), **All N parameters**, **Add to scope**, **Delete**. Programmable `ctrl` blocks and `mcu` parts get a **Code** tab. A ground gets its **Ground name** |
| Measurements (right) | every part's value, V, I and P, live |
| Dock (bottom) | Scope, Bode, FFT, Logic, Console, Diagnostics, Activity, Modules (the pins of the modules on the sheet, Alt+8) |
| Status bar | engine and its state (`Live MNA · WASM · running`, `native` in place of `WASM` for a circuit of 100 parts or more in the desktop app, `JS` for the fallback, then `· paused` or `· halted`, and `Live MNA · idle` on an empty sheet), ngspice state, step, cost per step, node count, frame rate, how many threads parameter steps and tolerance runs may use and how many the last run used ("Steps and tolerance 16 threads", "Last run 1 thread (a transient goes step by step)"), diagnostics count (red with errors, amber with warnings only). In a narrow window the optional readouts shrink and then hide, so the diagnostics count and the **F1** badge are never covered or cut |

The window needs at least 1024 x 640 pixels, so it fits a 1366 x 768 laptop screen. It is laid out for 1440 x 900 and
up, and opens at 1600 x 1000. In a narrow window the Analysis toolbar row wraps instead of running under the Inspector.

The app opens with a splash that shows the BetterSPICE logo, and the same wordmark stands at the left of the menu bar and
on the welcome card.

**Ctrl+K** opens the command palette (every command, searchable). **?** lists all shortcuts, and there every key can be changed: **Edit** on a row, then press the new keys (**Esc** cancels, **Backspace** clears). A key another command already has asks before it moves, **Reset** puts one key back and **Reset all to defaults** all of them. Your keys are remembered, and the status bar, menus, tooltips and the tours show them. **F10** opens the menu
bar from the keyboard, and **Ctrl+F6** / **Ctrl+Shift+F6** move the keyboard between the library, canvas, inspector
and dock. **Ctrl+B**, **Ctrl+Shift+B** and **Ctrl+J** hide the library, the inspector and the dock. Themes: **View > Theme** has Dark (the default), Graphite (dark gray, softer than Dark), Slate (a cool blue-gray between Graphite and Gray), Gray (light gray with no
white, softer than Light) and Light. **Ctrl+Shift+L** moves to the next one. Each changes the window, the canvas, the
scope and the plots, and every text colour stays at 4.5:1 or more. **F1** opens the user guide (the manual, inside the app) at the section about whatever the pointer is over. Help > User manual (PDF) opens the PDF, and Help > What's new lists what the current version brings. That list also opens by itself once, on the first start after an update, and closes with **Close** or **Esc**. On the first start of a new computer the welcome card shows first, and What's new opens after it closes.
In the desktop app, **File > Quit** closes BetterSPICE (tabs with unsaved changes ask Save, Don't save or Cancel first,
as closing the window does), and **Help > Open log folder** opens the folder that holds the app's log file, for a bug
report.

**Report a problem.** **Help > Report a problem** sends a bug report to the developer, from the desktop app and the web
app. Write what happened in the box. Below it the dialog shows everything **Send** sends: your text, the version, the
build (desktop app or web app), the system and the diagnostics text. Four boxes add more, and each starts off: the open
circuit file, a picture of the schematic, the circuit's part list and an address the developer can answer to. Nothing
leaves the computer until you press Send. The result line then says the report was sent, with its number, or why it was
not. **Copy the report** and **Open the issue page** (a GitHub issue with the text filled in) send nothing by themselves.
The report goes to report.bspicesim.com, is read only by the developer and is deleted from the service once it is on the
developer's PC ([PRIVACY.md](PRIVACY.md)).

**From the command line** (1.3.0): `bspice report-problem --text report.md` builds the same report. Add `--circuit <file.bsc>`,
`--log` or `--contact <address>` to put those in, and `--kind suggestion` for a wish. It prints every field and asks before
it sends. `--send` sends without the question, and a script without `--send` sends nothing. An AI agent has the tool
`report_problem`, which shows you the report and goes only when you accept.

**Suggest a feature.** **Help > Suggest a feature** (directly under Report a problem) sends a wish to the developer the same
way. Write what you would like in one line and what it would help you do below it. **Add pictures (up to 3)** takes PNG,
JPEG or WebP files of at most 2 MB each; the app shrinks each below 1 MB before sending, and every picture shows as a
thumbnail with a Remove button. Three boxes add more, and each starts off: the open circuit file, a picture of the
schematic and an address the developer can answer to. The box "This is what will be sent" lists every field and picture.
No diagnostics or log are sent with a suggestion. Nothing leaves the computer until you press Send.

**Updates.** The desktop app asks for a newer version at most once a day: it reads a signed file on bspicesim.com, and
GitHub only when the site does not answer. The request carries no circuit, file or personal data. The first start says
so, and **Help > Check for updates automatically** turns the check off (**Help > Check for updates…** still works). After
an update, the Updates dialog offers **Go back to <version>** and opens that release's page. On Windows, Debian and Arch the
releases since 0.6.0 hold patches only: install the 0.5.0 full setup, then the patch of the version you want ([INSTALL.md](INSTALL.md)). When BetterSPICE is installed for everyone on a Windows PC,
Windows asks for permission before an update is installed. Updates are for the desktop app: the web app is always the latest version.

**Keys another program takes.** A program can claim a key for the whole PC (a graphics driver's recording keys can take
**Ctrl+Shift+C**, **Ctrl+Shift+S** and others), and Windows then gives that key to it and never to BetterSPICE. Shortly
after start-up the desktop app on Windows checks its keys: Keyboard shortcuts marks each key taken this way, a notice
names the commands that cannot get their key (**Don't show again** turns it off for that set of keys), and a key you pick
there is checked at once. Pick another key, or free it in the program that holds it.

**The app in your browser.** **View > Open in browser** (or `betterspice.exe --browser`) runs the installed app in a
tab of your web browser at `http://127.0.0.1:47810/`, with everything the window has: ngspice and PSpice, the vendor
library, your parts, native Open and Save, reports and agents. A second BetterSPICE process with no window does the
work. It answers only on this computer and only to the page it served (with the key in
`%APPDATA%\BetterSPICE\browser-token`), and it quits about 90 s after its last tab closed. The page keeps its own
theme, keys and autosave copy. Keys the browser keeps (Ctrl+W, Ctrl+T, Ctrl+N) never reach the app, and updates install
from the window.

**Start where you left off.** The tabs you had open come back at the next start, in order, with the tab you were
on: saved files are read again from disk (a missing one is skipped with a note), examples and unsaved circuits come
back from their kept text, still marked unsaved. When unsaved circuits come back, a note reads: "Reopened 2 unsaved
circuits from <time>. Save to keep them." With nothing to reopen the app starts with a blank sheet.
**File > Reopen the last session on start** turns this off for a blank start every time.

**Close several tabs.** Right-click a tab (or press the Menu key or Shift+F10 on it) for Close, Close other tabs, Close
tabs to the right and Close all tabs; an entry that would close nothing is greyed out. If some of those tabs have
unsaved changes, one question lists them with Save, Don't save and Cancel. **File > Close tabs without asking to save**
skips the question and drops the unsaved changes. Close all tabs leaves one blank sheet.

### Keyboard only and screen readers

What works today, and what does not (checked in the 0.9.0 app).

- **Works from the keyboard:** every menu item and every dialog. **Ctrl+K** opens the command palette, which runs any command by
  name. **Ctrl+F6** and **Ctrl+Shift+F6** move between the library, the canvas, the inspector and the dock. Dialogs name
  themselves, take focus when they open, keep Tab inside, close with **Esc** and give focus back to the canvas. Buttons, fields and
  menus carry text labels. Values in the Inspector and the calculators are ordinary text fields. Undo, Redo, Save, Open, Run and
  Simulate have keys, and **?** lists them all.
- **Needs the mouse:** drawing. Placing a part (a key picks it up, a click drops it), drawing a wire from pin to pin, moving
  parts and picking a wire for a probe are pointer actions. There is no way yet to build or edit a schematic by keyboard alone.
- **Not available to a screen reader:** the schematic, the scope and the analysis plots are drawn on canvases without a text
  alternative, so a screen reader hears nothing for them. The numbers are available as text in the Inspector's measurements
  table, the Diagnostics list, **File > Export SPICE netlist** (the circuit as text) and the reports.
- **Contrast and size:** every text colour is at least 4.5:1 (WCAG AA) in all five themes, and **Ctrl+=** and **Ctrl+-** zoom the schematic.
  To make all text and controls larger or smaller, use **View > Interface size…**, in the desktop app and the web app: a slider from 90 to 150 % in steps of 10, applied when you let go, with **Reset to 100 %**; the size is saved, and a window too small for it shows the largest size that fits until it is larger again. The schematic and the plots keep the zoom you set with the mouse wheel (Ctrl+= and Ctrl+- zoom the schematic, so the interface size has no key).

## 2. Drawing

Every part turns with **Space** (**Edit > Rotate**, **Shift+Space** turns back) and mirrors, grounds, test points, connectors and power and rail flags
included, alone or in a selection, and keeps its turn when copied.

- **Place a part**: press its key, move the mouse, click. The tool stays on: click again for another copy. While
  placing, the part's own key (or **Space**) rotates it, **Ctrl+E** mirrors it, and another part's key switches to that
  part (V, click, R gives a resistor). Picking another variant of the same part (Place > Transmission line > Coax after
  Microstrip, or **G** while placing an isolated ground) switches to it.
  **Esc** returns to the select tool.

  | Key | Part | Key | Part |
  |---|---|---|---|
  | R | resistor | Q / Shift+Q | NPN / PNP |
  | C | capacitor | M / Shift+M | N- / P-MOSFET |
  | L | inductor | J | JFET |
  | D / Shift+D | diode / LED | U | op-amp |
  | V | DC source | A / Alt+A | sine / pulse source |
  | I | current source | B | power block (LDO, buck, boost …) |
  | K / Shift+K | relay / latching relay | S | switch |
  | X | subcircuit / IC | G | ground |
  | Shift+F | fuse | Y / Shift+Y | crystal / oscillator module |
  | H / Shift+H | headers, connectors / test points | Alt+G / Alt+L | logic gates / 74xx packages |
  | Alt+T | transformers | Shift+O | optocouplers |
  | Z / Shift+Z | analog sensor / Hall sensor | Alt+M | DC motors |

- **From the library**: open a family, click a tile (or a model row), then click on the canvas, or drag the
  tile onto the canvas. An open family shows chips (All, Op-amps, Comparators, and so on) and each sub-group as an
  outlined block. The block has a header (name, key letter, how many symbols and models) and two zones: **Symbols**,
  the tiles you place, and **Models**, its top three vendor models with **Show all**. Every vendor model shows in
  exactly one sub-group: diodes split into rectifier and signal, regulators into LDO and DC/DC, logic chips by their
  74xx or 4000 function. Within a group, verified models come first, then the most common. **Show all** opens one group
  with its own search, maker and source pills and a count such as "39 of 6,280". **Switch** and **Relay** are one tile
  each, with a pill for every kind (toggle, push, SPDT, and SPST, SPDT, latching) that you click or drag. The **Generic IC**
  tile is a box whose pins and title you edit in the Inspector, with **Assign model** and **Move pins**. Some families
  load their many unsorted vendor models only when you open them, search or press **Show all**. Search with **/**: it finds parts, variants, vendor models and examples. A plain part number finds the vendor models listed under their vendor names: **1N5819** finds M_1N5819 and DI_1N5819HW, **TPS54331** finds TPS54331_TRANS, **2N3904** finds 2N3904_C, Q2N3904X and the others, and the models that run come first. A part with one model per output voltage (**LM1117**, **AMS1117**) lists them all for you to pick. The agent tools and `bspice models info|show|smoke` answer the same way, with the list and a message instead of a guess.
  ↑ ↓ and Enter place from the keyboard, and a value works too ("10k resistor", "100n cap"). The last
  placed parts are under **Recent**. A group marked *Behavioural*, *Pass-through* or *Placeholder* is modelled
  less exactly than the unmarked ones (its tooltip explains).
- **Wires**: drag from a pin, or press **W** and click points. A wire that ends on another wire makes a junction.
  Right-click ends a wire chain.
- **Labels**: **N** net label (same name = same net), **Shift+N** global label, **Shift+G** power flag,
  **G** ground. **N** and renaming a label ask for the name in a small box on the canvas (Enter to place, Esc to
  cancel).
- **Power flags as voltage sources**: a flag with a voltage is an ideal DC source from its net to the main ground. Place **Rail +5V**, **+3.3V**, **+12V**, **-12V** or **-5V** from the library (Sources, group
  *Power flags and rails*, found by searching "power", "rail", "5V", "VCC", "supply" or "voltage source"), or press **Shift+G**
  (**Place > Power flag**) for a plain flag, tick **Drives the net with a voltage** in the Inspector and give it a
  voltage (a slider like a DC source's). The name and the value are separate: the flag "VCC" can carry "+3.3V", "VEE" "-3.3V",
  "V12" "+12V". Typing "+5V" or "-3.3V" as the name fills the value too. Every flag of one name shares the one
  source. Two voltages on one name is an error naming both flags, and another source on the net is the usual
  parallel-source error. A flag without a voltage only names the net, as before. A +5V and a -5V flag in one circuit
  are two sources (the sign is part of the source's name, `PWR_P5V` and `PWR_N5V`), so a split supply drawn with flags
  runs. The flag's voltage slider has the accent colour of every other Inspector slider.
- **Paste, duplicate and place on the mouse**: **Ctrl+V** and **Paste here** in the canvas menu put the middle of the
  copied group on the grid point under the mouse. Ctrl+D with the pointer on the canvas does the same for the copy, unless
  the pointer is over the selection itself (then the copy steps 2 grid units down and right). The menu Paste and the menu
  Duplicate have no pointer, so Paste lands in the middle of the view and Duplicate steps down and right. A placed part
  hangs from the middle of its pins, in every turn and mirror, and the ghost shows the same spot. If the exact spot would
  put a copied pin, wire end or label on something that is already there (the copy would join nets by accident), the copy
  moves to the nearest free grid point instead.
- **Hand-drawn wires go where you draw them**: a wire drawn with the wire tool, by click and click or by a drag from a
  pin, is exactly the straight line or the L you chose. It no longer detours around other pins or ties its ends with net
  labels. It joins every pin, wire end and flag it touches, and a wire that crosses a pin or a wire end splits there.
  Drawing across a part shorts it, and the part then shows `W_PART_SHORTED`. A wire that joins two named nets into one
  gives the warning `W_NETS_JOINED` ("A wire you drew joined two named nets into one."). Dragging the end of an existing
  wire and moving parts still route around obstacles as before.
- **Fuses and breakers**: a fuse blows like a real one. Pick the family in the Inspector: very fast (FF), fast (F), slow
  (T) or a breaker. Each family has the minimum fusing current, melting I²t and a time constant of its own, so a 1 A fast
  fuse holds 1.5 A for an hour and a slow one lasts about 100 s at 2.1 times its rating, as the datasheet curves say.
  The rating label carries the speed ("1 A T"). Extra fields: **ibreak** (breaking capacity, a warning when the current at
  the blow is higher), **t_arc** (arcing time) and **vrated** (an AC rms rating, compared with the peak). When a fuse
  blows it pops: the symbol shows the broken element, sparks and a glow for 0.7 s, and the word BLOWN (TRIPPED for a
  breaker) stays under its value. It stays open until you click it, or press **Replace fuse** (**Reset breaker** for a
  breaker) at the top of its Inspector, or use the same item in its right-click menu. That is one undo step. A fuse that
  a Simulate run blew is marked on the schematic with a dashed outline and its time. A **PPTC** (resettable fuse) is
  not replaced by hand: it trips, shows TRIPPED, and resets by itself when the fault is gone and it has cooled. Its
  fields follow a datasheet (hold current, trip current, minimum and maximum resistance, trip time at a given current).
  The ngspice export writes fuses and PPTCs as resistors. The library has fuse parts to start from: Littelfuse 0217 (fast)
  and 0218 (time-lag), Bel 5HF, Schurter SA 5x20 (very fast) and the Bourns MF-R050 resettable fuse, each with its
  datasheet values and time-current points. The PPTC follows its datasheet curve at the fault current you enter in its
  trip time fields, and trips later than the typical curve far above that current.
- **Isolated grounds**: *Isolated ground* in the library (Sources) places a ground with a name (ISO1). Symbols with
  the same name are one ground domain, tied to the main ground only through its isolation (1 GΩ ∥ 10 pF, set in the
  inspector). Rename it in the inspector's **Ground name** to start another domain. Clear the name to make it the main
  ground. While placing a ground, **Tab** steps main ground, each isolated domain, a new one (ISO2, …). A ground's
  right-click menu starts a new domain or renames one everywhere. The probe tool reads a net on an isolated side
  against that side's own ground ("V OUT (ISO2)"). **Shift+click** reads it against the main ground. A wire or label
  that joins a domain to the main ground is warning `W_ISO_TIED`, with **Show the tie** and **Make it the main ground**
  in Diagnostics.
- **Graphics** (no electrical meaning): **T** text, **Shift+L** line, **Shift+R** rectangle, **Alt+C** circle. A text note
  is typed in place on the schematic, as it will look: Enter starts a new line, the bar above it sets size, bold and
  alignment, **Ctrl+Enter** or a click elsewhere places it, **Esc** cancels. Double-click a note to edit it the same way.
  Buses: **Shift+W** bus, **Shift+E** bus entry.
- **Edit**: select with a click or a drag box. Then Space rotates, Ctrl+E mirrors, Del deletes, Ctrl+D duplicates,
  and the arrow keys nudge (Shift = 5 grid). Ctrl+C / Ctrl+X / Ctrl+V, Ctrl+Z / Ctrl+Y.
- **Bypass a part** (from 0.9.0): leave a part out of the simulation without deleting it, for a quick check with and
  without it (the snubber, the extra filter capacitor, the optional pull-up). Select one part or several, then
  **Ctrl+Shift+D** (**Edit > Bypass part**), the part's right-click menu (**Bypass (open)**, **Bypass (short)**) or the
  Inspector's **Simulation** row: **In circuit**, **Bypassed: open**, **Bypassed: short**. *Open* is the part not
  fitted: the circuit is exactly the one with the part deleted, so a net only it held floats, and the diagnostic says
  why ("R5 is bypassed (open), so net X floats"). *Short* is a wire between its two pins, offered for two-pin parts
  only (a resistor, capacitor, inductor, diode, fuse, source). The part stays in the drawing, faint and hatched with
  an OPEN or SHORT tag (also in exported images), a shorted one with a line across it. Its value line ends in
  "bypassed". It draws no power, gets no rating warnings and is not in the energy ledger. The Inspector, the
  Measurements table, the hover card and its current probes say "bypassed" instead of a number. Simulate, the SPICE
  export (a comment in place of the part), the report, tolerance runs and `bspice verify` leave it out the same way. A
  parameter step of a bypassed part is refused (every run would be the same). **Ctrl+Shift+D** again, or **Put back in
  the circuit**, ends it. Each change is one undo step. The file keeps it as `"bypass": "open"` or `"short"` on the part. Older versions open the file and simulate the part as usual.
- **Edit a value**: double-click the value label ("4k7", "10u"), or type into the inspector. A value written as text in
  a file (an agent's edit or a hand-written circuit: `"r": "4k7"`) is read the way the simulation reads it, the SPICE
  way: `M` and `m` are milli, `meg` is mega, `2.2 k` reads as 2.2, and `10n` as 10 nF. In the value of a resistor,
  capacitor or inductor the scale letter may also be the decimal point, as on ngspice's R, C and L lines: `4k7` is 4.7 k,
  `2R2` is 2.2, `4n7` is 4.7 n. In any other parameter `4k7` reads as 4 k, as ngspice reads it there. A value typed into the
  inspector or on a label is different in one way: there `M` is mega (`1M` typed is 1 MΩ, `"1M"` in a file is 1 mΩ). The schematic label,
  the inspector and Measurements show the value that is simulated. Text that is not a number is shown as written. An
  edit through the agent or the command line stores a numeric parameter as a number (`10n` is saved as `1e-8`), and
  refuses text that is no number with a message that says how to write it.
- **Generic MOSFETs and IGBTs**: a new generic MOSFET or IGBT is placed with the gate capacitances of a real part of its
  class, so a gate shows a Miller plateau and has a gate charge to drive. A quiet line under the model in the inspector
  says which class they are typical of. On an N-channel MOSFET it ends in **Set from rating**, a menu of five real parts
  (30 V 5 A, 60 V 30 A, 100 V 50 A, 650 V SiC 30 A, 100 V GaN 30 A) that fills the whole model as one undo step.
  Package inductance is not in the part: draw it as inductors, or assign a vendor model.
- **Flip-flops, latches and displays**: besides the D flip-flop, the digital family has JK and T flip-flops, a gated D
  latch and a NOR SR latch (the Sequential logic tiles), and a four-digit multiplexed 7-segment display (`seg7x4`) whose
  digit commons light one digit at a time.
- **Move pins**: select one part, then **Edit > Move pins…** (or the **Move pins…** button in the Inspector) opens its symbol
  in the symbol editor. Drag the pins to new grid points and save. An op-amp's + and − marks move with their pins.
  **Edit > Use built-in symbol** goes back.
- **Live edits keep the state**: change a capacitor's value, an inductor's value, or a diode's capacitance while the
  circuit runs, and the capacitor keeps its voltage and the inductor keeps its current. Before 0.7.0 the node voltage
  jumped to a different value the moment the capacitance changed. Simulate always starts from the start of the run and
  is not affected.
- **Sliders**: every numeric parameter in the inspector (DC voltage, current, pot position, R, C, ...) has a slider
  that changes it live while the simulation runs. Set its **Min** and **Max** (negative is fine, e.g. −12 V to
  +12 V) and tick **Log** for equal steps per decade (both ends on the same side of zero). The range belongs to that
  part until you delete it: it stays when the slider moves, when you select the part again, through Undo and Redo, in
  the saved file and in a copy of the part, and a new part starts with the default range. Setting it is not an undo
  step. One drag is one undo step. Square and pulse sources show sliders for frequency, duty cycle, rise and
  fall time, and sine sources for frequency, phase and DC offset.
- **Duty cycle** (from 1.0.0): the pulse source has a **Duty cycle** field and slider under **Pulse width**. The duty is
  the high time at the 50 % level over the period, (width + (rise + fall) / 2) / period, the same rule as the square
  source, the duty measurement and the scope's Duty column. Typing a duty sets the width, and the period and edges stay.
  A duty the edges leave no room for is refused with the limit ("must be at most 98%"). The labels of pulse and square
  sources and of a function generator on a square read like `0 V–5 V · 1 kHz · 27 %`, and so does the Measurements value
  column. Gate drivers, PWM and LED controllers, H-bridges and the UC384x show the duty and period they switch at:
  printed over the output pin on the schematic, and in the Inspector's Live values as **Duty cycle GATE 43.5 %** and
  **Period GATE 10 µs** (signals `@U1[GATE_duty]` and `@U1[GATE_period]`).
  While the circuit runs, a dragged slider (and a number scrubbed by its label) moves the value smoothly in run time,
  from where it is to the newest value over the time between two mouse events, instead of one jump per screen frame. The
  value ends exactly where you stopped, a typed value or an arrow-key step still applies at once, and the tolerance band
  follows the same ramp.
- **Curves from a datasheet**: some values are a curve rather than one number: a capacitor's capacitance against DC
  bias, an inductor's inductance against current, a battery's open-circuit voltage against charge, an LED's I-V curve,
  a comparator's delay against overdrive, a reference's voltage against temperature and a converter's INL. The curve
  editor shows the points as a table with a preview plot. Type into a cell (SI prefixes and units work, Tab and Enter
  move on), use **+** and **×** to insert or delete a point, or paste two columns copied from a spreadsheet or a
  datasheet table into any cell. **Edit as text** takes the whole table as lines. **Clear** removes the curve and the
  part goes back to its plain value. Every change is one undo step. Curves of the main parameters are in the
  Inspector, the others under **All N parameters**.
- **Datasheet parameters by part family** (all optional, a part that sets none behaves as before): *Resistors, capacitors
  and inductors*: temperature coefficients (tc1, tc2, temp, tnom), voltage coefficient, parasitic L and C, capacitor
  leakage and DC-bias curve, inductor self-resonance and saturation curve. *Sources*: SIN damping, series resistance of a
  voltage source, parallel resistance of a current source. *Diodes and LEDs*, *BJTs*, *MOSFETs*, *JFETs* and *IGBTs*:
  the full SPICE parameter lists with temperature and noise parameters, gate and tail charges, and the forward curve of
  an LED. *Op-amps, comparators, references and regulators*: offset drift, bias current, CMRR and PSRR, rail headroom,
  delay against overdrive, soft start, foldback and the output-capacitor loop of a regulator. *Logic and timers*:
  propagation delays, input thresholds with hysteresis, output levels, the 555's divider and thresholds. Each field
  shows its unit and engine default under it. [DEVICES.md](DEVICES.md) lists every key with its unit and default.
- **Junction self-heating**: give a diode, LED, BJT, MOSFET, JFET, IGBT, regulator, op-amp or reference a thermal
  resistance (`rth_ja`, or `rth_jc` plus `rth_ca`, in K/W) under **Self-heating** in the Inspector, and the part heats
  with its own power. The operating point and a transient without `cth` find the temperature where the part's heat and its
  temperature agree. With a thermal capacitance `cth` (J/K) the temperature follows the power with that time constant.
  `tamb` is the ambient. The Inspector shows the live **Junction temperature**. A part without a thermal resistance is not
  changed at all. The ngspice export writes the thermal network for MOSFETs that use the VDMOS model only.
- **POLY sources**: a voltage-controlled or current-controlled source (E, G, H, F) can take a `poly` list of
  coefficients, as in a SPICE POLY source. One control uses the usual four pins. Two to four controls use the variants
  *poly2* to *poly4*, with the control pairs down the left edge of the symbol and the terms in ngspice order. The export
  writes `POLY(n)` lines, and the results match ngspice.
- **AC magnitude and phase of a source**: every independent source has `ac_mag` (1) and `ac_phase` (0 degrees), the
  drive when that source is the one an AC analysis sweeps. Noise, Loop gain and Pole-zero ignore them on purpose, as
  ngspice does, because their results are per unit of the source.
- **VDMOS curves**: a power MOSFET, GaN or SiC part can take Rds(on) against temperature and gate charge as curves in the
  curve editor. The model fits its own parameters (the temperature coefficients and the capacitances) to the points.
- **Datasheet values that act** (from 0.8.0, each checked against ngspice, a closed form or the datasheet): a ceramic
  capacitor's `dc_bias` and `vrated` lower its capacitance with the DC voltage on it, a trimmer is `cmin + pos (cmax -
  cmin)`, an inductor with `isat` saturates as `l / (1 + (i / isat)²)`, a CD4000 chip with supply pins takes its delay,
  edge and output resistance from its supply, a 74LS output's high level is the datasheet's Vcc - 1.5 V, an
  instrumentation or difference amplifier adds its offset, an OTA's output resistance follows 1 / Iabc, an LDR is
  `min(r_dark, r10 (lux / 10)^-gamma)`, CAN and RS-485 drivers give 2 V into their standard loads, a typed Rds(on) on a
  power MOSFET counts, an off IGBT shows its Cres, and an IGBT's Vce(sat) helper includes the channel drop. A power
  block placed or imported with a variant and no kind (a buck) runs and shows the fields of that variant. A fresh state
  machine with no states sits in one idle state with its outputs low. A dead-time generator starts with outB set by the
  operating point and puts its edges at the input crossing. Self-heating with a thermal capacitance heats at every step,
  however small the step. No fuse opens at the operating point: an overloaded fuse blows in the transient.
- **Relay timing as on the datasheet**: a relay's **Operate time** `t_op` and **Release time** `t_rel` mean what a
  relay datasheet means. A step to the rated coil voltage closes the NO contact `t_op` later, the rise of the coil
  current to pick-up included, and removing the coil power closes the NC contact `t_rel` later (a relay with NO
  contacts only opens them then). A lower coil voltage, a hot coil or a flyback diode across the coil makes the relay
  slower, as on the bench. A latching relay's set and reset times work the same way. See
  [DEVICES_EXT.md](DEVICES_EXT.md) for the parameters.
- **Inspector groups, reset and nudging**: a part with four or more fields gets headings. A source has **Levels**,
  **Timing** and **Edges**, each with a short summary such as "0 V to 5 V" or "82 kHz, 81.9 % duty". Op-amps, regulators,
  the PWM generator, controllers and transformers have groups of their own. A resistor or a DC source looks as before.
  A value that differs from the part's default has a reset button beside its label. One reset is one undo step, and it
  covers every selected part. A part with a vendor model has none, because its values belong to the model. In a number
  field, **Up** and **Down** move the value to the next step (81.9 % becomes 82 %), **Shift** moves ten steps and
  **Ctrl** a tenth of a step. A value stays inside the field's limits and never crosses zero. A line under the field
  shows the keys and the default.
- **Right-click a part**: Edit value…, Assign model…, Quick model… (not for resistors and capacitors), Copy, Duplicate,
  Rotate, Mirror, Delete, Bypass (open), Bypass (short) (two-pin parts) or Put back in the circuit, Add probe (or
  Remove probe), Create module from selection, Properties. On a pin of a part
  with three or more pins it adds **Probe this pin's current** (the current into that pin, `I Q1 B`). On a point the pin
  shares with another part (the base resistor's end), that part's menu offers **Probe the current into Q1 B**. Right-click a wire
  for Add probe, Add to logic analyzer…, Rename net… / Add net label…, Highlight net and Select connected.
- **View**: wheel zooms at the cursor. Middle or right drag pans, and so does a two-finger scroll. **F** fits.
  The **Overview** button opens a minimap.
- **Mouse wheel on numbers**: hold the pointer over a number field or slider (the Timebase too) and turn the wheel.
  - **Wheel**: one step, 10, 20, 50, 100 (10 ms/s to 20 ms/s).
  - **Shift + wheel**: a fine step in the second digit (10 to 11).
  - **Alt + wheel**: ×10 or ÷10 (10 to 100).
  - **Alt + wheel over a part** steps its value through standard values: E12, or E24 when its tolerance is 5 % and E96
    when it is 1 % or better (resistors, capacitors, inductors; other parts step 1, 2, 5). A small tile above the part
    shows the new value and its series. One **Ctrl+Z** undoes the whole turn. Plain wheel on the schematic still zooms.
- **Hierarchy**: select parts, then **Ctrl+G** makes a sheet. Double-click a sheet to open it in a tab. **Alt+P** places
  a sheet port.

## 3. Live simulation

The circuit runs as you draw. **Ctrl+R** runs or pauses (the status bar says *running* or *paused*. Space rotates the selection, and when a button has the focus, Space presses that button instead), **.** steps one
timestep, and **Ctrl+Shift+Backspace** resets to t = 0. **1 / 2 / 3 / 4** set the Timebase to 1 ms/s, 10 ms/s,
100 ms/s or 1 s/s (real time). Edits take effect immediately, with no restart. Parameter edits keep the circuit's
state. A new circuit starts at rest (every node at 0 V, capacitors empty), so an RC visibly charges. **Simulate >
Start at rest (power-on)** switches a circuit between that and starting at its operating point (examples and older
files start at the operating point). Each document tab keeps its own live state: back on a tab, it continues where it
stopped.

**An empty schematic has nothing to run** (from 1.0.0). With no part on the sheet, **Run**, **Simulate**, F5, Ctrl+R,
the Analysis view's Run buttons and the Simulate and Analysis menus are off, and a key or the palette says why: "The
schematic is empty. Place a part first, then run it." The first part you place turns them on and the live view starts.
An agent's run on an empty circuit gets the same answer instead of a missing-ground error.

- **Speed**: the toolbar **Timebase** sets simulated time per real second, 1 ps/s to 10 s/s. The slider spans 1 to
  1000 of the unit picked next to it (ps, ns, µs, ms, s), and a drag past either end rolls on into the next or the
  previous unit (1000 ns, then 1.1 µs). Type a number in that unit, or a value with a unit
  ("500 ps", "2u") to switch. At ns / ps timebases the live engine's step shrinks to match. The **Current** slider only changes how fast the current dots move (0.01× to 100×, `[` / `]`). **Fit**
  tunes it to the selected part's current, so a quiet branch becomes visible.
- **Live equals Simulate** (from 0.9.0): set the live timebase to Simulate's step and the live view gives the same
  numbers, to the last digit, on every step up to and including the stop time (the stop is the live run's last
  breakpoint, as in Simulate). Checked on all 1,000 examples.
- **Heavy circuits** (100 parts or more) run the live view on the native engine in the desktop app, about 1.4x as
  fast as WebAssembly on a 578-part board, with the same frames bit for bit. The status bar then says
  `Live MNA · native`. Smaller circuits, the browser viewer and a board with the tolerance band on stay on
  WebAssembly.
- **Energy view** follows the scope: with the run paused, move the scope's playhead back through the history and the
  energy figures and colours show that moment. Clear the playhead to go back to live.
- **Tolerance band** (**View > Tolerance band**, or the scope menu under Display, off by default): each scope
  trace gets a shaded band, the range it takes with the parts at the ends of their tolerance (`p.tol`, resistors 1 %,
  capacitors 10 %, inductors 20 % by default). Extra live engines, one per corner and each in its own worker, follow
  every edit and the timebase, and never run ahead of the trace. Every corner runs when they fit (up to 8, or 16 with
  **every corner**), otherwise the two extremes, and the label in the scope says which ("Band 4 of 4 corners"). The
  corners are the same as `bspice app tolerance --mode worst` picks, and the trace itself is unchanged. The band stays off,
  with its reason shown, with Balanced or Fast quality, while the MCU debugger is used, or when the machine has too
  few free workers or memory.
- **Drawing**: the schematic is drawn again only when something on it changes (a value, the view, an edit), and
  the current dots and wire colours draw on the graphics card where it can, with the processor as the fallback.
- **Live look** (**View > Live look**): **New** or **Classic**. New is the default (from 0.4.1 also on a copy that
  was updated), and the look you pick here is kept. In **New**, wire colour is one absolute scale, so the same
  voltage always has the same colour and a lighter wire always means a smaller voltage. Positive goes from pale yellow
  at 1 mV through lime to green at 48 V, then to blue at 100 V and deeper to 1 kV, so anything past the 50 V safety mark
  stands out. Negative goes from pale rose to red at -48 V, then crimson and purple at -100 V. Current dots show the
  amount by size and brightness: a small faint dot at 1 µA up to a long bright dash at 20 A, always 28 pixels apart.
  Speed stays nearly even up to about 1 A and only gets clearly faster for large currents, and a dot never jumps so far
  in one frame that it seems to run backwards. **Classic** is the look of 0.3.x: colours stretched to the circuit's
  voltage range, with **Ctrl+Shift+K** for orange and blue, and yellow dots of one size. That key works in Classic only.
- **LEDs** glow from 0.5 mA: a solid lit body with a pale core, and a wide soft halo that reaches its full size at the
  LED's rated current.
- **Voltage legend** (New look): a slim bar in the bottom-right corner of the schematic shows the colour scale, +1 kV at
  the top, 0 V grey in the middle and -1 kV at the bottom, log in decades and labelled at 1 mV, 1 V, 48 V, 100 V and
  1 kV and their negatives. The wire, pin or net label under the pointer is marked on it with its value. It moves
  left of the sheet overview when that is open, never takes a click, and **View > Voltage legend** hides it (kept for
  next time). Classic has no legend.
- **Hover readouts**: hold the pointer over a wire, net label, power flag or pin for a small card with the live voltage
  there. Over a pin it also gives the current into that pin and the part's power, over a part its V, I and P. The
  values are the ones the Inspector shows, updated at its rate (**Update** in Measurements) while the circuit runs, and
  paused they are the paused moment (or the moment under the scope's playhead). The card never takes a click and is off
  while you drag, draw a wire or place a part.
- **Live quality** (the menu after the timebase unit): what the live view may give up to keep the timebase. Simulate
  (F5) never changes with it.
  - **Exact** (the default, every session): the circuit as drawn, at its own step. When this computer cannot run it at
    the timebase, the view runs slower: the toolbar says *0.16× speed* in amber (hover it for the circuit time per second), and a banner over the schematic
    says why, with **Balanced** and **Fast** buttons (*0.21× speed · Exact*). A circuit with fast sources or a short `sim.dt` can be far
    slower than the timebase: a 6 MHz sine needs 20 steps a cycle.
  - **Balanced**: keeps the timebase by raising the live step above the circuit's own (at most a 200th of the
    timebase). Edges, ringing and MHz ripple are drawn coarser.
  - **Fast**: as Balanced, and every sine source faster than 1000 / timebase (1 MHz at 1 ms/s, 1 kHz at 1 s/s) is held
    at its average. Each one is named in the banner, tagged *Averaged in live view* on the schematic and listed in
    Diagnostics.
  - While Balanced or Fast changes anything, the banner says **Reduced accuracy**, what is changed, and offers
    **Back to Exact**. Switching circuits whose edges set the step (PWM) can still run slower than the timebase in Fast. The banner then names the slower step too.
  - The texts are short (from 1.1.0) and the longer explanation is in the tooltip. The toolbar reads *0.21× speed*. A banner reads *0.24× speed · Balanced: step 40 ns, set by switching edges* when the circuit's own edges hold the step, or *Reduced accuracy · Balanced: step 50 µs (circuit 200 ns)* when Balanced raised the step. The status bar's **Step** is the mean step really taken with the allowed maximum beside it, for example *39.7 ns (max 50 µs)*.
- **Probes**: **P** then click a net (voltage) or a part (current), or select a part, then **Add to scope**. On a part with
  three or more pins, a click on a pin's lead (next to the pin, not on its end) probes the current into that pin. Probes
  appear in the Scope tab with their colour and live value.
- **Physical quantities** (1.0.0): motors, fans, steppers, servos, solenoids, relays, thermistors, speakers and the other
  behavioural parts report what they physically do: a motor's speed in rpm, its shaft angle, torque and back-EMF, a
  relay's armature and contact state, a thermistor's temperature. Right-click the part, choose **Probe a physical quantity…**
  and pick one, or select the part and click a row of its **Live values** in the Inspector. The probe sits on the part
  with its live value outside the symbol ("rpm M1  2431 rpm"), goes to the scope like any probe, is a trace of Simulate
  in its own unit (a pane of its own on the plot) and works in **Measurements** ("max of rpm M1", the rise time of the
  speed). In **All signals** they are the **Q** signals, named `@M1[rpm]`. The file keeps the probe.
- **Pinned live values** (1.2.0): press **O** with the mouse over a part (or with parts selected), or right-click the part
  and choose **Pin live values**, and its Live values open as a card on the schematic, tied to the part by a thin line.
  Drag the card's title row to put it anywhere: it keeps its place next to the part, so moving the part moves the card,
  and pan and zoom keep it where you put it. The chevron folds it to one line (V, I and P), the cross or **O** again
  unpins it. The cards are saved with the circuit; **Export image** draws them only with **Pinned live values** on.
- **Probe names and colours**: a probe has a name of its own. Type it in the **Name** field of the Inspector, double-click
  the probe's tag on the schematic, double-click its chip in the scope or Analysis legend, or use **Name…** in the
  probe's right-click menu. Clear the field to go back to the automatic name ("V OUT"). A pair of voltage and current
  probes sharing one tag reads "V name" and "I name". The name shows everywhere the probe does: schematic tag, scope
  legend, statistics table, hover card, CSV headers, the Logic channels, every Analysis (transient, AC gain and phase,
  DC, parameter step, FFT, tolerance, All signals), kept references, exports, the report, and in measurements, where the
  name works as a signal. Two probes with the same name get a warning in the Inspector. Every probe keeps one colour
  that is stored with it: removing another probe never recolours it, and each analysis draws the probe's traces in that
  colour (a parameter step draws later values as a shade toward the background). Pick the colour from the swatches in a
  scope trace's right-click menu. To put a dragged tag back beside its probe, use **Tag back beside the probe** in the
  probe's menu. In **All signals**, an engine signal that a probe reads shows under the probe's name and colour, and other
  names read in the scope's words (`V(PWM)` as "V PWM", `I(R1)` as "I R1").
- **Probe suggestions**: in a circuit that has no probes, the first scope offers up to four key nets as chips with live
  values: an output or labelled net, the switching node, an inductor current and the input rail. Hold the pointer over a
  chip to light its net on the schematic, click it to add that probe, or press **Add these N** to add them all in one undo
  step. It shows once per circuit. **Not now**, using a suggestion or adding probes any other way hides it for good, and
  **View > Suggest probes** turns it off. A scope with probes is unchanged.
- **Several panes**: there is one way to make a pane. Drag a trace chip, and a strip, **Drop here for a new pane**,
  shows under the last pane while you drag; drop the trace on it and it gets a pane of its own below, on the same
  time axis. The strip is there only during the drag and takes no room from the panes. *Move to a new pane* in a
  chip's right-click menu does the same without a drag, and the Analysis and Split views make panes the same way.
  Click a pane to make it the target (its name turns orange): new probes and *Add to scope* go there. Drag a trace
  chip onto another pane to move it, click a chip to hide it, and use the probe icon on a pane's header to add a probe
  straight to it. The **x** on a pane's header removes it, and its traces join the pane above. The pane a probe lives
  in is saved with the circuit.
- **One probe, voltage, current or both**: select a probe (or right-click it) and pick *Measures*: *Voltage*,
  *Current* or *Both*. Current is offered on a pin of a two-pin part, and on a wire with exactly two part pins on it.
  It is the current into the part's first pin, as before. On a net where several pins meet there is no single current
  path, so only voltage is offered and the Inspector says why. *Tag* chooses what the tag on the canvas reads: the name,
  the voltage, the current or both, for example `OUT  4.98 V  1.21 A`. A probe set to both puts one trace of each on the
  scope, volts on the left axis and amps on the right, and *Scope* chooses to draw the voltage, the current or both.
  The Analysis view plots the same quantities. A probe set to both is saved as two ordinary probes (a voltage probe and
  a current probe sharing a `pair`), so older builds and older files work as before. In the MCP tools the probe op takes
  `quantity: "v" | "i" | "vi"` and `get_circuit` lists each probe's quantity.
- **Reading values**: hover over any waveform to see the value of every trace at that instant. Right-click a
  scope for its menu: show/hide/move/remove traces, FFT, scale (auto, max hold, fixed), time ×2 / ÷2, trigger on
  a rising or falling edge, stacked traces, stats (max, min, average, RMS, peak-to-peak, frequency, duty),
  cursors, hold, **Readout digits** and CSV export. Each scope's header has the **− Digits Auto +** control beside its
  trace values (see *Readout digits* in section 4: one setting for the scopes and the Analysis).
- **Energy view** (**Alt+E**, the lightning bolt in the toolbar, View > Energy view): shows where the power of the running circuit
  comes from and where it goes. It is off when the app starts and replaces the current dots while it is on.
  - *Flow bands*: a band lies on every wire that carries power. Its width grows with the power on a log scale (the
    thinnest band is a thousandth of the widest) and its dashes move from the end the power comes from to the end it
    goes to. The power on a wire is its voltage to ground times its current. With reduced motion set, an arrowhead
    replaces the moving dashes.
  - *Parts*: a part that gives power has an orange outline and says "gives 5.8 W". A part that takes power says "takes". Parts
    that turn power into heat get an orange wash that deepens with the loss. A capacitor or inductor shows a level
    that rises with the energy it holds (½CV² or ½LI²) against its own largest value of the last 30 seconds, and says
    "holds 26 µJ".
  - *Ledger*: the panel lists **Input** (net power of the sources and the power flags with a voltage), **Output** (the loads),
    **Losses** (including the ESR of capacitors and the DCR of inductors), **Stored change** (the rate at which
    capacitors, inductors and transformers gain energy), **Efficiency** and **Energy held**. **Residual** is input minus
    output, losses and stored change. It is zero when every pin current is accounted for, and the panel says
    *Does not balance* in red when it is not. Click a row to select the part. The *Check* line differentiates the
    stored energy from frame to frame and compares it with the power into the capacitors and inductors. The panel stands in
    a corner where it covers no part, label or note. When the circuit leaves no room for all of it, it opens folded to
    its header, which shows the input power and the efficiency. The plus button unfolds it.
  - *Switching loss*: this row appears when a part runs as a loss model (see [Losses from the datasheet](#losses-from-the-datasheet)).
    The ideal circuit does not deliver this power, so it stands beside the balance. The part's heat and the efficiency
    include it.
  - *Not measurable*: a switching circuit has edges faster than the engine's steps, and the moving average then cannot
    split the loss between the parts. The ledger tests for this (the stored energy must change at the rate the power
    into it says, nothing that only heats may give power, the output may not exceed the input). When a test fails, the
    panel says *Not measurable at this timebase* with the reason and gives no losses or efficiency. A slower timebase or
    **Instant** still works. The flyback example is such a case.
  - *Which part is the load*: LEDs, lamps, motors, speakers and buzzers are loads, and so is a resistor named RL, RLOAD or LOAD
    (or whose label says load). The **Load** button on a resistor's row changes that for the session. A part parameter
    `load` set to true or false is saved with the circuit. Without a load there is no efficiency.
  - *Average or Instant*: **Average** is a moving average over about half a second of wall time (the same stretch of
    simulated time as at the timebase in force), weighted by the time between the engine's stored frames, so a
    switching circuit reads steadily. **Instant** shows each frame as it is, ripple included. At a slow timebase the
    average spans only a few switching cycles, so a small ripple is still visible in it. The text of a part sits where
    no part, label or note is, with a thin line back to the part when it has to stand some way off.
  - *Limits*: the power on a wire is relative to ground. Transformers and chokes show the power they take as stored
    change, because their stored energy is not modelled. In a circuit with module boxes the ledger covers the sheet on
    screen and counts each box by the power at its pins. With Energy off the canvas costs what it did before.
- **Layout**: drag any pane edge to resize it (double-click an edge to reset). View > Reset pane sizes.
- **Fit Y**: with the run paused and the time axis zoomed in, the vertical axis fits the voltages and currents in view, as the Analysis plot does. The **Fit Y** button in the dock header and *Scale > Fit Y to the zoomed view when paused* in the scope menu turn it off, which keeps the axis of the whole record. The choice is remembered. While running the scale works as before.
- **FFT (Alt+3)**: the live spectrum of the trace chosen in the scope menu. The bar over the plot sets the
  window (Hann, Hamming, Blackman, Blackman-Harris, flat top, rectangular), the averaging (linear, exponential or max
  hold, with a count), the level unit (dBV, dBm into a load you type, V rms, V peak) and a log or linear frequency axis.
  Levels are RMS values, so a 1 V peak sine reads -3.01 dBV in every window. **Peaks** marks the strongest tones with
  frequency and level, **Harmonics** tags the fundamental and its harmonics, and **Distortion** shows THD, THD+N, SNR,
  SINAD, SFDR and ENOB of the strongest tone, which is found automatically. **Harmonics shown** sets the last
  harmonic counted in THD (3 to 9) and **THD+N band** the top of the THD+N noise (20 kHz, 100 kHz or the whole
  spectrum). With Distortion on, a column beside the plot shows THD and THD+N, a trend of the THD over the last
  seconds and the level of each harmonic in dBc. The line under the plot gives the record
  length, sample rate, bin spacing and the resolution bandwidth. Keys with the plot focused: **W** window, **A**
  averaging, **U** unit, **L** log or linear axis, **P** peaks, **H** harmonics, **D** distortion, **R** restart the
  averaging, **Space** freeze. The choices are remembered. The Analysis view's FFT (Shift+F8) still reads peak
  amplitude in its dBV.
- **Diagnostics**: when the engine cannot go on it stops with a red *Halted* button on the canvas. **Alt+6** lists
  every problem with its code, a sentence naming the part and net, and the fix. Click a row to highlight the parts.
  The canvas marks problems with a short tag in words ("Floating net", "ISO1 tied to GND"). Frequent problems have
  one-click fixes in the row: *Add ground*, *Add 1 GΩ to ground*, *Add pull-down*, *Wire it*, *Delete*, *Show the tie*. A pin left open
  while you draw is counted only once the edits pause. An input nothing sets (`W_FLOATING_INPUT`: a logic input, a
  transistor gate, an amplifier, enable or MCU input with no path to ground, a source or a driving output) shows an
  amber line in its part label, such as *in2 floating* or *Gate floating*. The counts are red when there is an error and amber for
  warnings only. Examples: `E_NO_GROUND`, `E_FLOATING_NET`, `E_VSRC_LOOP`, `E_NEWTON`, `W_ISO_TIED`.
  The tab groups the rows by severity or by part (**Group**), hides errors or warnings with the two chips, and
  filters by code, part or text. Each row gives a one-line reason for its code and a **Guide** link. Long lists draw
  100 rows at a time per group with a *Show more* button. Clicking a row selects the first part and frames it on the
  canvas.
- **Convergence doctor**: when a run stops because the solver did not converge (`E_NEWTON`, `E_SINGULAR` or
  `E_TIMESTEP`), the engine tries again by itself and stops at the first setting that works. In order: a slower, finer
  DC solve with more Newton iterations (gmin stepping, source stepping and pseudo-transient continuation with
  finer increments), a larger gmin (1 nS, then 100 nS), Gear integration, a maximum step ten times smaller, and the
  last two together with gmin, then an operating point found by a short transient from rest, and last a DC solve that
  goes on after a singular matrix. For an operating point only the first three and the last two apply. The result is the run that worked,
  and a `W_CONVERGENCE_AIDS` row says in plain words which setting worked, names the part at fault where it can, and
  gives a one-sentence fix (a switch that flips in no voltage range, a source edge of zero time, an ideal source on a
  gate). When the setting can be saved, the row has a **Fix convergence** button: it writes the method, the maximum
  step or gmin into the simulate setup as one undo step (Ctrl+Z). A run that converges the first time is never
  touched and takes the same steps as before. In the live view the same ladder runs on a step that fails, and the
  settings it found stay on until you reset. For vendor models Simulate has its own retry with ngspice's aids,
  reported with the same code. An agent reads the row with `get_diags`: it carries `apply`, for example
  `{"method": "gear", "maxStep": 2e-7}`, which can be written to `sim.simulate` with a `set` operation. The setup field
  `gmin` in `sim.simulate` is read by the engine (default 1 pS).
- **Rating and stress warnings**: these stand on their own, with no need to open the inspector. A part that carries a
  rating (package and rating fields in the inspector, notes on the part) and runs over it gets a warning, a red pulse
  on the canvas and a row: `W_OVER_POWER` (resistor, potentiometer or zener power), `W_OVER_VOLTAGE` (a capacitor's
  working voltage, a polarised capacitor driven backwards, a diode's reverse voltage, a transistor's maximum
  voltage), `W_OVER_CURRENT` (an inductor's rated current, a diode's forward current, a transistor's maximum
  current) and the power of a transistor against its maximum. `W_DIODE_ACROSS_SOURCE` needs no rating: a diode or LED
  with both pins on the two pins of a DC source, carrying more than 5 A (1 A for an LED), has nothing to limit its
  current. `W_LEAKAGE_NODE` says a net (or a group of nets) has under 100 pS of conductance to every other node at the
  operating point, for example a hold capacitor behind an off MOSFET or the middle of two back-to-back zeners: only
  leakage sets its voltage, so the value is not a result and another simulator may give another one. The fix is to add the
  real leakage, such as 1 GΩ from the net to ground or the supply, if the value matters. A part with no rating is never warned about. In a transient the power is the average over 1 % of the run, so
  a spike shorter than that does not count, and voltage and current are peaks. The live view shows a warning for 2.5 s
  after the last frame that went over, so a pulsed load does not flicker. Operating points, transients and
  `get_diags` report the same codes. The notes are not read by the simulation.
- **The live view and Simulate agree.** The live engine is the Simulate engine: its first step is exactly Simulate's,
  a value you set while it runs (typed or picked, not dragged) starts its step again from first order as a fresh run
  would, and a frequency or period you change while it runs becomes that source's step limit at once. A parameter that
  rebuilds the part, such as a capacitor's ESR, keeps the step the timebase and Live quality set. A relay keeps its
  contacts as they were through an edit. The live view uses the Simulation setup's integration method, as
  Simulate does. Its gmin is always 1 pS: when the setup asks for another, the live view shows a `W_LIVE_SETUP` note.
- **Vendor chips in the live view.** A vendor subcircuit runs in Simulate (ngspice). In the live view it runs on its
  fitted stand-in where it has one: the four UC3843 examples (boost, SEPIC, mains flyback, boost PFC) run live on the
  `uc384x` controller with fitted TL431 and opto parts, checked against the vendor models in Simulate (Simulate keeps
  running the vendor models). A vendor part with no stand-in, such as TI's averaged PWM models, has its pins open in
  the live view, and its message says that it is accurate-only and that Simulate runs it in ngspice.
- **The JavaScript fallback.** When the WASM engine cannot load, the live view runs on a JavaScript engine and the
  status bar says `· JS`. From 0.8.0 it runs every part type the main engine has (microcontrollers and their programs,
  ctrl scripts, logic packages, motors, converters and the rest) on the same device equations, solves the operating
  point when the circuit loads, finds switching edges and breakpoints, and sizes its steps by the truncation error, as
  the main engine does. It is slower than WASM. A part the engine cannot simulate is left out of the live run (no
  physics, zero current), a `W_SYMBOL_ONLY` warning names it, and the rest of the circuit keeps running.

## 4. Simulate and analyses

**Simulate (F5)** runs an accurate transient for *Simulate for* with *max step* from the toolbar and shows it in
the Analysis view. An empty *max step* means **Auto**. In the desktop app it runs natively, and in ngspice when the circuit has vendor subcircuit
models. In the browser it runs the WASM engine. Logic parts (gates, flip-flops, latches and counters) are part of those
ngspice runs too, and a gate or flip-flop output switches at the moment its input crosses the threshold, not up to a step later.
A transient starts exactly at the operating point, including circuits with JFETs, capacitors and inductors.

| Analysis | Key | Notes |
|---|---|---|
| Transient | Shift+F5 | stop time, max step (empty or `auto` for Auto) |
| AC sweep | F7 | source, start / stop frequency, points per decade. The Bode view shows −3 dB points and gain / phase crossovers |
| DC sweep | F8 | source, start, stop, step |
| Operating point | F9 | table of node voltages and currents. **Show on schematic** writes them on the circuit |
| Parameter step | Shift+F7 | repeats another analysis (transient, AC sweep, DC sweep or operating point) for a list of values of `part.key` (e.g. `R1.r` = `100, 220, 470, 1k`). The part defaults to the first resistor of the circuit. Type a part that exists, or the run says there is no such part. **Step: Temperature** repeats it at each circuit temperature, **Corners** at each supply value and temperature, see [Temperature sweep and corners](#temperature-sweep-and-corners) |
| FFT | Shift+F8 | spectrum of a probe |
| Tolerance | Shift+F9 | Monte Carlo or worst case on the part tolerances, see [Tolerance analysis](#tolerance-analysis) |
| Noise | | output node, input source, start / stop frequency, points per decade. Noise density, each part's share, totals, see [Noise analysis](#noise-analysis) |
| Pole-zero | | output node, input source. Poles and zeros on the s-plane and in a table, see [Pole-zero analysis](#pole-zero-analysis) |
| Loop gain | | break point, start / stop frequency, points per decade. Bode plot of the loop gain with the crossover, phase margin and gain margin, see [Loop gain](#loop-gain) |

**Which analysis or measurement?**

| To find out | Use |
|---|---|
| The DC voltage of every net and the current of every part | Operating point (F9) |
| How the signals move over time | Transient (Shift+F5) |
| Gain and phase against frequency | AC sweep (F7) |
| The circuit as one source sweeps its DC value | DC sweep (F8) |
| The DC gain from one source to one net, the resistance the source sees and the resistance at the output | Transfer function (`.tf`, `bspice tf`) |
| Which part parameter sets a DC output, and by how much | DC sensitivity (`.sens`, `bspice sens`) |
| The harmonics of the last whole periods of a run and their THD, in a table | Fourier analysis (`.four`, `bspice four`) |
| Whether the harmonics 2 to N of a signal stay within a limit | THD measurement |
| Whether everything but the fundamental, noise included, stays within a limit in a band | THD+N measurement (`thdn`, also written `thd+n`) |
| Noise density and the total noise over a band | Noise analysis |
| Poles, zeros and the stability of a small-signal transfer | Pole-zero analysis |
| Phase and gain margins of a feedback loop | Loop gain |
| How part tolerances spread a measurement, and the yield | Tolerance analysis |
| Which failure mode matters, and its severity | Failure analysis (FMEA) |

The analysis keys run the analysis with the setup saved in the circuit. The first time (no setup yet) they open the
setup, and **Run** there saves it. Every run shows its results the same way: from the Schematic view the window
splits (the schematic is refitted when parts would be cut off). Split and Analysis stay as they are.
**F6** opens Simulation setup with one tab per analysis, an explanation for each field, and **Run**. In the
Analysis view: drag a box to zoom, use the wheel to zoom, Ctrl-drag to pan, and double-click to reset. **Fit Y**, on by
default, fits each pane's vertical axis to the zoomed part of the run and follows zoom and pan, with the scope's **Max**,
**Fixed** and **Manual** flags. Turn it off to keep the range of the whole run. The
toolbar there toggles cursors and exports the data. In **Split** view (Ctrl+3), clicking a net or part on the
schematic adds its trace. **Ctrl+F5** runs the last analysis again.

**Axis labels.** Every plot (Analysis, Split, pop-outs, the live scope, Bode and FFT) writes its ticks so that no two read
the same. An ordinary axis looks as it always did. When a label would need more than 6 significant digits or would not fit
the axis, as with a 0.2 nV ripple on 15 V, the base is written once in the pane's corner ("15.0579 V +") and the ticks
show the offset from it ("+88 µV", "+98 µV"). The time axis does the same when you zoom far in ("86.5933 µs +", then
"+90 ps" to "+130 ps"). dB and degree axes get more decimals, or an offset with one exponent far below one.

**Readout digits.** **− Digits Auto +** at the right end of the Analysis legend strip (also in Split and the pop-out) and
in each live scope's header sets how many significant digits the readouts show, from 3 to 9. **−** and **+** step it, the
mouse wheel over it steps too, and a click on the number goes back to **Auto** (4 digits in tooltips and chips, 3 in
tables, as before). The scope's right-click menu has it as **Readout digits** under Scale, and in a narrow dock the word
"Digits" is left out, or the control moves into that menu. One setting serves the Analysis and every scope, so a value
read in two places shows the same digits, and it is remembered. It covers the hover tooltip, the playhead values, the
cursor table, the trace chips, the signal list, the statistics, the operating point table and the named measurements
of the Analysis. The live Measurements panel beside the Inspector keeps its own short values. A number
keeps its trailing zeros, so a readout keeps its width while the value moves ("15.0580 V" at 6 digits where Auto reads
"15.06 V"). It changes only what is shown: CSV export and **Copy as table** write every digit. Time readouts already
follow the zoom and keep their own digits.

**Notes about a result.** Warnings about a result (a node held only by leakage, a switch to Gear after ringing and
the like) are one small chip in the header of the first pane (at the end of the legend for the other analyses), such
as "4 notes". Click it to read them in a panel
(Close, Esc or a click outside closes it). Any note longer than one line opens this way, never over the traces.

**Newton predictor** (**Simulate > Newton predictor**, also in Simulation setup, Transient tab, off by default) starts
each time step's Newton solve from a point extrapolated from the last two steps. Measured on 92 circuits it is not
faster on most of them (up to 1.55x on smooth analog circuits, 1.14x on a 578-part board) and changes results
slightly (typically under 0.001 %, up to 6 % of a signal's swing near switching edges), so leave it off unless a long
analog run needs it. A run made with it shows a "Newton predictor on" chip beside its trace names, the measured differences in the
chip's tooltip and in the notes. `bspice tran --predictor` does the same, and
verify always runs exact.

**Plot drawing.** The Analysis plot draws its traces on the graphics card (WebGL2), up to 144 frames a second with
100 traces, from the same minimum and maximum of each pixel column as before, so the picture is the same.
**View > Plot drawing** picks **Automatic** (the default: the graphics card where it works), **Graphics card** or
**Processor**. Where the card is missing or fails, the processor draws the plot. A big run also needs about 40 % less
memory on its way to the plot: its columns are sized up front, and the desktop app sends big pieces compressed when
that is faster on the machine.

**Operating point on the schematic.** After an operating point run (F9), tick **Show on schematic** above its table, or
use **View > Operating point on the schematic**. Every net's DC voltage (ground left out) is written beside its net
label or along one of its wires, and every two-pin part that carries DC current gets its current with a small arrow in
the direction it flows through the part (a capacitor carries none, so it gets no label). The text is small and muted,
the numbers are those of the table, and each one is placed clear of parts, labels, probe tags and the other values.
When there is no room for one it is left out: zoom in, or read it in the table. The values go away as soon as the circuit
changes and come back with the next F9. The switch is kept for next time.

**Auto max step.** With the max step empty or "auto", Simulate picks it from the circuit. It is the smallest of a
fiftieth of a source's period, a twentieth of an RC time constant, a fiftieth of an LC period, a twentieth of a series
L/R time constant, a fifth of a slow source edge (a pulse's rise or fall, a ramp of a piecewise-linear source), a fiftieth of
the PWM period that a microcontroller's or control block's code sets (`pwm 25kHz`, `pwm(0, 20000.0, d)`), 25 points per
period of the ring an inductor makes with the capacitance of the semiconductors on its node (a relay coil with a MOSFET's
drain capacitance), and a thousandth of the stop time, rounded down to a short number. A transformer's windings count as
inductors. The setup says "Auto, from the
circuit: 8 us" with the reason, and the toolbar field reads "Auto 50 us". A value you type still wins, and Auto is not
written into the file. Every analysis uses the resolved step, and so do the pre-run estimate and the agent's
`run_analysis`.

The guessed limits (time constants, edges, rings) never ask for more than 50 000 steps over the stop time, and a source's
own period goes down to a ten-millionth of it. Then the reason says "limited to 50,000 steps over the stop time" and the
pre-run notice says what set the step. An edge so short that it would need more than 50 000 steps is left to the solver,
which steps from corner to corner of it. A ring that 50 000 steps would resolve with fewer than 10 points is left alone.
In a run through ngspice (vendor models) only the source limits and the stop time count, because ngspice picks its own
internal steps. If an Auto run fails in ngspice, Simulate repeats it at 2 µs in a fresh ngspice process and reports the repeat
(`W_AUTO_STEP_FALLBACK`).

**Start-up kick.** Some oscillators sit exactly balanced in a simulation and never start, where a real one starts from
noise. After a transient that sat still, in a circuit with something that has gain and something that stores energy,
BetterSPICE repeats the run with a 5 µV pulse on one input of the part with gain. If that run oscillates, the Analysis
view offers it once per circuit: **Kick it**, **Always kick oscillators** (saved) or **Not now**. A run that already
starts is never changed. **Simulate > Simulate with a start-up kick** asks for a kick directly, and **Simulate > Always
kick oscillators** is the saved setting.

The live view does the same. When it sits still for a second (no node moves more than 100 µV over a second at the
timebase) in a circuit with something that has gain and something that stores energy, and a trial run of the kicked
circuit, off screen, shows that the kick starts it, a bar over the schematic offers the kick once per circuit, with the
same choices: **Kick it** puts the same 5 µV pulse, one live step long, on the
control input of the part with gain, at the present time of the live view. **Always kick oscillators** does that from
now on without asking, and **Not now** leaves the circuit alone. One offer serves both: a circuit offered the kick in the
live view is not offered it again after Simulate, and Kick it in one kicks it in the other. A live view that moves is
never kicked, and neither is a circuit driven in time: a pulse, sine, square or function generator source, a PWL
source that has not reached its last point, an MCU or another clocked part moves it, so it is not waiting for noise. A
circuit at rest that waits for a touch, a switch or a signal lets the trial kick die away and gets no offer. A circuit
whose kick dies away is stable and is not tried again until it changes. The kick is added to the
circuit the engine runs, never to your file, and it is taken out again once it has fired, so the WASM, native and JS
engines all run the same kick. A live step too coarse for the oscillation (a fast oscillator at a slow timebase) can
hold it still even after the kick: a slower timebase gives the live view the finer step it needs.

**A crystal's step.** A crystal or resonator part limits the run's time step to `1/(40 fs)`, 40 points per series-resonance period, and its motional branch is integrated with a rule tuned to its frequency. A 16 MHz Pierce oscillator reads within 15 ppm of its analytic loaded resonance at any step: -2.4 ppm with a 500 ps request, +14.2 ppm at Auto. The load capacitance matters: the drawn C1 and C2 plus the board stray capacitance form CL, and a CL above the part's cl pulls the frequency low. C1 = C2 = 33 pF against a part with cl 16 pF gives 16.5 pF and 4.7 ppm below the nominal 16 MHz; the Crystal load capacitors calculator (Tools > Calculators) works out the two capacitors for a part's cl. The two crystal examples that ship ask for 200 ps and 800 ps at 4 MHz, both finer than the 833.5 ps bound, so they run as before.

**Threads.** The status bar says what may run in parallel: "Steps and tolerance 16 threads" is what parameter steps,
Monte Carlo runs and the analysis pool may use. After a run it also says what that run used, such as "Last run 1 thread
(a transient goes step by step)" or "Last run 5 threads" for a parameter step. One transient uses one core, because each
time step needs the one before it, but a big circuit (one whose device load takes more than about 9 µs a step)
evaluates its parts on up to 4 threads and adds their contributions in the same order as one thread would, so the
result is the same to the last bit. **Simulate > Threads** sets the number.

**One math library.** Every exp, log, power and sine of the engine comes from one correctly rounded math library, in
the desktop app, the command line and the live view alike, so a circuit gives the same numbers on Windows, Linux and
macOS (from 0.5.0). On processors with AVX2 and FMA it takes a faster path that gives the same bits.

**Integration method.** The Transient tab of the setup has an *Integration method*. *Trapezoidal* is the default and keeps
the most detail. *Gear* is Gear-2, a variable-step second order method that damps ringing in stiff circuits. *Backward
Euler* is first order and the most stable, and it damps real ringing too. The setup text says which is which. The choice
is saved in the circuit as `method`. The convergence doctor tries Gear-2 before backward Euler.

**Trapezoidal ringing guard.** The trapezoidal rule does not damp a very fast mode (a junction capacitance across a
conducting junction, a switch node driving an inductor): the value reverses at every step. When one charge or flux reverses
three steps in a row, the next four steps use Gear-2 and the trapezoidal rule resumes. A signal the steps resolve never
does this, and a growing oscillation (an oscillator starting) is left alone. It is automatic, there is nothing to set, and
a run set to Gear or backward Euler is not watched. When it acted, the run carries the note `W_TRAP_GEAR` ("Gear where it
rang", with how many windows and what share of the steps). It is a note, not a fault: nothing to do, and to run Gear
throughout set the method to Gear in Setup.

**Long runs.** Before a transient starts, BetterSPICE estimates its time from the stop time, the maximum step and the cost
of a step: the speed measured on this circuit's last Simulate run, else the live view's cost (the notice then says "Up to
about", as a live step costs about three times a Simulate step). When the run would take more than 30 seconds, or hold more
than 240 MB of data (every signal at every step), a notice in the Analysis view appears before anything runs: the time, the
number of steps, the data size and what will be kept. **Run** starts it and keeps every signal at every step, gigabytes too. When that needs more memory than is free now, the notice says how much it needs and how much is free. **Keep less** keeps the
probes at every step and every other signal as the lowest and highest value of each short time slice (its tooltip gives the
sizes). The Gear button (it names the new step) switches to Gear-2 with a maximum step four times larger and runs that, and
**Cancel** runs nothing. It also states Gear's two drawbacks. A setup you ran is not asked about again in the session, and
keeps the choice you made. While the run goes, the bar
shows the step ("Step 5 of 6: Simulating in ngspice" until the engine is done, then "Wrapping up"), the percentage and
the time left. The time left is projected from the speed of the last seconds of the run (the last
quarter of the run so far, at least 3 s) and follows the run. A run that slows down, as a switching circuit does once its
start-up is over, says "at least", since the end can be slower again. A run that will take longer than 30 s shows the
same figure in a notice, with the Gear choice. That choice cuts only the steps the maximum step sets, so it promises no time.

**Vendor-model runs (ngspice).** ngspice adds a point at every switching edge, so a switching circuit makes far more points
than its stop time over its maximum step: the mains flyback example makes about 4.95 million where its setup gives 90,000.
Before the first run of such a circuit the notice counts "at least" that many steps. While the run goes, from 3 % of the way
on, the Analysis view says where it is heading when that is big: the points, the result size, the memory it needs and the
limit (80 % of the memory free when the run started). The points are projected from the recent progress, and said as "at
least" while each part of the run makes more points than the part before. **Stop and keep less** stops it and runs it again with only the probed
signals, each at every step. **Keep going** lets it run. A run heading over the limit stops by itself and keeps nothing, with
the ways out: a shorter stop time, a larger maximum step, or **Keep less and run again**. The next run of the circuit counts
with the points the last one made, so its notice gives the real size. Nothing is thinned unless you choose Keep less.
Keep less in ngspice keeps only the probed signals, so a circuit with no probe is not offered it: the notice, the warning
and the stop box say to add a probe first.

**The run so far.** While a long Simulate transient goes in the desktop app, the Analysis view draws the waveform so far,
updated about once a second, and an **In progress** chip shows how far the run is. The picture is thinned (a spike shorter
than a slice still shows), Export CSV and PNG wait, and the full result replaces it when the run ends.

**Many signals.** Every transient keeps every net voltage and part current at every step. Only **Keep less**, or the browser
version, whose engine cannot hold more than 240 MB, keeps the probes at every step and the other signals as the lowest and
highest value of each short time slice (a scope's peak detect: a spike shorter than a slice still shows). **All signals** works
on any run, and switching between **All signals** and **Probes only** never runs
the analysis again. **All signals** opens a list beside the plot: type in the filter (several words, all must match), pick
**V** or **I**, click a row to plot it or take it off, Shift or Ctrl click to pick several. Each row shows the value at the
pointer, else at the playhead, else at the end of the run, and hovering a row marks the net or part on the schematic. Drag
rows onto a pane, or onto the strip that shows under the last pane while you drag to make a new one. **Delete**, the **x** on a trace's name or right-click > Remove takes a
trace off, and a chart left empty goes. With more than 16 traces the hover box lists the ten nearest the pointer. The pop-out
button puts the whole Analysis view in its own window, and the main window shows the schematic until you dock it back.

### Noise analysis

The Noise tab finds the electrical noise at an **Output node** over a frequency sweep, the same analysis as ngspice's
`.noise`. Every part with noise adds its sources at the operating point: resistors their thermal noise 4kT/R, diodes and
BJTs shot noise 2qI and flicker noise KF·I^AF/f (their RS, RB, RC, RE add thermal noise), MOSFETs and JFETs channel noise
4kT·(2/3)gm and flicker noise (MOSFET levels 1 to 3 follow ngspice's NLEV, default 2: KF·gm²/(f^AF·Cox·W·L). NLEV 0 and 1 and
GDSNOI are read too), the built-in op-amp the thermal noise of its 1 Ω pole node. Set **KF** and **AF** on a part (or in its
model card) for flicker noise. Ideal sources, capacitors and inductors without resistance are noiseless. A behavioural block
with no noise model is named under the table. A circuit with vendor models runs in ngspice in the desktop app, so the noise
sources inside the vendor subcircuits count.

The result shows:

- **Total output noise** in V rms over the sweep, and the **input-referred** total (the noise divided by the gain from the
  **Input source**, in V for a voltage source, A for a current source). Type a band in **Integrate from … to** and the totals,
  the table and the shading follow that band. The integration takes the density as a power law between two points, as
  ngspice does, so 1/f and white noise integrate exactly.
- The **density** in V/√Hz on log-log axes: the total and each part's own curve. **Input-referred** switches the plot to
  the input. Below it, **Share of the noise power** stacks what each part adds at every frequency (the six largest, the rest
  as Other parts). Hover the plot for the values at a frequency.
- A table of every part: its rms output noise over the band, its share of the noise power and its noise sources (thermal,
  rb, ib, ic, flicker ...). Hovering a row marks the part on the schematic.

Checked against ngspice-47 on a divider, an RC filter, a common-emitter BJT amplifier, an op-amp amplifier, MOSFET stages
(levels 1 and 3, NLEV 0, 2 and 3, linear and saturated), a JFET stage and a diode: the densities agree to 0.005 % and the
output totals to 0.003 %. ngspice's own *input-referred total* holds the gain of each interval's upper point over the whole
interval, which reads up to 11 % high at 10 points per decade. BetterSPICE integrates the input-referred density itself and
agrees with ngspice run on a 2000-points-per-decade grid to 0.15 %.

### Pole-zero analysis

The Pole-zero tab finds the poles and zeros of the transfer function from an **Input source** to an **Output node**
(V(OUT)/V(V1) for a voltage source, V(OUT)/I(I1) for a current source) at the operating point, like ngspice's `.pz`. The
result shows the roots on the s-plane (poles ×, zeros ○) and a table with each root in rad/s, its natural frequency in Hz, and Q and damping ζ for a complex pair. **Log axes** spread roots decades apart and **Linear axes** show them as they are.
A pole in the right half plane is flagged: the circuit is unstable. The summary gives the DC gain and the constant k in
H(s) = k·Π(s − z)/Π(s − p).

The roots come from the eigenvalues of the circuit's small-signal matrices, each refined and checked, and the result
checks itself: the response rebuilt from the poles, zeros and k is compared with a direct AC solve, and the line under the
table says how well they agree (round-off on a healthy result). ngspice's `.pz` searches for roots one at a time and often
gives up ("iteration limit reached") on filters and amplifiers. Where it finishes, BetterSPICE agrees with it to 10
significant figures. A transmission line has no finite set of poles and zeros and is refused. Pole-zero needs at most 600
unknowns: run it on the stage that sets the response.

### Loop gain

The Loop gain tab (Analysis > Loop gain) measures how stable a feedback loop is: an op-amp circuit, a linear regulator, a
switching regulator with an averaged or vendor model. It plots the loop gain T(f), the gain a small signal picks up on one
trip around the loop, and finds:

- the **crossover**, where |T| falls through 1 (0 dB),
- the **phase margin**, 180° plus the phase of T at the crossover (below 45° the step response rings, at 0° the loop
  oscillates),
- the **gain margin**, how far |T| is below 0 dB where the phase reaches -180° (none when the phase never gets there, and where it gets there several times the point nearest 0 dB, as MATLAB and python-control margin() give it. A negative margin means the loop is unstable at this gain),
- the gain at the start of the sweep, and every crossing in a table (a conditionally stable loop crosses 0 dB several
  times: the phase margin in the header is at the highest falling crossing).

**Break point.** Say where the loop is opened. Press the pick button and click a wire of the loop, or type one of:

- a pin, `U1.in-` or `R2.1`: that pin is cut off its net (the usual choice is the inverting input of the error amplifier),
- a net that joins exactly two pins, `FB`,
- a 0 V voltage source already in series with the loop, such as `VINJ` (a circuit with one opens with it filled in),
- `wire:x,y`, the wire through grid point x,y (what the pick writes).

The circuit is not changed: the break exists only during the analysis. Any point the whole loop signal passes through gives
the same loop gain, and it does not matter which way round the break is: the analysis finds the direction itself.

**How it works.** At the break it injects a 1 V signal in series and, in a second solve, a 1 A signal into the node, and
combines the two (the double injection of Middlebrook, in the form of Tian, Kolar and Middlebrook). Unlike a single voltage
injection, which needs a low impedance on one side of the break and a high one on the other, this is exact for any
loop, also where the parts at the break load each other. Between sweep points the crossover and the -180° point are solved
exactly, so they do not depend on the points per decade. A circuit with vendor models runs both injections in ngspice
(desktop app), with the crossings interpolated between the points.

Checked: an op-amp with a capacitive load agrees with its loop gain worked out by hand to 3e-9 at every frequency and
with Middlebrook's injections placed by hand in an ngspice netlist to 3e-10. On the four vendor regulator examples with a
VINJ source it agrees with the AC sweep's -V(OUT)/V(N) to 0.001 %. See the example **Loop gain of an op-amp driving a
capacitive load** (Op-amp circuits).

### Transfer function

The DC transfer function (ngspice's `.tf`) gives, at the operating point, the gain from an **Input source** to an
**Output node**, the resistance the source sees, the resistance at the output node with every independent source
zeroed, and the DC voltage at the output. For an amplifier stage that is the closed-loop gain and the input and output
resistance with the feedback in place. The command line runs it:

```
bspice tf amp.bsc --source V1 --output OUT
```

The two names can be saved in the circuit as `sim.tf` (`{"source": "V1", "output": "OUT"}`); without them the first
independent source and the net `OUT` (else the first probe's net, else the only net) are used. The output is a net:
`OUT`, `V(OUT)`, or `V(OUT,REF)` for a difference. A part current such as `I(V1)` is refused with the net forms named and
`bspice sens --output I(V1)` pointed to, because that analysis takes a part current. A source on an insulated input (a
MOS gate, a VCVS control pin, an op-amp input) draws no DC current, so its input resistance is infinite: the JSON carries
`input_impedance` as `null` and still reports the gain and the output resistance. A circuit with vendor models is
refused: the resistances are read from the engine's own matrix, which a vendor subcircuit does not have.

**Reading the result.** `gain` is in V/V, or V/A when the source is a current source; `input_impedance` and
`output_impedance` are in ohm; `v_out` is the DC voltage at the output in V; `transfer` is the ratio as text. The agent
tool `simulate` with `analysis: "tf"` answers the same keys and a `unit` sentence that says when the input impedance is
infinite. `--out csv` is refused (`E_FORMAT`): a transfer function is one row of numbers, not a waveform.

**Refusals.** An empty or unknown output net, a part current as the output, the output as its own reference, an unknown
reference net, an empty, unknown, bypassed or non-independent source, a vendor-model circuit and a bad `sim.tf` are
`E_PARAM`. A small-signal matrix that does not factor at an operating point that solved (a floating net or a loop of
voltage sources) is `E_SINGULAR`; a non-finite gain or output resistance is `E_NUMERIC`. A failed operating point returns
its own diagnostic.

The window has no Transfer function page yet; the command line and agents run it.

### DC sensitivity

The DC sensitivity (ngspice's `.sens`) says what sets an output: at the operating point it gives the derivative of one
output with respect to every numeric parameter of every part, and the same derivative relative to the parameter, per
unit relative change. On a 10 V, 1 k/2 k divider (6.667 V out), R1's relative sensitivity is -2.22 V and R2's +2.22 V: a
1 % change of either resistor moves the output by 22.2 mV, R1 down and R2 up. The 10 V source's is +6.67 V, so 1 % of it
moves the output by 66.7 mV. The command line runs it:

```
bspice sens divider.bsc --output OUT [--param R1.r] [--out csv]
```

The output is a node voltage, a difference (`V(OUT,REF)`) or a part current (`I(V1)` for a source, `I(R1)` for a
two-terminal part). Every numeric parameter the part sets gets a row with its value and unit; a capacitor's value and an
inductor's value report 0 (they do not enter the DC solution), while their parasitics get rows. A parameter the model
cannot change in place is left out with the warning `W_SENS`, and the rest of the table stands. `--param` keeps only
matching rows (`R1`, `R1.r`, or `r` for every resistor); `--out csv` writes the table. The names can be saved in the
circuit as `sim.sens` (`{"output": "OUT", "param": ["R1.r"]}`); without them the net `OUT` is used, as for `tf`. A
circuit with vendor models is refused: the rows are the engine's own part parameters, not the vendor model's.

**Reading the table.** `output_value` is the output at the operating point, in `output_unit`. Each row names the
parameter (`name`, `part`, `param`) with its nominal `value` and `unit`. `sensitivity` is the change of the output per
unit of the parameter, in the output unit per parameter unit; `normalized_relative` is the change per unit relative
change of the parameter (`sensitivity × value`), so rows of different units compare directly. `--out csv` writes the
columns `name, part, param, value, unit, sensitivity, normalized_relative`. The agent tool answers the 10 rows with the
largest `|normalized_relative|` and `rowCount`; the whole table is the command's.

**Refusals.** An empty or unknown output, the output as its own reference, an unknown reference net, an `I(part)` whose
part has no branch and is not two-terminal, a `--param` entry that matches no row and a vendor-model circuit are
`E_PARAM`. A small-signal matrix that does not factor is `E_SINGULAR`; a non-finite output is `E_NUMERIC`. A row the
model cannot take the change in place is left out with `W_SENS`, and the rest of the table stands.

The window has no Transfer function page yet; the approved design draws this as the **What sets the gain** table on that
page, sorted by the relative column, with each part's value and unit.

### Fourier analysis

The Fourier analysis (ngspice's `.four`) runs a transient and lists the harmonics of the last whole periods of it: the
fundamental and the harmonics up to the number asked for, with magnitude, phase, magnitude and phase relative to the
fundamental, and the total harmonic distortion (THD). It runs on the engine's one Fourier core, the same code the
report's spectrum section, the THD and THD+N measurements and the WASM `fourier(...)` export use, so a pure sine reads
THD 0 and a square wave its
odd-harmonic series. The command line runs it:

```
bspice four rc_sine.bsc --freq 1k
```

The options:

- **freq** (`--freq`, `--f0`): the fundamental in hertz. Without it the first source's frequency is used (`vsin`,
  `isin`, `vsquare`, `vfunc`, `ifunc` `freq`; a `vpulse` `period` as 1/period).
- **harmonics** (`--harmonics`, default 9, up to 50): the highest harmonic in the table (ngspice's `nfreqs`).
- **grid** (`--grid`, default 200): the uniform grid points per period the transient is interpolated onto before the
  harmonic sum (ngspice's `fourgridsize`); it must be more than twice the highest harmonic.
- **periods** (`--periods`, default 1): how many whole periods at the end of the run are analysed (ngspice 47 uses
  one).
- **settle** (`--settle`, default none): seconds after the start before the window may open. A run that does not reach
  the window is refused with the stop time it needs, so a slow start-up is not measured as distortion.

Without `--stop` and `--max-step` the transient is sized from the options: the settling time plus the window plus three
periods of run-up, at four steps per grid interval. A circuit with vendor models runs its transient in ngspice and the
harmonics come from the same core. The names can be saved in the circuit as `sim.four`
(`{"freq": 1000, "node": "OUT", "harmonics": 9, "grid": 200, "periods": 1, "settle": 0}`).

The result is JSON: one row per harmonic (`n`, `freq`, `mag`, `phase_deg`, `norm_mag`, `norm_phase_deg`) and one `thd`
for the table (a fraction, so 0.01 is 1 %), plus `dc` and `rms`, the mean and the total RMS of the same window samples.
`from` and `to` say which part of the run was analysed. The THD and THD+N measurements (above, under Measurements) take
their numbers from the same core and window and show percent. The window has no Fourier page yet; the FFT tab is the
live windowed view of a probe.

### Tolerance analysis

The Tolerance tab repeats a transient, AC sweep, DC sweep or operating point many times with the part values changed
inside their tolerances. It answers how much the result moves and how many builds would still meet the spec.

**Tolerance of a part.** Select a part and set **Tolerance** (percent) in the Inspector, and **Tolerance
distribution** under All parameters. *Gauss* means the tolerance is the 3-sigma limit and a draw is cut at plus
and minus 3 sigma. *Uniform* means every value inside the tolerance is equally likely. It is saved in the circuit as
`p.tol` and `p.tolDist`. A resistor with no tolerance counts as 1 %, a capacitor 10 % and an inductor 20 % in this
analysis. Sources and batteries are exact unless they get one, and a tolerance of 0 makes any part exact. Every
other analysis keeps the exact value of every part, so an old circuit loads, runs and saves as before.

More parts have a tolerance of their own, set in the Inspector under Accuracy: an op-amp or comparator input offset limit
(`vos_max`), the forward voltage spread of an LED or diode (`vf_tol`), a zener voltage (`bv_tol`), a regulator output
(`tol`), a crystal frequency (`ppm_tol`), a transformer ratio (`ratio_tol`), the 555 threshold and trigger levels, NTC, PTC
and RTD resistance, sensor sensitivity and offset, and the offset and gain error of an ADC or DAC. A part is only varied
when it sets the value, and an old circuit gives the same runs for its resistors, capacitors and inductors. The full list
is in docs/DEVICES.md under Tolerance analysis keys.

**Setup (F6, Tolerance tab).**

| Field | Meaning |
|---|---|
| Analysis to repeat | transient, AC sweep, DC sweep or operating point, with the settings of its own tab |
| Method | *Monte Carlo* draws every part at random. *Worst case* sets every part to its low or high end |
| Runs | Monte Carlo runs, 1 to 20000 (default 200) |
| Seed | the same seed gives the same runs, here and in `bspice app tolerance` (default 1) |
| Order corners by | worst case with more than 8 toleranced parts orders its corners by this measurement |

Worst case runs every corner (2 to the power of the number of parts) up to 8 parts. With more parts it first moves one
part at a time, then sets the most sensitive part, the two most sensitive, and so on, all pushing the chosen measurement
up and all pushing it down. That finds the extremes of a smooth response in 4 runs per part instead of 2 to the power
of the number of parts. Never more than 6 runs go at the same time.

The runs use the built-in engine, like a parameter step. A circuit with vendor models runs with their fitted models.

**Result.** All runs are drawn over each other with the nominal run on top. Under it:

- *Spread of* a measurement as a histogram marked with the nominal value and the mean, with its sigma, minimum and maximum beside it.
- *Yield*: type the lowest and highest allowed value and the share of runs inside is shown at once. Limits saved in a
  measurement start there. A run the engine could not solve counts as a failure.
- *Which parts matter*: a bar per part with its share of the spread. For Monte Carlo it is the squared correlation of the part
  value with the measurement. For worst case it is the change of the measurement when the part goes from low to high.
- A table of every measurement with nominal, mean, sigma, minimum, maximum and yield, and **Export CSV** with one row
  per run.

Worst case runs corners, not a random sample, so its mean, sigma and yield describe the corners only. Read its
minimum and maximum.

What is judged is the circuit's **measurements** that fit the analysis. A circuit with none uses the final value of its
first probes (the -3 dB frequency for an AC sweep). Signals are the circuit's probes.

### Failure analysis (FMEA)

The failure analysis runs the circuit once as built, then once per failure mode of every part, one fault at a time, and
judges each run with the circuit's measurements and their limits. It follows what the damage does to the other parts: a
fault that pushes another part over its rating destroys it, the destroyed part takes the failure mode its kind gives an
overstressed part, and the circuit is run again with that damage (a cascade). It answers which single part failures
change a measurement, which break the spec, which the circuit does not notice, and which start a chain that destroys more
parts. It is a guide from generic starting values, not a certification: the modes, shares and rates are generic starting
values, three lists quote a published source (film resistors, and ceramic and tantalum chip capacitors), every other row
is our own estimate, every row carries a source string, and a part with no rating note gets no overstress judgement.

A part gets its failure data from its kind: resistor, capacitor, inductor, diode or LED, transistor, IC, fuse, connector,
switch or relay. Sources, subcircuits, MCUs and the kinds the table does not cover are listed as having no failure data.
A part can carry its own data in the `.bsc` as top-level part fields: `fm` (its own mode list, for example
`[{"mode": "open", "share": 0.7, "source": "own"}]`), `fit` (its rate in FIT, used for ordering) and `family`.

**Run it.** From an agent with the `fmea` tool, or from the command line:

```
bspice app fmea divider.bsc --analysis op
```

With the divider R1/R2 (10 V, 1 k + 1 k) and a `Vout` measurement of 3 to 7 V on OUT, the six rows of the result read:

| Row | Severity | What it says |
|---|---|---|
| `R1 open` | 2 | `Vout` 0.0 V, −100 % of the nominal 5.0 V: outside 3..7 V, FAIL |
| `R2 open` | 2 | `Vout` 10.0 V, +100 %: outside the limits, FAIL |
| `R1 short` | 2 | `Vout` 10.0 V, +100 % (the source is straight across R2): FAIL |
| `R2 short` | 2 | `Vout` cannot be measured (OUT becomes the ground net), and a limit on a missing value fails |
| `R1 drift` | 1 | `Vout` 4.0 V, −20 %: inside the limits, but past the 1 % band, PASS |
| `R2 drift` | 1 | `Vout` 6.0 V, +20 %: inside the limits, past the band, PASS |

**Reading a row.** `part`, `mode` and `pins` name the fault (a pin open or pin-to-pin short names its pins). `severity` is
0, 1, 2, 3 or 4, or "not supported" when the failure mode does not fit the part. `nominal` is the fault-free value;
`value`, `delta` and `deltaPct` are the value and change of the last circuit of the row (after any cascade), judged
against the same nominal. `pass` is PASS or FAIL, or "not judged" when the measurement has no `min`/`max`. `cascade`
lists the parts this fault destroyed, one entry per part: `step`, `part`, `kind`, the rating key, the figure reached, the
rating, its percent and the failure mode applied; it is empty when nothing was destroyed. `detected` is not set in this
release. `warnings` lists new overstress warnings (a part over its rating, a diode across a source) compared with the
nominal run, and the `W_CASCADE_DEPTH` warning of a chain cut at the depth limit. `diagnostic` says why a row has no
severity or could not be judged.

**Severity.**

- **0 no effect**: every limited measurement passes and nothing moved more than the band (1 % by default).
- **1 degraded**: everything passes, but a measurement moved more than the band, or a new overstress warning appeared.
- **2 fails spec**: a measurement leaves its limits.
- **3 destructive**: the fault destroyed at least one more part (the cascade) and the last circuit was judged. It
  overrides 0, 1 and 2: a chain whose last circuit passes every measurement is still destructive.
- **4 could not be judged**: the faulted circuit does not load or solve, or the result is unphysical, or a cascade step
  could not be loaded or solved (the diagnostic names the step). The diagnostic says why.
- **not supported**: the failure mode does not fit the part (a pin or parameter it has not, a drift with no value to
  change, an ESR rise with no ESR). The row keeps the reason and is not counted as a failure.
- A measurement with no limits is "not judged"; the row still gets its severity from the limited ones.

**Cascades.** The divider R1/R2 above with a `prated` of 0.05 W on both resistors shows it. Nominal: 5 V on OUT and
25 mW in each resistor, 50 % of the rating. The fault `R1 short` puts OUT at 10 V, so R2 now carries 0.1 W, 200 % of its
rating: it is destroyed and takes the failure mode of a resistor over `prated`, which is `open`. The row reads
`cascade: [{"step": 1, "part": "R2", "kind": "res", "rating": "prated", "value": 0.1, "ratingValue": 0.05, "pct": 200,
"mode": "open"}]` with severity 3, and its values are the last circuit's, after R2 opened: `Vout` = 10 V and the supply
current `I(V1)` = 0, where a stage-1 row for the same fault reads −10 mA because R2 was still in the circuit.
`--max-depth N` (`maxDepth`) follows at most N steps after the first fault, default 3; `0` gives the single-fault
analysis alone. A chain cut at the limit while a part is still over its rating gets a `W_CASCADE_DEPTH` warning naming
that part and the argument to raise (the next step). A part can only be destroyed over a rating its kind carries:
resistors and potentiometers over `prated`, inductors over `iwork`, capacitors over `vwork` (and a polarised capacitor
over its reverse margin), diodes, LEDs and transistors over the keys in
[DEVICES.md](DEVICES.md#ratings-and-the-derating-report). A part with no rating can never be part of a cascade, so a
green result on an unrated circuit is not "no risk". The failure modes of overstressed parts are in
`crates/bs-engine/data/failure-modes.json`; every entry there is an own estimate (its source says "published
distribution not yet checked"), and a part can override its entry with the top-level `overstress` note. A circuit the
derating report refuses (a vendor model or a `subckt`) gets no cascade: its rows carry a `cascadeNote` saying the
cascade was not checked, with the refusal's message.

**Probability over a mission time.** Set the mission time in `sim.failure` (`{"missionHours": 87600}`) or pass `--mission-hours` (`missionHours` in the MCP tool): 0 is off. The result gains a `probability` block and the CSV a `pFail` column. A part's rate is its `fit` (FIT, one failure per 1e9 part-hours) times the share of its rows that a run found failing: severity 2 (a measured limit leaves its limits) or 3 (destructive). Severity 0, 1, 4 and an unsupported row do not count. The part's probability is `P = 1 - exp(-lambda x T x 1e-9)`, T in hours; without a declared structure the parts are in series, `P = 1 - product(1 - P_i)`. A severity-3 row counts once, for the part whose fault caused it: a part the cascade destroyed is not added again. `fit: 0` is a declaration that the part never fails; a part with no failure data or with modes but no rate is left out and named, so the figure is a lower bound for the modes the run covered. It is a first-order estimate from generic class rates, not a standard, a vendor figure or a certification, and there is no repair and no wear-out.

**A declared reliability structure.** `sim.failure.structure` states how the circuit fails: `{"groups": [{"parts": ["R2", "R3"]}, {"parts": ["R4", "R5", "R6"], "k": 2}]}`. `k` is how many of the group's parts must fail for the group to fail: omitted or equal to the number of parts is parallel (the group fails only when every part fails), `k = 2` of three fails when at least two fail, `k = 1` fails on the first. One level, no nested groups. The groups stand in series with each other and with every part no group names (those keep their circuit order). A part may appear once; a parallel group with a `fit: 0` part can never fail. The structure is your statement of the failure logic: each part's own counted rows give its rate, so give each redundant leg a measurement of its own (a branch current, a per-leg voltage). A structure that names a part twice, a k over the group's parts or 0, an empty group, a part that is not in the circuit, a drawing aid, or a part with no failure data or no rate is refused with the reason and the fix, in the tool and in the report.

**Temperature.** `sim.failure.temperature` (degC, `--temperature` / `temperature` in the tool) is the mission temperature the rates are scaled to. The factor is Arrhenius: `AF = exp((Ea / k) x (1/T_ref - 1/T))`, `k = 8.617333262e-5 eV/K`, T and T_ref in kelvin, T_ref = 40 C (the table's reference), and `Ea` by kind from `crates/bs-engine/data/failure-modes.json`: 0.3 eV for passives (resistor, potentiometer, capacitor, inductor, fuse, connector, switch, relay) and 0.7 eV for semiconductors and ICs (diode, LED, transistor, op-amp, comparator, regulator, 555, gate). They are our own class estimates, marked as such in the table, which names no standard. The factor is exactly 1 at 40 C, 0.572 at 25 C and 1.662 at 55 C for a passive, 26.03 at 85 C for a semiconductor. Without the block temperature a part uses its own model temperature (`temp`, `t_amb`), else the circuit temperature (`sim.temp`), else 40 C, so every circuit without a temperature keeps its numbers. The block temperature wins over all of them. It scales the estimate's rates only: the fault runs keep the circuit's temperature. A junction temperature from self-heating is not modelled.

**Input bracket.** `sim.failure.rateSpread` (`--rate-spread`, `rateSpread`) is a declared factor from 1 up; 1 (the default) is off. With 2 every part's rate is recomputed at `lambda / 2` and `lambda x 2`, through the same structure and temperature, and the block gains `lambdaFitLow/High` and `pFailLow/High`. That is an input bracket: it moves our rate input, with everything else fixed. It is not a confidence interval, a percentile or a tolerance interval, and the report and the tool notes call it an input bracket.

**Top contributors.** The probability block also carries `importance`, every part ranked by Birnbaum importance `dP(system)/dp(part)` (ties by part id), with `rank`, `birnbaum` and `rateShare` (the part's rate over the sum of the rates). The report prints the top five plus "and N more". Birnbaum importance is a sensitivity at the computed point: for a parallel pair both parts get `p` even though together they contribute `p^2`; it is not each part's share of the figure. The CSV has the part's `birnbaum` and `importanceRank` before the last `pFail` column; do not sum either column.

The worked example `examples/basics/redundant-supply-reliability.bsc` (12 V, R1 = 100 in series, R2 = R3 = 1 k in parallel) shows it: 100 FIT per part, 100000 h, 55 C, rate factor 2, structure `{"groups": [{"parts": ["R2", "R3"]}]}`. Each part is at 166.2257736112 FIT, p = 1.649 %, the pair's group is 0.027176 %, and the system (R1 in series with the pair) is **1.6752465927 %**; every part in series would give 4.8644750044 %. The bracket is 0.8345 % to 3.3733 %, and R1 is the top contributor (Birnbaum 0.9997).

**A worked example: the load gets no power.** `examples/power-management/high-side-shunt-failure-estimate.bsc` is a 12 V high-side shunt monitor: a 2 A fuse (F1), two 10 mΩ shunts in parallel (RS1 and RS2: 5 mΩ together, and the current split between them), one contact of a mated connector (J1 into J2), a 12 Ω load (RL) and a bidirectional current-sense amplifier (U1, gain 50, REF 1.65 V) that reads the pair at 1.85 V for 1 A. The measurements are the load current (0.9..1.1 A; "the load gets no power" is its leaving that window) and each leg's own current (0.35..0.65 A). The block is 87600 h (10 years) at 55 C, a factor-of-two input bracket and the structure `{"groups": [{"parts": ["RS1", "RS2"]}]}`. F1, J1, J2, RS1 and RS2 open take the load down (severity 2; the shunts are the declared pair, so their group's figure is only 3.5e-8, both legs must go), a leg's 1.5x value drift is severity 1 through its own current, the load's short is severity 3 (its cascade opens both shunts at 17777.77 % of the 1 W rating), and the IC's six rows (its five modes, the input open split over its two pins) are all severity 0: it only senses the current, so its failure does not stop the load. The figure is **0.1091541900 %** (16.722312825282494 FIT from 7 parts, 8 counted rows), 0.1463802198 % if every part were in series, with the input bracket 0.0545911287 % to 0.2181961625 %. J1 and J2 are the top contributors (Birnbaum 0.9992721613815732); each shunt's is 0.0001861648444053929, because a leg's own failure is not what the figure waits for. `bspice report examples/power-management/high-side-shunt-failure-estimate.bsc --sections failure` prints the section, and the file's own text explains the circuit and the property.

At most 6 runs go at the same time and the plan is ordered by likely faults. The same circuit and seed give the same
rows; the run time in the result is measured and differs from run to run. `--estimate` gives the run count and a time
estimate before any fault runs, with the cascade counted as an upper bound, `--max-faults N` runs only the first N,
`--max-depth N` limits the cascade steps, and more than 2000 analyses need `--force` (the cascade's steps count into
that upper bound). `--timeout` and `--max-memory` stop a long transient. The result also says which parts have no failure
data, which carry no rating, and which fault rows do not fit their part; the shipped examples carry almost no rating
(one failure-estimate example rates its shunts and its load; the rest of the catalog, 14,707 parts when it was counted,
carries none), so a "no overstress" result means only that no rating was set, not that no part can be stressed.

### The THD tab

Pick **THD** in the analysis setup to measure the distortion of one probe. It runs a transient and looks at whole
periods of the fundamental.

Setup:
- **Signal**: the probe to measure. Empty: the first probe.
- **Fundamental**: **From the source** (the frequency of the circuit's sine source) or **Given**, with its
  **Frequency** in Hz.
- **Harmonics**: THD adds up harmonics 2 to this number (9 by default, 50 at most).
- **Settle periods**: whole periods skipped before the measurement starts, 5 by default.
- **Analysed periods**: whole periods measured, 20 by default.
- **THD+N bandwidth** (Hz): the top of the band for THD+N, 20k by default. Empty: the whole spectrum.
- **Show**: **dB and %**, **dB** or **%**.
- **Highest THD** (dB): the limit, -40 dB by default. The result passes at or below it. Empty: no limit.
- **Run time**: Auto. The run lasts the settle and analysed periods, with a step of T/800 or finer when many
  harmonics are asked. The row shows the stop time, the step and the number of steps.

The result has three views, **Spectrum**, **Harmonics** and **Sweeps**. Spectrum shows the probe's spectrum in dB with
the fundamental (F) and each harmonic (H2, H3, ...) marked in dBc. Harmonics shows one line per harmonic at its
frequency, with its peak amplitude in the probe's unit. Beside the plot, **Result** gives THD and THD+N, the fundamental, the
level, the periods used and the largest step. With a Highest THD set, the header shows Pass or Fail and the result
shows the margin in dB. **All harmonics** lists every harmonic with its frequency, level, dBc and % of the
fundamental. **Export CSV** saves the table and the two figures.

**Sweeps** runs the THD again with the sine source at other amplitudes (a quarter of its own up to 50 times it) and at
other frequencies (20 Hz to 20 kHz). Each run sets its own stop time and step. Press **Run sweeps**. Two charts show
THD against amplitude and against frequency, with the limit as a line, and **Frequency runs** lists each frequency's
stop time, THD and Pass or Fail. With a limit, the header says where the THD first fails ("Fails from 50 mV and from
2 kHz") or that every run passes. **Export CSV** saves one line per run.

THD and THD+N are also measurement rows in the Measurements panel: pick the signal, and set Fundamental,
Harmonics, Periods, Settle and THD+N to as above, the unit (% or dB) and a Min or Max limit. They apply to a
transient.

### The Failure estimate tab

Pick **Failure estimate** in the analysis setup to estimate the chance that a measurement leaves its limits during
the circuit's working life. Each part fails open, short or drifts, one part at a time; a part pushed past its rating
by that fault fails too.

Setup:
- **Property**: the measurement with limits whose result card comes first.
- **Mission time**: how long the circuit is in use, in years or hours, 10 years by default (87 600 h).
- **Temperature** (°C): rates grow with heat. Empty: the circuit temperature.
- **Cascades**: On or Off. On: a part pushed past its rating fails too, then the circuit is checked again.
- **Fails at** (× rating): 1.0 by default. 0.8 counts a part as failed at 80 % of its rating.
- **Rate spread** (×): each rate may be this much higher or lower, 1.2 by default. It sets the interval.
- **Analysis to repeat**: Operating point or Transient. Each fault reruns it and checks the measurements.

**Rates and modes** lists each group of like parts with its rate in FIT and its failure modes with their shares.
Type a new FIT or share to change it for the whole group. A part changed on its own gets an **Edited** row.
**Import CSV** reads rates and modes from a file. **Reset to generic** goes back to the starting values. The MIL
figures apply to film resistors. The other rows are starting guesses to replace with your own data. **Edit rates**
in the result opens this table.

The header shows the mission time, the temperature and the rate spread, three views and **Export CSV**.

- **Result**: one card per measurement with its limits, the chance of failure in % over the mission (about 1 in N),
  the interval from the rate spread, and **What drives it**: the part modes with the largest share, in FIT. Hover
  **Estimate\*** for what the number rests on: generic rates and modes, not a safety rating. **What it rests on**
  shows how many parts have failure data, how many faults were run, the whole circuit's chance and FIT, and whether
  cascades are on.
- **FMEA table**: one row per part and mode with its share, FIT, each measurement's value (pass or fail), the
  severity and the cascade. Filter by **Part** and **Severity**, and **Sort** the rows. Click a row to see it
  explained on the right; **Show the cascade** opens it in Cascades.
- **Cascades**: the chain for one fault, step by step: the part, what happens to it and its stress against its
  rating, ending with the measurements and the severity. **Other cascades** lists the rest. A part with no rating
  never fails this way, so the estimate is then a lower bound.

### The Derating tab

Pick **Derating** in the analysis setup to check every rated part against its ratings: voltage, current and power.

Setup:
- **Allowed share of rating** (%): 80 by default. Parts above it are marked.
- **Temperature around the parts** (°C): empty uses the circuit temperature.
- **Power**, **Voltage**, **Current**, **Temperature**: the stresses checked, all on by default.
- **Window** (s): the part of the transient read, from a start to an end. Empty: the whole run.

The header shows the allowed share, the run it reads (the worst case of a transient window, or the operating point
only), **Export CSV** and **Add to report**.

- **Every rated stress, the heaviest first**: one row per part and rating, with the worst value, the rated value,
  the percent of the rating, a bar against the rating and the state. The line on each bar is the limit. The state is
  **Within**, **Above limit** (above the limit, under the rating) or **Beyond rating**.
- **Count**: how many stresses are beyond rating, above the limit, and within.
- **Likely to smoke first**: up to three parts above the limit or beyond their rating, the heaviest first, each with
  its worst value against its rating and the next rating up to use.
- **No rating to check**: parts that have no rating, so they are not checked.

The **Temperature** row needs two ratings on the part: **Max junction temperature** and **Thermal resistance**
(°C/W, junction to air). Diodes, transistors and regulators take them in the Inspector. The junction temperature is
the temperature around the part plus its mean power times the thermal resistance. Its percent is the share of the
rise allowed above the temperature around the part. A part with only one of the two has no Temperature row.

**Add to report** opens the report with its **Derating and smoke** section ticked. That section counts the parts
beyond a rating and above the limit, lists every rated stress largest first with how far it is over, names the parts
with no rating, and ends with **What to change**: each part over the limit with the next standard rating that keeps it
under.

### The Transfer function (.tf) tab

Pick **Transfer function** in the analysis setup for the DC gain from an input source to an output at the operating
point.

Setup:
- **Output net**: the output, OUT, or V(OUT,REF) for a difference between two nets.
- **Input source**: V1 by default. A voltage source gives a voltage gain, a current source a transresistance.

The result shows the output and the source, **Export CSV**, then three cards:
- **Gain**: the output per volt of the source, with the gain in dB. A negative gain notes that the output is
  turned over. With a current source the card is **Transresistance**, in ohms.
- **Input resistance**: the resistance the source sees. When the source drives an input that draws no current
  (an op-amp input, for example), it shows **∞**.
- **Output resistance**: the resistance at the output net.

**All values** lists the same numbers in a table with their units.

### The Sensitivity (.sens) tab

Pick **Sensitivity** in the analysis setup to rank the parts by how much they move one output at the operating
point. Each part value is moved a little, one at a time.

Setup:
- **Output**: the signal to follow, OUT, or a part current such as I(V1). Required.
- **Parts**: the values to move, R1 or R1.r. Empty: all parts.
- **Tolerance for worst case**: **From the parts** (each part's own tolerance) or **1 %** for every part.

The result shows the output's value, the number of parts and **Export CSV**.

- **Parts, the most important first**: one row per value with what it is, its value, how much the output changes
  per unit, how much 1 % of the value moves it, the change in % per % and a size bar. Orange: the output rises with
  the value. Grey: it falls.
- **Worst case**: the largest change of the output with every part off by its tolerance (or by 1 %) at once, in the
  output's unit and in %.
- **What it says**: the parts that matter most, and the next group that matters less.

### Losses from the datasheet

A MOSFET, IGBT or diode can run as an ideal switch that adds up its own losses. Select the part and set **Loss model**
to Yes. The Inspector then shows the figures it works with. Copy them from the part's datasheet:

- **Rds(on)**, **Vce(sat)** or **Forward voltage**: the drop while it conducts, at the working temperature.
- **Turn-on energy**, **Turn-off energy** and **Recovery energy**, with the **Test current** and **Test voltage** they
  were measured at. Take the test point nearest to your circuit.

Each switching event adds the energy scaled with the current and voltage it really switched. The live rows of the part
show the total, the conduction and the switching loss, and the junction temperature when the part has a thermal
resistance. A probe can plot each of them, the Energy view has a row for the switching loss, and the measurement
**Loss** gives the average over a window. ngspice runs the ideal switch without the losses. Examples: *Buck converter
losses* and *IGBT inverter leg losses*. The formulas and limits are in
[DEVICES.md](DEVICES.md#loss-model-of-mosfet-igbt-and-diode).

### Temperature sweep and corners

Analog and power circuits are checked over temperature: offset, gain, dropout and bandwidth at cold, room and hot. The
circuit has one temperature, **Circuit temperature** at the bottom of every tab of Simulation setup (**F6**), in °C. Every
analysis and the live view run at it. Left empty, each part keeps its own default: 27 °C for diodes and transistors (as
ngspice), 25 °C for references, regulators and op-amp drift (as their datasheets). Changing it changes the live view at once.

What follows the circuit temperature:

| Part | What changes |
|---|---|
| Diode, LED, zener, BJT, MOSFET, JFET, IGBT | the full SPICE temperature equations: saturation current with `xti` and `eg`, the thermal voltage, junction potentials, `tcv` of a zener, mobility, threshold. A silicon junction at a fixed current falls about 1.8 to 2 mV per °C. A part's own **Device temperature** stays, and its **Temperature offset** (`dtemp`) is added to the circuit temperature |
| Resistor, capacitor, inductor | only with a temperature coefficient: value × (1 + `tc1` ΔT + `tc2` ΔT²) from `tnom` (27 °C), and the winding resistance with `dcr_tc` |
| Resistor noise | the thermal noise of every resistor, 4kTR, at the circuit temperature |
| Op-amp, comparator | the offset drift `vos_tc` (µV/°C) from 25 °C |
| Voltage reference, regulator | `tc` and `tc2` (ppm/°C) or the `vt_curve` from 25 °C |
| Thermistor (NTC, PTC, RTD), polyfuse, thermal fuse | the ambient `t_amb` when the part does not set its own |
| Solar cell, relay coil, wire, transformer winding | their temperature coefficients |
| Vendor models (Simulate in ngspice) | ngspice's `.temp`: whatever temperature behaviour the vendor wrote into the model |

Plain resistors, capacitors and inductors (no coefficient), sources and the behavioural blocks do not depend on temperature.

**Temperature sweep.** Parameter step (**Shift+F7**), **Step: Temperature**, **Temperatures** `-40, 25, 85` or a range
`-40 to 125 step 25` (up to 12 runs). The chosen analysis runs once per temperature, side by side on the cores the status
bar names. The curves are overlaid in the probe's colour, each later temperature a shade lighter, named `V OUT · 85 °C`. The
Measurements panel shows one column per temperature, and its CSV export, the Analysis view's CSV export and the circuit
report name every run by its temperature.

**Corners.** **Step: Corners: supply and temperature** runs the usual worst-case set: the supply low, nominal and high
crossed with the temperatures. Pick the **Supply source** (empty: the first DC source) and type the **Supply values**
(empty: the source's own value and 10 % either side). Three values and three temperatures make 9 runs, each labelled
`VIN 10.8 V, -40 °C`.

The command line does the same with `--temp -40,25,85` and `--corners VIN=10.8,12,13.2` on `bspice op`, `tran`, `ac`, `dc`
and `noise`, and agents with the `temp_sweep` tool (docs/AGENT_API.md).

### Measurements

Under the plot of a transient, DC sweep, AC sweep, operating point or parameter step, the **Measurements** panel
lists named measurements with a value and, when limits are set, **PASS** or **FAIL**. It starts closed, so the plot
has the room: its header still shows the count and the PASS or FAIL badge, a click on **Measurements** opens it, and
**Add measurement** opens it with the editor. They are saved in the circuit (`measurements`), evaluated after every run, shown for every value of a parameter
step, and judged in every run of a tolerance analysis. **Export CSV** saves the table.

| Measurement | What it reads |
|---|---|
| Minimum, maximum, average, RMS, peak to peak, final value | the window From to To (the whole run when empty). Average and RMS are time-weighted |
| Value at | one time (or swept value), interpolated |
| Frequency, duty cycle | rising edges through the middle level, with 10 % hysteresis |
| Rise time, fall time | between the lower and upper threshold (default 10 % and 90 % of the step) on the first edge |
| Overshoot | percent past the final value after a step |
| Settling time | from the window start until the output stays within a band (default 2 % of the step) of its final value |
| Ripple | peak to peak after a start time: set From past the start-up |
| Delay between signals | from the first signal crossing its middle level to the second signal crossing it |
| Efficiency | average output power over average input power, in percent. Both are expressions of probe labels, for example `"Vout"*"Iout"` over `-"Vin"*"Iin"` |
| Loss | average loss of a part with a loss model, conduction and switching. Leave the part empty for all of them |
| Total harmonic distortion (THD) | the harmonics 2 up to the number set, at the fundamental (`f0`, or `fund`: a frequency, `auto`, or a signal's measured frequency; with neither, the run's own dominant tone), over the fundamental, in percent or in dB. The last `periods` whole periods of the transient, at the end of the run |
| THD plus noise (THD+N) | everything above DC except the fundamental, over the fundamental, in percent or dB, on the same window and grid. It counts higher harmonics and noise, so it is never below the THD; `bw` and `high_pass` bound the band it counts |
| Gain at, phase at | an AC result at one frequency |
| -3 dB frequency, unity-gain frequency | an AC result |
| Phase margin, gain margin | an AC result that is a loop gain. A loop whose low-frequency phase starts near 180 degrees is handled |

Rise, fall, overshoot and settling take the first and last value of the window as the two levels when the window
holds one clean step (they differ by at least half the swing). Otherwise rise and fall use the minimum and maximum, and
overshoot and settling say the window holds no single step. Start the window before the edge and end it after the
output has settled. A limit on a value that cannot be measured counts as a FAIL and the row says why.

Total harmonic distortion is a measurement: **THD** and **THD+N**. Both are period-locked at the fundamental: they
take the last whole periods of the transient at exactly `f0` and read the harmonics at multiples of it, in percent. The
fundamental is `f0` in hertz when you set it, else `fund` (a frequency such as `1k`, `auto` for the signal's own
repeating frequency (it needs at least three periods), or the name of a signal whose frequency is measured), and when
neither is set the measurement finds the run's **dominant tone** itself, so a measurement on a finished run needs no
frequency. Set the highest harmonic (`harmonics`, default 9, up to 50), how many whole periods at the end of the run form
the window (`periods`, default 1) and, when the start-up must be skipped, the settling time (`settle`, seconds after the
start before the window may open). For example, to check a 1 kHz filter output, add a **Total harmonic distortion**
measurement on `V(out)` with `f0` 1000, harmonics 9 and `max` 1 %: a sine with a 10 % third harmonic reads 10 %, while
the same sine with added tones above the ninth harmonic (0.05 V at 11 kHz and 0.03 V at 13 kHz) reads a THD near 0 and a
THD+N of 5.83 %. A new run in `bspice test` or the tolerance analysis is sized from these definitions, so it needs `f0`
(or a frequency in `fund`) before the run exists.

**The settings.**

| Setting | Default | What it does |
|---|---|---|
| `f0` | none | the fundamental in hertz. When it is absent, `fund` names the fundamental, else the run's dominant tone is used |
| `fund` | none | where the fundamental comes from when `f0` is absent: a frequency such as `1k`, `auto` for the signal's own repeating frequency, or the name of a signal of the run whose frequency is measured |
| `harmonics` | 9 | the highest harmonic `thd` sums, 1 to 50. `thdn` counts the components above it too, and its sampling guard uses it |
| `periods` | 1 | how many whole periods at the end of the run form the window |
| `settle` | none (0 s) | seconds after the start before the window may open: a start-up guard that does not move the window |
| `unit` | `%` | `%` or `dB`; `min` and `max` are read in the same unit |
| `bw` | none (the whole window) | `thdn`: the upper end of the band in hertz |
| `high_pass` | 0 Hz | `thdn`: the lower end of the band in hertz; it must be below `bw` |

**If a setting is wrong.** An absent setting keeps its default. A setting that is present but invalid is a note that
names it: the row has no value, and a limit makes it a FAIL. The notes cover `f0` zero or negative, `harmonics` 0 or 51,
`periods` 0, a negative `settle`, a unit other than `%` or `dB`, a `bw` of zero or less, a `high_pass` below zero or at
or above `bw`, a `fund` that is not a frequency, `auto` or a signal of the run, and a run with no tone or fewer than
three periods of it. A fresh run in `bspice test` or the tolerance analysis also needs `f0` or a numeric `fund` before it
can be sized, and refuses a definition with neither.

**Percent or dB.** The value is a percentage by default. Set `unit` to `dB` and the value is `20 log10` of the fraction
(0.42 % is -47.5 dB, 10 % is -20 dB), and a `min`/`max` limit is read in dB too. A distortion too low to read, or an
exactly zero one, shows -200 dB rather than minus infinity, so a dB limit still passes it.

**The THD+N band.** By default THD+N counts every non-fundamental component of the analysed window. `bw` (hertz) and
`high_pass` (hertz) bound it to a band instead: the window's mean square between the two ends, as a brickwall bin sum of
the same recorded window, over the fundamental. A 20 kHz `bw` is the audio convention; there is no default band, so a
definition written before this field reads the number it read before. The band cannot go above what the recording
resolves (half its sample count).

THD sums only the harmonics 2 to N it is asked for. THD+N counts everything except DC and the fundamental, so it
includes harmonics above N and noise. They agree on a signal whose content is only harmonics 2 to N, and THD+N is
never lower. Use THD for a harmonic limit and THD+N when noise matters. The reference decks in `verification/circuits/`
check both numbers against ngspice's own `.four` table: an ideal square reads a THD of 42.92 % over harmonics 2..9 and
47.51 % over 2..49 (the textbook 48.34 % is the infinite series), and its whole-band THD+N is that 48.34 %; a triangle
reads 12.12 %; a pure sine reads the numerical floor, and a diode-clipped sine its own real harmonics.

**The reference decks.** Four decks in `verification/circuits/` compare the THD with ngspice's own `.four` table on
the same exported transient (4 ms at a 0.5 µs step): `four_square.bsc` is an ideal 1 kHz square, `four_triangle.bsc`
a triangle, `four_sine.bsc` a pure sine and `four_clipped.bsc` a diode-clipped sine. The measurement reads:

| Deck | THD, harmonics 2..9 | THD+N, whole window |
|---|---|---|
| `four_square.bsc` | 42.916 % | 48.332 % |
| `four_triangle.bsc` | 12.059 % | 12.130 % |
| `four_sine.bsc` | 0.000 % (the numerical floor) | 0.000 % |
| `four_clipped.bsc` | 13.596 % | no reference value |

With 49 harmonics the square reads 47.513 % and the triangle 12.129 %. ngspice's `.four` table prints 42.9161 %,
47.5128 %, 12.0592 %, 12.1291 % and 13.5957 %, and 0 for the pure sine. The whole-window THD+N is the textbook infinite
odd series: 48.3426 % for the square and 12.1153 % for the triangle. A 20 Hz..20 kHz band on the square reads 45.673 %
against the odd series up to harmonic 19, 45.686 %. The banded THD+N of a pure sine has a floor of about 0.14 % (the
band power against the core's own fundamental bin); the whole-window THD+N of a perfect sine is 0.

**The grade and the harmonic table.** Each THD or THD+N result also has a one-line grade: **Good** (at least five
whole periods analysed after at least five periods of settling, a fine enough step, and the first and last half of the
window agreeing within 5 %), **Step too coarse** (the sampling makes the number read high), **Not settled** (the first
and last halves differ by more than 5 %: the circuit is still drifting), or **Too few periods** (the default one
period gives this: the number is right but the record is short for a Good). The report prints the grade and the
harmonics table under the measurement.

The FFT view's **Distortion** button shows its own THD and THD+N: it finds the strongest tone itself and applies the
window you chose, so on a noisy or non-coherent signal its numbers differ from the measurement's. The measurement is
the one with limits, and the one `bspice test` and the tolerance analysis judge. The report labels the two: the
Spectrum section's tiles say **windowed FFT**, and the measurement's own number is printed beside them as the
**coherent THD (measurement)**.

Two warnings guard the measurement. If the run ends before the window (`settle + periods / f0`), there is no value:
the row says which stop time it needs, and a **Fix** button sets Simulate's stop to it. If the transient is sampled
too coarsely for the harmonics asked (or for the THD+N floor), the value is shown with a warning that it is biased,
and a **Fix** button sets Simulate's maximum step to the value in the warning. In `bspice test` and the tolerance
analysis, a transient with no stop or step is sized from these measurements, and a saved stop that is too short is
refused with the stop to use. A run that would need more than five million points is refused with the maximum step that
fits; the step is never made coarser. In a frequency step, every run gets its own stop time and maximum step from its
frequency, so a 100 Hz to 10 kHz sweep is resolved at both ends.

### Design checks in CI

The measurements saved in a circuit can run on your build server. `bspice test` simulates each circuit, judges its
named measurements against their limits (the same PASS and FAIL as the panel) and exits with 1 when any check fails or a
circuit does not simulate, so the job goes red.

```
bspice test designs/                        # every .bsc in the folder
bspice test designs/buck.bsc --junit test-results.xml
```

It takes one file or a folder. The JUnit file has one testsuite per circuit and one test case per measurement; a
circuit that does not simulate is one error case. A failed case says
what was measured and what the limit is, for example `Vout high = 5 V, limit min 6 V, max 7 V`. Circuits with no saved
measurements are skipped, and a folder where none has any is an error,
so a typo in the path does not pass. Measurements pick the analysis: an AC measurement runs an AC sweep, a circuit
with Simulate settings runs its transient, and `--analysis op|tran|ac|dc` overrides that. THD and THD+N run a
transient; when no stop or step is saved, it is sized from the measurements, and a saved stop too short for the
Fourier window is one error naming the stop to use.

A GitHub Actions job (download the `bspice` build for Linux from the release page first):

```yaml
name: design-checks
on: [push, pull_request]
jobs:
  checks:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: ./tools/bspice test designs/ --junit test-results.xml
      - uses: actions/upload-artifact@v4
        if: always()
        with: { name: test-results, path: test-results.xml }
```

### Keep as reference

**Keep as reference** (Analysis toolbar) keeps the transient, DC sweep or AC sweep on screen. Later runs of the same
kind draw it dashed behind their own traces, and the hover readout shows the difference of each trace to it. Up to five
runs are kept at once, as Ref 1 to Ref 5, each in its own colour (traces named `Ref 2 · V out`). Each has a chip next
to the button: click it to hide or show that run, its **×** deletes it. A sixth kept run takes the place of the oldest.
Opening or starting another circuit clears them. They are not saved with the circuit. The report draws the last one shown.

Agents reach all of this with the `tolerance` and `measure` tools and the `named` result of `get_measurements`
([AGENT_API.md](AGENT_API.md#tolerance-analysis)).

### Waveform math

**Math** in the Transient plot toolbar (beside **Keep as reference**) works out new traces from the run's signals. The
number on the button is how many math traces are drawn. Click it for the **Templates** menu: A − B, A × B (power), d/dt,
Integral, FFT, Low-pass, Absolute value, RMS window, **Type an expression…** and **Show Math panel**.
A template adds a row with V(OUT) filled in: change it to the signal you want. Right-click a trace and pick **Add math…**
to start a row with that trace.

The Math panel opens under the toolbar. Each row is M1, M2 … = an expression, with its unit (V × A = W, d/dt of a
voltage = V/s), a switch to hide or show it and a bin to delete it. Signals are written V(OUT) or I(RF), other rows by
name (M1). A name with spaces works inside the brackets, `V(V3 PIN 1)`, and a probe you named INP answers to INP and
`V(INP)` (1.3.0). Functions are suggested as you type, and a row that cannot be worked out shows why in one line under it.
The **×** closes the panel and the traces stay. Click a math trace's name in the legend to open its row.

- `d/dt(x)`: the slope, per second (the engine's derivative, correct on uneven time steps).
- `integ(x)`: the area under x from the start of the run (A·s for a current).
- `avg(x)`: the average from the start of the run.
- `rms(x)`: the RMS from the start of the run. `rms(x, 1m)` is the RMS over a sliding 1 ms window.
- `dB(x)`: 20 log10 of the magnitude. A zero reads −400 dB, and the axis leaves those points out.
- `xy(a, b)`: b against a, in a pane of its own with a on the x axis, the points joined in time order.
- `FFT(x)`: the spectrum, in a pane of its own with a frequency axis, a window list and dBV or V rms.
- Also `abs`, `sqrt`, `square`, `lp(x, fc)` (first-order low-pass), `min`, `max`, `exp`, `ln`, `log10`, `pow`, `sin`, `cos`,
  `+ − × /` and `^`, and numbers with SI suffixes (`5k`, `1m`).

Each math trace gets a pane of its own. The rows are saved with the circuit and come back when it opens. A current such
as I(RF) is only in the run when the part has a current probe: place one first, or the row says the run does not have it.
The live scope has the same **Math** button and panel in its Scope tab, and its math traces update with the scope.

## 5. Models

Double-click a part (or right-click, then **Assign model…**, or **Ctrl+M**) to open the model dialog. It filters to
models that fit the part.

- **Library**: 160,784 indexed vendor models plus the `.bspart` library, with search and filters for maker and
  format. Click a row, then **Assign <name>**. The pin map and parameters are set for you.
  An IC box gets the model's LTspice symbol when LTspice is installed (desktop app); resistor networks without a
  symbol show their internal resistors in the box.
- **Quick model** (Ctrl+Shift+M): type datasheet numbers (diode Vf @ If, BJT hFE @ Ic, MOSFET Vth and Rds(on), op-amp
  GBW and slew, …), then **Apply to <part>**. The parameters are fitted. **Save as .bspart** keeps the result.
  The fitted model is renamed "<name> (fitted)", so nothing claims to be the vendor model (QA B-12).
- **Advanced**: every raw parameter of the device model.

The inspector shows the assigned model. Discrete vendor models (diodes, BJTs, MOSFETs, JFETs) run in the live view
with ngspice's equations. Subcircuit models (op-amps, regulators) run in ngspice under Simulate in the desktop app.

**Multi-pin diodes and behavioural sources in the live view** (from 1.0.0). Dual diodes, bridge rectifiers, ESD and TVS
arrays and diode arrays (BAT54C, KBP201G and nearly 2,000 more) run in the live view as the vendor's own network,
element for element, each one checked beside the vendor model in ngspice (DC of every pin pair, zero-bias AC). Before,
they loaded their pins and did not conduct. The new part type `bsrc` is SPICE's behavioural source (B, and E / G with
VALUE or TABLE) with ngspice's expression rules, so vendor networks that use one run live too. A model that still has no
live network (a few dozen use elements the live engines do not run) says which element stopped it. Op-amp stand-ins
keep their second pole and open-drain comparators switch at the vendor model's delay, so both follow Simulate more
closely ([VERIFICATION.md](VERIFICATION.md)).

**The Generic tag** (1.3.0). A vendor part runs live on a model of BetterSPICE's own: a fit to the vendor model, a logic
block with the same truth table or a model built from the datasheet. The library list, **Assign model**, the Inspector header
and the pinned live card show a tag for it:

| Tag | What it means |
|---|---|
| **Generic 0.7 %** | The largest error of the fit against the vendor model |
| **Generic** | No error is stored, or you changed a value of the part. A logic block with the same truth table reads this too |
| **Loads pins only** | The part loads its pins. Its function does not run live |
| no tag | The model runs with the vendor's own numbers, or the part has no vendor model |

Simulate runs the vendor model in the desktop app and the generic model in the web app. From 1.3.0 most kinds have a live
model: regulators, references, load switches, voltage detectors, op-amps, comparators, logic, registers, timers,
transformers, coax lines, varistors and TI current-sense amplifiers. [MODELS.md](MODELS.md#what-runs-in-the-live-view) has
the list per kind.

**Datasheet checked marks.** A model whose key figures were compared with the maker's datasheet carries a mark in the
library, the Inspector and **Assign model**: checked, or flagged with the figure that differs and the sheet's value. The
library's **Datasheet checked** chip shows only those. A flag is shown only after it was confirmed on the sheet's
page. A part checked against the maker's series datasheet (one sheet for a whole family of inductors or thermistors)
reads "Checked against the series datasheet" with the series code. A model without a mark runs, but its figures were not compared with a datasheet yet: from 1.1.0 it carries an amber **Unverified** tag on its library row, in the model dialog and in the Inspector (hover it for the reason). A model that was fixed from its datasheet carries **Corrected from datasheet**; its tooltip names the vendor file it replaced, and that file stays as the vendor wrote it. In the catalog of 1.1.0, 14,843 of the 160,784 models have a datasheet check; the others are Unverified. `bspice models info` and
the agent tool `model_info` give the same record.

**Not parts.** Helper sub-models, process cards, generic behavioural blocks and test benches that came with the vendor
libraries are no longer listed, searched or counted as parts (the catalog holds 160,784 vendor models, 1.3.0). A saved circuit that
names one still opens and runs as before.

### How Simulate runs vendor models

Simulate writes one netlist for ngspice from the circuit and the vendor libraries its parts use. From 0.8.0:

- **Several vendor libraries in one circuit.** Vendor macromodels reuse helper names with different contents (two TI
  op-amps both have a `VNSE_0` with their own noise figures). Each library now gets a namespace of its own: a
  `.subckt`, `.model`, `.param` or `.func` that an earlier library or the circuit defines differently is renamed in
  that library's lines only, and a comment in the netlist lists the renames. A circuit with one vendor model gets the
  same netlist as before. `bspice export-spice` writes the netlist Simulate runs for every circuit with a vendor model.
- **Library sections.** `.lib "file" SECTION` reads only that section of the file, as ngspice and HSPICE do.
- **LTspice OTAs and flip-flops** are converted as LTspice defines them: the source and sink current limits (`Isrc`,
  `Isink`, a default `Iout` of 10 µA), `PowerUp` and `Ioffset`. In an SR or D flip-flop, reset wins over set.
- **PSpice LAPLACE blocks** take the coefficients each instance sets, and a leading denominator coefficient of 0 runs
  the lower-order transfer function, as PSpice does. ngspice has no LAPLACE source, so the conversion runs from the start.
- **PSpice voltage-controlled switches** keep their off resistance: a 1 TΩ ROFF is 1 TΩ (it ran as 17.6 MΩ, which made
  the clamps of TI op-amps leak).
- **The operating point.** When ngspice finds the DC point only through its transient fallback, Simulate runs Newton
  iteration again from that state with every node set, so TI macromodels such as the OPA2990 land on the point PSpice
  gives. Transients, DC sweeps and AC analyses start from that point. A switching circuit with no DC point, such as the
  UC3843 boost and SEPIC examples, never settles, so the search stops after a short power-up and the run starts from 0 V
  with a note. The search never stops a run for memory: a helper run over the limit is skipped.
- **Encrypted models.** A circuit with a Cadence-encrypted model runs in PSpice for TI. Where two of its libraries
  define a subcircuit of the same name, the later part is called through a small wrapper library, so each part gets its
  own model.
- **Op-amp pins by name.** An op-amp model whose pin names give each of in+, in-, out, V+ and V- once is placed by those
  names. The MAX4091 was stored with its input on the supply pin and now buffers as it should.
- **Time and memory.** A vendor transient has the same memory limit as the CLI and MCP, and a warning while it runs
  when it heads for a big result (see *Vendor-model runs* in section 4). The mains flyback and the boost PFC examples
  run Gear from the start, because their trapezoidal run always rang and was run again with Gear.

### Key figures of a vendor model

A part with a vendor model has a **Key figures** section in the inspector, under **Model**. The same list is in the
model dialog (under the picked model's name) and on a card that opens when the pointer rests on a library row for
about half a second. It shows the figures that matter for the kind of part, with units:

- **Op-amp**: gain-bandwidth, slew rate (V/µs), open-loop gain, input offset, supply current, how far the output stays
  from each rail, a yes or no for rail-to-rail output, phase margin, output impedance and the supply it was measured on.
- **Comparator**: propagation delay, input offset against the reference, output high and low, supply current.
- **Regulator**: output voltage, dropout at the load it was measured with, quiescent current, line regulation and load
  regulation. **Reference**: voltage, dynamic resistance or line regulation, input needed.
- **MOSFET**: gate threshold, Rds(on) at Vgs = 10 V. **BJT**: hFE at 1 mA, 10 mA and 1 A, Vbe, Vce(sat), Early voltage.
  **Diode, Zener, Schottky, LED**: Vf at 1 mA to 1 A, leakage, breakdown or Zener voltage, Cj0 and Tt where the model
  card has them. **JFET**: Idss and Vgs(off). **Timer** and **logic**: frequency, duty, delay and truth-table check.

Each row has a mark that says where the number comes from:

| Mark | Meaning |
|---|---|
| bench | measured on the vendor model by BetterSPICE's test circuits (`bspice models validate`) and stored with the catalog |
| measured | the same bench, run now in the desktop app because the catalog had no stored result |
| fit | from the fitted live-view model |
| card | a parameter of the vendor model card, as written |
| sheet | from the maker's datasheet |

Where the datasheet table has the same quantity, it is printed under the model's own number ("datasheet typ 2 mV ·
max 7 mV"), so you can see how far the model is from the sheet. Hover the line to see which document it is from and
whether the number was read from the PDF or written from memory. The footer lists what the bench does not measure
(noise, PSRR, input range, hysteresis and so on). Nothing is guessed to fill a gap.

The desktop app measures a model on demand when the catalog has no result for it ("Measuring on the vendor model…").
It runs in a separate process, so the window stays usable, and the result is kept in the app's data folder. The browser
build shows what the catalog stores and says that measuring needs the desktop app. An encrypted model (TI models that
need PSpice for TI) shows the datasheet figures where the table has them and says that the model is encrypted.

Two things to know when comparing with a datasheet. Dropout, quiescent current and regulation are measured at the load
and input stated in the row (10 mA at 5 V, input 3 V above the output), not at the datasheet's 1 A. An adjustable
regulator (LM317 and similar) is measured with a divider that sets about 5 V, so its quiescent current is left out.

From a script or an agent: `bspice models info LM358 --lines`, or the `model_info` MCP tool (`bspice app model-info
LM358`), which gives the same lines and the figures with SI values. With the app open, `model_info {part: "U1"}` reads
a placed part, and `measure: true` runs the bench when the catalog has no result.

### Compare models before you assign one

In the **Library** tab of the model dialog, each row has a tick box on its left. Tick two or three models and the
right side becomes **Compare N models**:

- **Curves**, one colour per model: forward current against forward voltage for diodes, Zeners, Schottkys and LEDs.
  Drain current against gate voltage and Rds(on) against gate voltage for MOSFETs. Current gain against collector
  current for BJTs.
- **Lines** are the live-view model of each part, drawn from its fitted parameters with the SPICE device equations.
  **Dots** are the catalog's bench results, measured on the vendor model itself in ngspice. Where the two agree, the
  live view behaves like the vendor model. A model with no fitted parameters shows its dots only. A MOSFET card above level 1 has no square-law line.
- **Key figures** side by side, with the condition of each row under its name (Vf at 1 mA, hFE at 10 mA and so on).
- **Assign** on a model's line assigns it. **Remove** takes it out of the comparison and **Clear** ends it. A fourth
  tick box stays greyed until you remove one.

### Add a maker's model file

When the library has no model for your part, add the maker's file. In the model dialog (**Assign model…**), open the
**Library** tab and click **Add model file…**. Pick the SPICE model file (.lib, .mod, .sub, .cir or a .zip), with
its .asy symbol if you have it.

**Model found** shows what was read, with the file name beside **From**:

- **Pins**: the pin names, matched by name or in SPICE order. **Edit** lists each pin of the SPICE line with a choice of
  pin name. Set them to the datasheet's pinout and click **Done**. A pin name picked twice stops the add until each pin
  is picked once.
- **Model**: the model or subcircuit name and its syntax (LTspice, PSpice or SPICE). **Show text** shows the model
  text, read-only; **Hide text** closes it.
- **Symbol**: **Built-in**, or the maker's drawing when the files hold one. **Edit** picks between **Symbol from the
  maker** and **Built-in symbol**.
- **Stored**: in the part, so the circuit opens on any computer.
- Files that are not used are listed as **Left out**.
- **Live view values, from the model card**: the figures the live view uses.
- **Datasheet values**: how many are filled. **Add missing values** opens a field for each (for example Vds max, Id
  max, Rds(on) max for a MOSFET); type the datasheet's value. **Hide** closes them.

The part is saved in **My parts**, under its type's shelf. The buttons:

- **Use for** *part*: adds it and assigns it to the part the dialog was opened for.
- **Add part**: adds it to My parts only.
- **Add and place** (when no part was picked): adds it and puts one on the schematic.
- **Cancel** adds nothing.

The **My models** chip of the Library tab lists your own models of the part's type, each with **Use for** *part*.

**No model found** means the files hold no model BetterSPICE can read. Each line says what is wrong and what to do.

### How vendor models are filed

The catalog files each model under the kind of part it is. Zener and TVS diodes are filed as Zeners even when their
subcircuit holds only plain diodes. In the library, TVS families (SMAJ, SMBJ, P6KE, 1.5KE, SMF, TPSMx, Wurth WE-TVS
and others) are listed under **Protection > TVS**, ESD diodes (ESDxx, PESD) under **Protection > ESD**, and the rest
under **Diodes > Zener**. Tantalum, polymer and niobium oxide capacitor models (AVX TAJ, TPS, TCJ, NOJ) are listed
under **Passives > Capacitors**, not as diodes. Power MOSFETs whose vendor model calls an inner subcircuit (Infineon
OptiMOS, CoolMOS and CoolSiC) are listed under **Transistors > MOSFET**.

## 6. Part Wizard and `.bspart`

**Tools > Part Wizard… (Ctrl+Shift+N)** turns a datasheet into a part file in eight steps: *Part type* (132
templates with 1,310 fields in all, e.g. LDO), *Identity* (MPN, maker, datasheet), *Electrical* (min / typ / max with page numbers and test
conditions), *Pins and package*, *Thermal*, *Curves*, *Model and verify*, *Save*. It writes `<mpn>.bspart`. The browser
downloads it, and the file can go in `parts/library/`. Progress is kept if you close the wizard. The format is
described in [BSPART.md](BSPART.md). From the command line: `bspice parts new --template ldo -o my.bspart`.

**Checks while you type.** Every value is checked against its unit and range, min ≤ typ ≤ max, and against the other
fields (a continuous current above the pulsed current, a leakage at temperature below the leakage at 25 °C, a junction
to case resistance above junction to ambient). The message is a plain sentence next to the field, and the Checks card
lists them with a link to the step. Nothing you type is lost when a check fails or when you change step. A field with a
small *stored only* tag is saved in the file and shown in the part's data, but the simulation model does not read it.

**Undo.** *Undo* and *Redo* in the wizard header take back and redo changes to the part: a field, a pin row, a pasted
table, a digitized curve. Typing in one box counts as one step. Ctrl+Z works when no text box has the focus. *Open
.bspart…* on the first step opens an existing part for editing, curves included. A file made before version 1.1 opens
and saves unchanged.

**Curves.** The *Curves* step has one editor for each graph the part type has: V_F vs I_F, R_DS(on) vs gate voltage
and vs temperature, C_iss, C_oss and C_rss vs V_DS, gate charge, open-loop gain and phase vs frequency, dropout vs load,
PSRR, inductance vs current and more. An editor has four ways in:

1. *Type rows* in the x / y grid. The unit of each axis is next to the cell. Type SI prefixes (`250m`, `4.7k`, `10u`) or
   a unit (`45 mΩ`, `10 kHz`). A unit that does not fit the axis is an error, not a silent change.
2. *Paste a table*. Copy two columns from the PDF, a web page or a spreadsheet and press Ctrl+V on the grid, or press
   *Paste table from clipboard*, or open *Paste table…* and paste into the box to see how it was read before using it.
   Tabs, several spaces, semicolons and commas are understood, as are decimal commas (`2,5`), a header with units
   (`Vgs (V)  Rds(on) (mΩ)` converts mΩ to Ω), units inside the cells, and a table turned on its side (a row of x
   values over a row of y values). With more than two number columns you choose which two to use. Lines it could not
   read are listed.
3. *Digitize an image*. Paste a screenshot of the datasheet graph (Win+Shift+S, then Ctrl+V), drop an image file on
   the area, or open one. Step 1: click two known ticks on the x axis and type their values, and say whether the axis is
   linear or logarithmic. Step 2: the same for y. Step 3: click along the curve, or pick the curve's colour on the line
   and press *Trace the colour* to follow it, then remove strays with *Undo last*. *Use N points* puts up to the number of
   rows you set in the grid. The traced points are shown on the image. Digitized points are marked *read by eye* because
   a click is good to about a pixel. On a linear axis 400 pixels high that is 0.25 % of the span, and on a
   logarithmic axis of three decades over 340 pixels it is about 2 % of the value.
4. *Edit the grid*. Rows may be in any order. The file stores them sorted by x, and each x needs one y.

Each curve has a live plot with linear or logarithmic axes (the frequency graphs start logarithmic), the datasheet
page, a *read by eye* flag, a note and the test conditions printed under the graph.

**Fit to the model.** For the curves the model can use, *Fit to the model* fits the model's equation to your points,
shows the fitted parameters, draws the fitted curve as a dashed line over the points and gives the error. *Apply to the
model* writes the parameters into the part's model parameters (step 7 shows them and lets you change them). The fits are:
diode, LED and Schottky V_F vs I_F (saturation current, emission coefficient, series resistance), BJT V_BE vs I_C,
MOSFET transfer curve and R_DS(on) vs V_GS (threshold and transconductance, and the R_DS(on) fit keeps the threshold you
typed on the Electrical step), MOSFET C_oss vs V_DS (the drain junction), IGBT and JFET transfer curves, diode
capacitance vs reverse voltage, op-amp open-loop gain vs frequency (DC gain and gain-bandwidth from one pole), LDO
dropout vs load (the dropout at the rated current) and the Zener knee. A warning appears when the model is far from the points,
for example a square law against a power MOSFET at high current. The other curves are saved with the part and the
live model does not read them yet.

## 7. Symbol editor and My parts

**Tools > Symbol editor…** (Ctrl+Alt+B) opens the symbol editor: pin and graphics tools, an IC-box generator, auto-place
from a pin list and a live audit. **Tools > My parts** (Ctrl+Alt+M) opens the user library, which is also a family in the
library tree. From there you place a part, edit its symbol, remove it (two steps) or start a new symbol or part. The Part
Wizard's *Pins and package* step has an **Edit symbol…** button. An AI agent can do the same with `create_symbol`,
`create_part` and `place_part`. The symbol format is described in [SYMBOL_FORMAT.md](SYMBOL_FORMAT.md).

## 8. Import KiCad, EasyEDA Pro, LTspice, Altium, Multisim and SPICE netlists

**File > Import… (Ctrl+I)** reads:

- KiCad 6 to 10: `.kicad_sch`, `.kicad_pro` or a `.zip` of the project.
- EasyEDA Pro: `.epro`, `.epro2` or a local project `.eprj` / `.eprj2`.
- LTspice: `.asc`. Parts get the SPICE models LTspice would use (the `.model` lines on the schematic, files it
  includes, LTspice's standard libraries). Symbols come from `.asy` files next to the schematic or an installed
  LTspice. LTspice's standard symbols (resistor, capacitor, sources, diodes, transistors, op-amps ...) also work without
  LTspice, in the web app too. Vendor and custom symbols need their `.asy` file next to the schematic.
  A `.zip` of the project folder works too. In the web app, pick the schematic together with its `.asy` and `.lib`
  files (Ctrl-click several files), or drop them or the whole folder on the window. Models from included files are
  saved in the circuit, so it still runs when the `.lib` file is gone.
- Altium Designer: a `.SchDoc`, the project's `.PrjPcb` (with its sheets next to it) or a `.zip` of the project folder.
  Sheet symbols open their sheets, and nets join across sheets the way the project's net identifier scope says
  (hierarchical, flat or global). Parts keep their parameters (value, manufacturer and part numbers, footprint) and
  the simulation model the part names, with its pin map. Signal harnesses and repeated (multi-channel) sheets are not
  followed yet: the import report names each one.
- Multisim 11 to 14: `.ms11`, `.ms12`, `.ms13`, `.ms14` (a Multisim Live design exported as NI Multisim 14 too). The
  parts keep Multisim's values and SPICE models and sit where they were on the Multisim sheet. Potentiometers,
  variable parts and interactive sources come in at the setting saved in the file, switches in their default position.
  The function generator becomes a source, the oscilloscope's inputs and Multisim's probes become probes, and the
  readings Multisim saved with the probes are listed in the Import report. Multisim 10 and older and Multisim Live
  `.msjs` files are not read: open the design in Multisim 11 or newer and save it, or export a SPICE netlist.
- SPICE netlists: `.cir`, `.net`, `.sp`, `.spi`, `.spice`, `.ckt`. Every element becomes a part on a drawn schematic,
  wired part to part, with `.model`, `.subckt`, `.param` and `.include` files read and `.tran`, `.ac`, `.dc` and `.op`
  set up in the Analysis panel. Elements without a BetterSPICE part of their own (B sources, XSPICE devices) are
  drawn as a block that Simulate runs as written.

The circuit opens in a new tab. The **Import report** lists matched parts (with the rule and pin map), approximated parts
(with what was approximated), parts kept as boxes, parts not imported (with the reason), and warnings. CLI: `bspice import <file> --out x.bsc --report r.json`.

A bare resistor value from KiCad or EasyEDA, such as `500`, is 500 Ω. The three-digit marking code (`104` = 100 nF)
is read on capacitors only. An `.epro` that holds an entry over 256 MB is refused at once with a short message, before
anything is unpacked.

Real boards import and draw. Most of them do not solve a DC operating point yet, because ICs without a model leave
nets undetermined (QA B-10). Boards without a supply run at 0 V. Assign models to the important ICs, or add a
source. LTspice hierarchical blocks and digital gates come in as boxes. Altium boards come in with every sheet. ICs without a
model (MCUs, PHYs, USB hubs) are boxes with all their pins.
Details: [IMPORT.md](IMPORT.md).

## 9. Examples

Press **E** (or use the Examples menu) to browse 1,007 circuits in 40 categories: basics, filters, op-amp circuits,
switching converters, regulators, oscillators, digital, digital control, sensors, batteries, transmission lines,
logic families, data converters, PLLs, motors and more. Among them are 8 regulators built on vendor chips and 50 commonly
botched circuits, each with a note on the usual mistake. Each opens running, with probes on the signals worth watching.

The category **Vendor-chip regulators** holds complete regulators built around a real vendor controller model from the
model library (UC3843, TPS40195, TPS40210, TL431 and others), with the power stage drawn as discrete parts. They carry the tag
*needs the model library*. In the live view the four UC3843 converters run on fitted stand-ins (the `uc384x`
controller, a TL431 and an opto fitted to the vendor models), and a chip without a stand-in is left open with a message
that it is accurate-only. **Simulate** runs the vendor model in ngspice (a few minutes for a switching converter, seconds for an averaged
model). Without the Model library package Simulate stops with a message that names the file and says how to install the
library. Each sheet ends with notes (what it does, how it works, the design numbers, what to watch and a TRY item that
shows the classic mistake). From the command line `bspice tran` and `bspice ac` run such a circuit the same way.

## 10. Logic analyzer and digital control

**Alt+4** opens the Logic tab: digital channels and buses with their states. Right-click a net, then **Add to logic
analyzer…** adds a channel with a threshold. The engine checks that net against it on every step, so the channel
catches every edge it computes, however long the scope's timebase is. Programmable `ctrl` blocks (Rhai code: `init`, `step`, ADC inputs,
PWM / digital / DAC outputs) show their code in the inspector's **Code** tab. `log()` output goes to the
**Console** tab, and script errors show up as `E_SCRIPT` diagnostics with the line and column. Try
`examples/digital-control/`.

In the Logic tab, click the plot for cursor A and shift-click for cursor B. The plot shows their time difference
and frequency, and each channel's value at both. The tab scrolls and zooms in time like the scope. The wheel zooms at
the pointer and a drag pans. The window cannot go before the first sample or past the live time, and panning back to the
newest sample follows the run again (the chip reads Live or Hold). **Fit** shows the whole recording when paused, and a
double-click does the same. Drag the cursor lines to move them. The dock header has the scope's own zoom, cursor and Fit
buttons on this tab. Under the plot, the history bar has a **Go to** box and a band you drag to scroll through the
recording, running or paused. **Find** looks for a decoded value (`0x41`, `65`, `b101`, a character or text): Enter goes to
the next match, Shift+Enter to the previous one, and the matches are outlined. **Export** saves the channel edges as CSV,
and the decoded table has **Save CSV**. When there are more channels than fit, the channel rows scroll: turn the wheel
over the channel names (over the plot the wheel still zooms in time), drag the bar at the right edge or click its track,
or press the up and down arrows or Page Up and Page Down. The decoder lanes and the time axis stay where they are.

- **Decoders**: the *Decoders* button adds a UART, I2C, SPI, CAN, 1-Wire, PWM or Manchester decoder. Pick its channels (a guess from the names
  is made) and its settings. Decoded frames are drawn over the waveforms in their own lane, and *Table* lists them
  with the time, kind and value. Click a row to put the cursors on that frame. UART bytes also read as text. Errors
  (framing, parity, short byte, a clock paused mid-word) are marked in red. The UART baud rate can be set to Auto. I2C
  reads the 7-bit address, read or write, data, ACK or NACK, start, repeated start and stop. SPI decodes modes 0 to 3
  with an optional chip select. A ctrl block's own outputs show only what the master drives. To see the slave's ACK,
  add the net itself with *Add to logic analyzer*.
  - **CAN** reads one logic-level line, dominant low: a controller's RX (the bus as it reads it) or TX. It finds the
    start of frame on an idle bus, takes out the stuff bits, and reads standard (11-bit) and extended (29-bit)
    identifiers, remote frames, the length, the data bytes and the CRC, which it checks. The ACK slot reads ACK when a
    receiver drove it, so decode RX to see it: TX shows NACK there, because the sender leaves the slot recessive. Errors:
    stuff error, CRC error, form error (a delimiter or end-of-frame bit that is not recessive). Bit rate Auto finds the
    rate from the shortest pulse. Try `mcu-can-two-nodes`.
  - **1-Wire** reads the one data line: a low of 480 us or more is a reset, a low a device starts up to 300 us later
    is its presence pulse (or *No presence* when none comes), and each time slot is a bit: a low shorter than 15 us is
    a 1, longer a 0, eight of them a byte, least significant bit first. *overdrive* uses the faster timing. Try
    `one-wire-reset-presence-pulse`.
  - **PWM** lists the duty and the frequency of every period of a pulse train, from one rising edge to the next
    (falling edge with *active low*).
  - **Manchester** reads a line with a transition in the middle of every bit: a rising one is a 1 in the IEEE 802.3
    convention, a falling one in the G. E. Thomas convention (pick which). It shows the bits on one lane and words of the
    length you set on another, and marks a missing mid-bit transition as a violation. The bit rate on Auto comes from
    the shortest pulse (half a bit). Set it when every bit alternates (then all pulses are a whole bit long). Try
    `manchester-encoder-xor`.
- **Channels**: rename a channel, pick its colour or hide it. Tick several 1-bit channels and press *Group* to make a
  bus that reads as one number in hex, decimal, binary or ASCII (the format menu).
- **Measure**: period, frequency, high and low widths and duty of one channel, over the window or between the cursors.
- **Trigger**: on a rising, falling or any edge, or on a value or pattern of a channel or bus (`5`, `0x1F`, or
  `b10x1` where `x` is a bit that does not matter).
- Keys with the plot focused: **+** and **-** zoom, the left and right arrows pan, the up and down arrows scroll the
  channels, **L** live or hold, **C** clear the cursors, **T**
  table, **H** channels, **D** decoders, **M** measure, **F** next format.
- The decoders are saved in the circuit (Save keeps them, Undo takes a change back), so an example or a shared file opens with its decoded lanes. The channel names, colours and buses belong to the session.

The **Console** (Alt+5) lists `log()` lines, MCU print lines, text from USB-UART bridges and script errors. Chips
filter by level (information, warnings, errors) and by channel (Log, MCU, Serial). The search box takes words that must
all appear, `"a phrase"`, `-word` to leave lines out and `part:U1` for one part (**Ctrl+F** or **/** to focus it,
**Esc** to clear it). Identical lines in a row fold into one line with a count (*Group repeats*). Each line has its
wall clock time and its simulated time. Click a line to select the part it names. *Copy* (**Ctrl+Shift+C**) and *Save*
write the lines shown as text, **Ctrl+L** clears with Undo, and *Follow* (or **End**) keeps the newest line in view.
Scrolling up pauses it.

### Programming a microcontroller

The `mcu` part runs code you write in its **Code** tab, inside the simulated circuit. Pins are the names in your code.
Start from a template (Blink, Button steps a PWM fan, Digital PI voltage loop and others) and wire the pins it names:

```
pin BTN in pullup
pin FAN pwm 25kHz
let level = 0

on(BTN, FALLING, debounce: 20ms) {
  level = (level + 1) % 4
  duty(FAN, level / 3)
}
```

- A name becomes a pin of the chip as soon as the code uses it. `pin VOUT = PA0 analog 12bit` names the chip pin PA0
  as VOUT. On the ATmega328P, ATtiny85 and STM32F103 presets you can also use board names such as `D13` and `A0`.
- The code looks like Arduino code (`pinMode`, `digitalWrite`, `analogRead`, `delay`, `millis`, `Serial.println`,
  `fn`) and the older line statements (`LED on`, `wait 10ms`, `loop` ... `end`) still work in the same program.
- While it runs, the pins on the symbol are coloured: red high, blue low, grey floating, orange PWM with its duty,
  green analog with its volts. The **Pin map** under the editor lists them and adds any of them to the scope or the
  logic analyzer.
- Typing offers completions, pointing at a pin name shows its value now, and an error is underlined at its column with a
  "did you mean". The Language box (Auto, MCU language, Rhai) fixes the language when Auto guesses wrong.
- **Export** in the Code tab saves a program in the Arduino style as an Arduino sketch (`.ino`) or an STM32 HAL
  file (`main_app.c`) with the same pin names. It is a starting point: board pin numbers, the PWM frequency, the ADC
  and the timers are marked TODO where the chip needs a choice.
- The MCU language runs on the WASM engine and, from 0.8.0, on the JavaScript fallback too, with the same pins,
  timing, buses, messages, debugger and displays (details in [MCU_PERIPHERALS.md](MCU_PERIPHERALS.md)). `ctrl`
  blocks keep their Rhai API, and on the JavaScript fallback a Rhai program runs on a subset of Rhai that follows its
  integer and float rules.

**Debugging.** Click a line number in the Code tab gutter to set a breakpoint (an orange dot, or a hollow dot when that line
holds no statement, so it never stops). When the program reaches it, the simulation stops at that instant, the line is
highlighted and the bar says where and when. **Step** runs the next statement of this MCU (across a `wait` the circuit runs
as fast as it can until the program gets there), **Continue** runs to the next breakpoint and **Pause** stops at the next
statement. The **Variables** panel under the editor shows variables (those changed since the last stop in orange), pins,
buses and blocks. With several MCUs each has its own breakpoints, and if U2 holds the circuit, U1's bar names U2 with a
**Show U2** link. Stopping does not change the waveform.

The full reference is MCU_PERIPHERALS.md.

## 11. Working with an AI agent

Connect Claude Code through MCP ([GETTING_STARTED.md](GETTING_STARTED.md#7-connect-claude-code-mcp)). The agent
edits the same document you see, with the same operations as your own clicks.

- The top bar reads **Following AI: <name> · <what it is doing>**, and its labelled cursor moves to each part it
  touches.
- **Esc** or **Take over** stops it. Turning **Follow AI** off (Ctrl+Shift+F) keeps your view where it is while
  its edits still appear.
- **Activity** (Alt+7) logs every edit and run by `user` or `ai:<name>`. Click an entry to highlight what it
  touched. Parts last changed by an agent carry an **AI** badge in the inspector.
- Agents can also run analyses, tolerance analyses and named measurements, read waveforms, take screenshots, build reports, verify against
  ngspice, create parts and symbols, open examples and import projects ([AGENT_API.md](AGENT_API.md)).
- **The BetterSPICE skill** (from 1.0.0). `bspice mcp` serves a skill, `betterspice`, through the MCP Skills extension:
  the rules for your window (a new tab, never over your work), headless runs, numbers with units, the `.bsc` model and a
  tested recipe. Claude Code 2.1.331 or later lists it as `bspice:betterspice` and loads it when a task fits
  ([AGENT_API.md](AGENT_API.md#the-betterspice-skill-skills-over-mcp)).
- **Drawn for you, not tied with labels.** A circuit an agent builds for you is drawn with real symbols and wires. A
  circuit whose parts are joined only by net labels, near or far apart (`LABEL_TIE`, `LABEL_ROUTED`), is refused for
  your window and your files. Label sketches are fine in a scratch circuit nobody looks at, or when you ask for them.
- **Physical quantities** are signals for agents too: `@M1[rpm]` in `bspice tran --probes`, `get_waveform` and
  `measure`, and `bspice op` lists every part's readouts with their units.
- **Safe for several agents at once** (from 0.8.0). `bspice app --file` commands that edit a file hold a lock on it
  for the whole edit (waiting up to 120 s for another run), so parallel runs on one file keep every edit. An MCP
  session remembers the file text it last read or wrote and refuses to save over a file another session changed,
  naming the cause and `open_circuit` as the way on. No command writes its output over the circuit it reads
  (`export-spice x.bsc -o x.bsc` is refused with `E_FILE`). An error message cuts a long argument to 1,000 characters.
- **Time and memory budget.** A transient from the command line or MCP is estimated before it runs and refused with
  `E_MEMORY` when it would not fit (the limit is 80 % of the free memory, or `--max-memory`, `maxMemory`,
  `BSPICE_MAX_MEMORY`), with the ways out: `--max-step`, `--stop`, `--probes` (keep only the named signals, every step
  of them) or a larger limit. A watchdog stops a run that grows past the limit (`E_MEMORY`) or past `--timeout`
  (`E_TIMEOUT`), vendor-model runs in ngspice included. `--timeout` takes plain seconds, `s`, `min` or `h` (`30`, `5min`,
  `2h`), and `--max-memory` takes bytes with `k`, `meg`, `G` or `T` (`500meg`, `2G`). A bare `m` is refused, because in
  SPICE values it means milli: write `2min` or `500meg`. Every step is kept, nothing is thinned.
- **Headless placement gives the library part.** `apply` with an `add` places every library row as the library tile
  does: its variant, its pins and its catalog defaults (a zener at bv 5.075 V, an NMOS with cgs 20 pF).
- **validate catches more**: a vendor model file that is not on this computer (`E_MODEL`, naming the file and where it
  looked), a net label that looks like a slip (VCX beside VCC, the same name in another case) or a part none of whose
  pins reaches anything (`E_UNCONNECTED_PIN`), a format version other than 1 or a part without an id (`E_PARSE`), and
  absurd model values such as a diode IS over 1 A (`E_PARAM`). A file that writes its version as `1.0` opens as version 1.

## 12. Files, export and reports

- **.bsc** files are plain JSON ([ARCHITECTURE.md](ARCHITECTURE.md)). Use Ctrl+N new, Ctrl+O open, Ctrl+S save
  and Ctrl+Shift+S save as. The browser saves by download. The desktop app uses native dialogs, keeps recent
  files, and reloads a file in place when it changes on disk. A circuit dropped on the window opens as an unsaved
  copy, because a dropped file brings no path: when it has sheet files, a notice names **File > Open**,
  which finds them. Sheets kept in files of their own are read, every level, as the circuit opens, so the live view and
  Simulate run them without opening each one first. A sheet file that cannot be read, or that holds its own circuit, is
  named in Diagnostics. A sheet file is read and saved only inside the circuit's own folder or a folder in it: a path that
  leaves that folder (with `..`, a drive, or a link) is refused and named in Diagnostics.
- **Autosave:** every circuit with unsaved edits is copied (browser storage) a moment after each change. If the
  window closes or reloads before you save, the next start reopens those circuits in their own tabs, marked
  unsaved, with a note. Saving or closing a circuit drops its copy. In a browser, leaving the page with unsaved
  edits asks first.
- **File deleted or moved on disk:** when the open file disappears (another program deleted, renamed or moved it), the
  desktop app reports it ("<name> was deleted or moved on disk. The circuit is still open here and is now unsaved") and marks
  the circuit unsaved: **Save** writes it back to the same path, **Save as** puts it somewhere else. A program that saves by
  deleting and writing the file again does not raise it.
- **Big files:** a file over 1.5 MB opens under a busy note with a spinner ("Opening big.bsc (13.2 MB)…"). A
  30,000-part circuit opens in about a second.
- **Two browser tabs:** each tab of the web app keeps its own autosave copy, so a second tab never takes over the first
  one's unsaved work. Unsaved circuits left in a closed tab come back at the next start beside the stored session.
- **After a crash:** when BetterSPICE ended without closing (it crashed, it was stopped, the computer lost power, or the
  browser tab crashed), the next start asks first. **Reopen** brings back the circuits that were open, with their unsaved
  edits. **Start fresh** opens a blank sheet and keeps the unsaved copies for 7 days: **File > Recover unsaved circuits**
  reopens them in that time. After a normal close nothing is asked.
- **Export CSV** from the Analysis view writes every row of a long run in the desktop app, in pieces, so a result of
  millions of rows saves without filling memory (the desktop app asks where once). The browser viewer saves up to
  200,000 rows.
- **Editing:** four quarter turns of a selection put it back exactly where it was, values below 0.1 pF show in femto on the
  schematic, and pasting or duplicating hundreds of parts takes about a second.
- **Export image** (Ctrl+Shift+P): SVG or PNG, with print (light) / dark / as-on-screen themes, optional live
  values, diagnostics and pinned live values cards, and a filled or transparent background.
- **Generate report** (Ctrl+Shift+G) writes one self-contained HTML file that prints cleanly to PDF. See
  [Write a report](#write-a-report) below.
- **Export SPICE netlist** (Ctrl+Alt+N) saves <name>.cir (parts without a SPICE equivalent are listed in a
  comment). CLI: `bspice export-spice f.bsc -o out.cir`. From 1.1.0 the file is the deck Simulate runs: a line the run leaves
  out of model text (a `.control` block, for example) is a `* left out:` comment in it too.
  **File > Export SPICE netlist with sheets as subcircuits** (1.2.0, on only when the circuit has sheets) keeps the sheets:
  one `.subckt` per sheet and one `X` line per placed sheet, the same sheet placed twice is one definition. A part with a
  vendor model, or a sheet whose file is not loaded, is refused with the reason. CLI: `bspice export-spice f.bsc --hier`.
  From 0.7.0 the export also writes comparators, the 555 and 556 timers, regulators of every kind, LDOs, supercapacitors,
  three-terminal capacitors, ferrite beads, crystals, resonators and varistors, with the datasheet fields they carry.
  Each one is checked against ngspice. From 0.8.0 the voltage-controlled switch exports with the engine's own smooth
  law and is compared point by point. From 1.3.0 panel switches export at the position they have in the schematic. Relays, motors, self-heating thermal parts, memories and
  microcontrollers have no netlist equivalent and are still listed in the comment. For a circuit with a vendor model,
  `bspice export-spice` writes the netlist Simulate runs (see section 5). From 1.2.0
  `bspice export-spice f.bsc --hier -o out.cir` keeps the sheets instead of flattening them: one `.subckt` per sheet
  content and one `X` line per placement, with the global labels and power flags used inside a sheet as extra ports.
  Use it when another SPICE tool should read your sheets as subcircuits; flat stays the default. A circuit with a
  vendor model is refused with `--hier`, because the accurate deck it needs is flat.
- **Export EasyEDA Pro** and **Export KiCad schematic** (File menu, desktop app only) write the circuit for
  board layout: an EasyEDA Pro `.epro2` project, or a KiCad `.kicad_sch` with its `.kicad_pro` next to it (same base
  name, the pair KiCad opens). An existing `.kicad_pro` is kept. The same code runs `bspice export-easyeda` and `bspice export-kicad`. The dialog offers a
  short file name, the circuit name cut at whole words to 24 characters plus the date (`rectifier_and_ldo_2026-12-11`);
  type any name, the extension stays fixed, Enter or **Save** opens the Save dialog in the circuit's folder. **Parts**
  is the count the export draws. **Left out** says what is not written; click it for the list. KiCad lists each part it
  skips with the reason; EasyEDA lists kinds (probes, parts with no pins, rectangles), not single parts. A circuit
  the export cannot read shows the reason on one line and Save stays off.
- **Export Faust program** (File > Export Faust program (.dsp)…) writes an audio circuit as a Faust program: the
  small-signal response as second-order sections (sos), or the nonlinear circuit solved sample by sample with its pots
  as live sliders (dk), or a wave digital filter of the Faust `wdmodels.lib` library for series-parallel circuits with
  one diode port (wdf). The dialog previews the program and lets you pick the inputs, outputs, sliders and sample
  rates, and for dk the op-amps (linear or clipping at their rails), the port solver and the oversampling. CLI: `bspice export-faust f.bsc -o f.dsp`. See [docs/FAUST_EXPORT.md](FAUST_EXPORT.md).
  Using the dialog:
  1. Open the audio circuit and pick File > Export Faust program (.dsp)….
  2. Method: Auto picks dk when the circuit has diodes, transistors, pots or clipping op-amps, and sos otherwise.
     Hover each row's name for what its choices do.
  3. Inputs are the voltage sources, outputs are the voltage probes. Tick the ones the program should have; the
     defaults are the AC source and every probe that is not on a source.
  4. For dk: tick the sample rates the program should hold (one set of matrices per rate), pick Linear or Clip at
     the rails for the op-amps, and turn on oversampling (2×, 4× or 8×) when clipping gives aliases.
  5. The right pane shows the program as you change the options, with its notes under it. Long lines wrap.
  6. Copy puts the program on the clipboard; Export .dsp saves it as `<circuit name>.dsp`.
  7. Compile compiles the program in the app with the Faust compiler. Listen opens the **Faust** tab of the bottom
     dock. Play compiles the program and checks it offline for one second, then plays it with a sine, a sweep, noise,
     impulses, an audio file or **Circuit** (the circuit's own input sources), at a level in volts. The speakers
     start at −20 dB per volt and are clamped at full scale. The program's sliders move the circuit's pots, and a
     change of the circuit swaps in the new program while it plays. **Render** draws the program, rendered on the
     circuit's own sources, against the export's model and the transient analysis, with their differences. **Save
     WAV** saves the program's outputs as a 32-bit float WAV file (1.0 = 1 V).
  8. **Live** plays a microphone or an audio interface through the program, a guitar for instance. Pick the input
     and, for a two-channel interface, the channel; set the full scale in volts (the voltage the input gives at its
     loudest). The browser or the system asks once for the microphone. Use headphones: speakers near a microphone
     feed the program back into itself. The tab shows the latency and the input's peak, and says when the input
     clips. The input is released when you press Stop.
- **Share link** (File > Share link…) puts the open circuit into a web address and copies it. The circuit travels
  inside the address, after the `#`, compressed: nothing is uploaded and no server is involved. Whoever opens the
  link in a browser sees the circuit running in the [viewer](#15-the-browser-viewer-share-links-and-interactive-html),
  with the scope, the sliders and the Inspector, and installs nothing. Links open on the BetterSPICE website
  (`https://bspicesim.com/view/#c=...`), and the dialog copies the link as soon as it opens ("Copied to the
  clipboard", and **Copy link** copies it again). The dialog shows the link, its length and the viewer address it starts with. An empty **Viewer address** field means the viewer on bspicesim.com. The examples make links of roughly 1,300 to 9,000 characters before the viewer address. A link
  over 2,000 characters is marked "long": some chat apps and forums cut those. A circuit that needs more than
  60,000 characters is "too big for a link", and the dialog offers the two other ways: Interactive HTML and the
  `.bsc` file.
- **Export interactive HTML** (File > Export interactive HTML…) saves one `.html` file with the viewer, the engine
  and the circuit inside. It is about 3.7 MB, opens by double-click from disk, and works in an email attachment or on
  a forum that allows file attachments. It needs no network.


### Write a report

File, Generate report opens a short dialog. Tick the sections you want and press Generate. The file is a single HTML
page with the fonts inside it, so it opens the same offline. On screen it follows the app's theme. Printed to PDF it is
always on white paper, with a page break before each section and no plot cut by a page edge. The plots are vector
graphics, so they stay sharp at any zoom and in print.

The report covers every analysis that has been run for the circuit in this session. Each one gets its own section:

1. **Summary.** The circuit name, the date, the BetterSPICE version and the engine. A table of every named measurement
   with its value, its limits and PASS or FAIL. Five verdicts in plain words with their numbers: all measurements pass,
   a distortion verdict when the circuit has a THD or THD+N measurement (its coherent value and grade), the tolerance
   yield, no overstress, derating (every rated part under the limit, or the count over it), and no convergence aids
   needed. A THD or THD+N row prints its harmonic table with the grade under the measurement table.
2. **Schematic and parts.** The schematic picture. The part list with values, tolerances, the model (vendor or generic,
   with its source) and the ratings that are set. The operating point of each part (voltage, current, power) against its
   ratings, with the margin in percent. A margin under 20 percent reads LOW MARGIN, below zero reads OVER.
3. **Derating and smoke.** Every non-ground part against every rating its kind carries, with the worst peak over the run
   as a percent of the rating and PASS, DERATE or SMOKE at the derating limit (80 percent by default). The parts with no
   rating and the ones not checked are named below the table. The ratings are in [DEVICES.md](DEVICES.md#ratings-and-the-derating-report).
4. **Transient.** One plot per probe, the statistics of each signal, the named measurements, and the kept reference run
   drawn dashed behind the plot of the same signal.
5. **AC.** The Bode plots with the -3 dB points marked. For a loop gain, the 0 dB crossing, the phase margin and the gain
   margin. Gain and phase at each decade and at the frequencies your measurements name. A response counts as a loop gain
   when it has more than 20 dB of gain at the start and crosses 0 dB, or when you defined a phase margin, gain margin or
   unity-gain measurement, or when the AC setup has `"loop": true`.
6. **DC sweep and operating point.** The operating point tables, and the DC sweep as a plot and a table.
7. **Parameter step.** The curves of every step overlaid on one plot per signal, and the measurements of each step in a
   table. A temperature step or the corners name each run by its temperature and supply value. A step of a source's
   frequency (`freq`, or `period` as 1/period) sizes every run's transient from the stepped frequency when no transient
   is saved, and the table shows the stop time and maximum step used for each value; the THD definitions follow the
   stepped frequency.
8. **Tolerance.** The cloud of runs behind the nominal curve, a histogram of each measurement with its limits, the yield,
   the sensitivity bars, the statistics table, the toleranced parts, the seed and the number of runs. The same seed gives
   the same runs as in the app and in the command line.
9. **Spectrum.** The FFT of a probe with the window used, the harmonics table, and the windowed FFT's THD and THD+N
   (labelled "windowed FFT"), SNR, SINAD, SFDR and ENOB. When the circuit has a THD or THD+N measurement, the
   measurement's own coherent number is printed beside them as the coherent THD (measurement), so the two views are
   never two unlabelled numbers. The FFT numbers come from the engine's Fourier core (`bs_engine::fourier`, the one the
   `.four` analysis and the WASM `fourier(...)` export use); the live FFT tab still runs its own TypeScript copy until it
   calls that export.
10. **Diagnostics and run notes.** Every warning and error with its fix, the notes of the convergence doctor, and the
    settings used (integration method, tolerances, step sizes, seed) so the result can be reproduced.
11. **Appendix.** The SPICE netlist, the simulation settings saved in the file, and the verification status of the device
    models used.

**Which analyses are included.** In the app, a section is made from the analyses you have run in the session. A selected
section with no result carries a short note that it was not run. Tick **Run what is missing** to run those analyses for the report, with
the setup saved in the circuit (Simulate, Setup) or with defaults when it has none. A transient with a saved THD or
THD+N measurement and no Simulate settings is sized from that measurement (4 ms and 1.25 µs at 1 kHz, one period); a
saved stop and maximum step are used as saved, and the Diagnostics section warns when they are too short or too coarse.
The command line and the agent tool
have no session, so they include the analyses the circuit file has a setup for (`sim.simulate`, `sim.ac`, `sim.dc`,
`sim.step`, `sim.tol`, `sim.fft`) and run the others only with `--run-missing`.

**The command line and agents.**

```
bspice report f.bsc --html out.html
bspice report f.bsc --sections summary,tol,spectrum --window blackmanharris --run-missing --theme light
bspice report f.bsc --sections derate --limit 90 --run-missing --html out.html
bspice derate f.bsc --limit 80 --json
bspice derate f.bsc --op --html derating.html
bspice app get-report --sections tol --sections spectrum --out out.html
```

`--sections` takes any of `summary, parts, derate, tran, ac, dc, step, tol, failure, spectrum, diagnostics, appendix`. `--theme`
is `auto` (the default, the viewer's own colours), `dark` or `light`. `--fft` names the probe for the spectrum and
`--window` is `hann`, `hamming`, `blackman`, `blackmanharris`, `flattop` or `rect`. The `get_report` tool takes the
same options as `sections`, `runMissing`, `theme`, `fftProbe` and `fftWindow`, and `limit` for the derating section.

**Derating.** `bspice derate` writes the Derating and smoke table as text, as JSON (`--json`) or as one self-contained
HTML page (`--html`); the `get_derating` agent tool returns the same report object, and `bspice derate --op` judges the
operating point alone. Each part is judged on its worst peak over the run, as a percent of each rating its kind
carries: over 100 percent of a rating is a smoke, over the derating limit but not over the rating a derate, and
exactly 100 percent is not a smoke (at the default 80 percent limit it is a derate). The limit is 80 percent of every
rating by default; `--limit` (MCP `limit`, report `--limit`) sets it, over 0 and at most 1000. Every non-ground part
is listed, so a part with no rating its kind uses reads NO RATING and a bypassed one NOT CHECKED. The report's
derating section uses the circuit's transient when it has one (Simulate settings or a probe); `--run-missing` runs one
with default settings.

**Notes.** The tolerance section needs parts with a tolerance. Resistors (1 percent), capacitors (10 percent) and inductors
(20 percent) have one by default. Measurements without limits cannot fail, so a circuit with none gets no yield. The
overstress and derating verdicts can only judge parts that have a rating, so set ratings in the Inspector (see
[DEVICES.md](DEVICES.md#ratings-and-the-derating-report)); a part with no rating is listed as NO RATING rather than
left out.

## 13. Verification

Every exact-class device (R, C, L, sources, switch, diode, BJT, MOSFET level 1, JFET, controlled sources,
transformer) is compared with ngspice-47 on the same netlist: `bspice verify verification/circuits --html
verification/report.html`. The report has overlay plots (ours solid, ngspice dashed) and an error table. The
verify run also puts the logic parts (gates, flip-flops, latches, counters) through ngspice, and compares an inductor's current with its
parallel Rp and Cp included. The current result (1.2.0, 12 December 2026) is 462 of 462 circuits, 865 of 865 analyses and 5,818 of 5,818
signals within tolerance (4,698 against ngspice, 1,120 against a closed form or a datasheet window). From 1.0.0, 17 circuits
check every kind and variation of signal source against ngspice: sine phase, delay and damping, EXP, SFFM, AM, PWL,
pulse shapes, noise and the DC sweep of each. The 74 parameter circuits in `verification/params` (117 analyses, 417 signals) all pass.
`bspice verify examples --all` compares the examples whose parts are exact-class point by point: 239 of the 1,002 examples in the 1.2.0 run (566 analyses, 4,224 signals), all pass. Approximate-class blocks
(power blocks, controller ICs, op-amp macromodels) are marked "approximate" in reports.

A comparison fails only when ngspice can simulate the part and the results disagree. Parts ngspice cannot simulate (the
MCU, ctrl scripts, behavioural blocks) are not comparable: 162 of the 438 circuits check them on BetterSPICE's own result
against a closed form or a datasheet window instead, and the run's note names them. A run that compares nothing says SKIP
with the reason, never a pass. Details: [VERIFICATION.md](VERIFICATION.md).

**The beta test suite.** One runner, `python tools/test/run_tier.py quick | prerelease | weekly`, checks a build before a
release: verify, the parameter circuits, the live view against Simulate and the native engine against WASM, about 1,100
checks in the real app with screenshot baselines, edge cases and fuzzers for the command line, MCP and the file readers,
the update path, and the Rust and UI test suites. A skip is never counted as a pass. See
[tools/test/README.md](../tools/test/README.md).

**Comparison with ngspice and LTspice.** The [comparison page](ROBUSTNESS.md) counts how often each simulator reads a netlist and
runs it to the end. The same 1,061 analyses (271 verification circuits and 193 example circuits) went through BetterSPICE
and ngspice 47 on 16 November 2026. BetterSPICE ran 1,060 to the end with its convergence rescue switched off
(`--rescue off` on the `bspice op`, `tran`, `ac` and `dc` runs) and all 1,061 with it on. ngspice did not finish 8. LTspice 26.1.1 was not run again: its column
holds the runs of 8 November 2026 for the 678 analyses whose netlist has not changed since, and it could not read 3 of them.
The page also gives agreement within the strict point-by-point rule of `bspice verify` without its refinements (929 of
1,052 against ngspice, 420 of 672 for LTspice), and median run times. The tool and its results are in `tools/robustness/`.

## 14. Transmission lines, PCB traces and cables

The library's **Transmission lines** group places a line with controlled impedance: *Ideal line* (you type Z0 and
the delay or length), *PCB trace (microstrip / stripline / coplanar waveguide)*, *Wire over ground*, *Wire pair*,
*Coax cable*, *Twisted pair*, and **Differential pair** (PCB microstrip or stripline, twisted pair, parallel wires,
ideal). Pins: A+ / A− at one end, B+ / B− at the other (A− and B− are the reference conductor: ground plane,
shield or the return wire). A pair has A1, A2, B1, B2 and refA / refB.

- **Type the geometry.** Select the line: the inspector shows *Cross section* (switch it any time), the length and
  the dimensions of that cross section: for a trace the width, dielectric height, copper thickness, εr and loss tangent, for a wire the diameter, height or spacing and insulation, for coax the inner / outer diameter. Values take SI suffixes: `3m` = 3 mm,
  `35u` = 35 µm, `10mil`. *Copper weight* sets the thickness from oz, *Wire gauge* the diameter from AWG.
- **See the impedance live.** Under the cross section a summary shows Z0, the delay and the loss (pair: Zdiff,
  Zcm, delay). The *Computed* list below the fields adds εeff, velocity factor, delay per metre, L and C per metre,
  the loop resistance and the loss at the loss-fit frequency, and warns when a dimension is outside a formula's
  range. Everything updates as you type, and the running simulation follows.
- **Watch the reflections.** Terminate the far end with anything: an open end doubles the wave, a short inverts
  it, a resistor reflects Γ = (ZL − Z0)/(ZL + Z0). The reflection reaches the source after the round trip. A
  differential pair carries an even and an odd mode with their own impedance and speed: Zdiff = 2 Zodd,
  Zcm = Zeven / 2, and an unbalanced termination converts one mode into the other.
- **Losses** come from the copper resistance (DC exact, skin effect fitted at *Loss fit frequency*) and the
  dielectric loss tangent. *Sections* (0 = automatic) sets how finely the transient lumps them. AC analysis uses
  the exact frequency-dependent line (quarter-wave stubs, cable roll-off).
- Examples: *Transmission lines*: unmatched loads, series and parallel termination, a PCB trace ringing into a
  CMOS input, 50 m of RG-58, an LVDS pair with right and wrong termination, a quarter-wave stub.
- Command line: `bspice tline-calc microstrip w=3m h=1.6m er=4.5 len=0.1` prints the same numbers as JSON
  (`--diff` for pairs, `bspice tline-calc board.bsc --part T1` for a part in a circuit).

Formulas, parameters and the model: [DEVICES_EXT.md](DEVICES_EXT.md) section B16.

## 15. The browser viewer, share links and interactive HTML

The viewer is a second build of the same UI for people who only need to look at a circuit and play with it. It runs in
any current browser, as plain static files. Share links open it on https://bspicesim.com/view/, Interactive HTML
carries it inside one file, and the website's **Try it** page (https://bspicesim.com/try.html) and home page run it
as a simplified live demo with example circuits. It has the schematic canvas, the live scope (the Scope, FFT, Logic, Console,
Diagnostics and Modules tabs), **Run / Pause**, step, restart, the **Timebase**, and the Inspector. It leaves out what needs the
desktop app: the file system, the part library, the AI agent connection, updates, the accurate (ngspice) Simulate and the
AC sweep. It runs the WASM engine, and where the browser cannot load it, the JavaScript fallback, which runs every part
type (section 3).

**What a viewer user can do**

- Open a share link (`…#c=<circuit>`), or an `.bsc` file with **Open file**, or drop a file on the page. Another
  site's file can be opened with `…#u=<address of the .bsc file>` when that site allows it (it must send
  `Access-Control-Allow-Origin`, or sit on the same host as the viewer).
- Change values with the Inspector fields and their sliders, move parts, change the timebase. Draw wires with the Wire
  button or **W** (or drag from a pin), delete with the bin button or **Del**, undo and redo with **Ctrl+Z** and
  **Ctrl+Y**. The toolbar has **Select**, **Wire**, **Delete**, **Undo** and **Redo** buttons beside **Run / Pause**,
  step and restart, then **Fit** and **Inspector**. All of it stays in the window. **Revert edits** opens the circuit again as it arrived, and reloading the page does the same. Nothing is
  saved or sent anywhere.
- Press **Space** or **Ctrl+R** to run or pause.
- On a phone or tablet: in a web page (the website demo, or `?embed`) one finger scrolls the page (a swipe over the
  circuit says "Use two fingers to move or zoom the circuit"), two fingers move and zoom the circuit, and a tap is a
  click. In its own tab (a share link, an Interactive HTML file) one finger on a part, pin or wire moves it or draws a
  wire, and with the Wire tool on every finger draws. Two fingers move and zoom. A phone held upright in a web page
  gets one row of icon buttons (run, select, wire, delete, undo, redo, fit), and a phone on its side gets a side-by-side
  layout. A small window opens zoomed to the circuit itself.
- The Inspector fills its column and scrolls to its last field. On a small screen it opens over the scope while a part
  is selected, with its title and close button kept at the top.

**Vendor models.** The viewer does not carry the vendor model library (the `catalog` folder is not shipped with it). A
part with a vendor model runs in the viewer only when its live-view equivalent is stored in the circuit (BetterSPICE
adds it when it opens a circuit that uses the model, and it goes into the saved file and into share links). Other vendor parts run as generic devices or not at
all, and the viewer says which parts at the top of the canvas. Share does the same check and warns the sender.

**Where the viewer lives.** Links start with the viewer address, one setting. The default is the viewer on the BetterSPICE website
(`https://bspicesim.com/view/`), so a link opens for anyone with a web browser. To use your own copy of the viewer instead, type it in the Share dialog (it is kept
in the browser as `bs.viewerUrl`), or build the app with `VITE_VIEWER_URL=https://example.org/view`.

**Building and hosting it.** In `ui/`: `npm run build:viewer` writes `ui/dist-viewer/`. That folder is the whole viewer:
`index.html`, an `assets` folder and `viewer-single.html` (the template Export interactive HTML fills). It uses relative
paths, so it works from any folder of any static host: GitHub Pages from a public repository, Netlify, Cloudflare Pages,
an S3 bucket or an ordinary web server. No server code runs. Serve `.wasm` files as `application/wasm` (most hosts do). To have the
desktop app and the browser app carry the template, run `npm run build:viewer` before `npm run build`: the build then
copies it to `dist/viewer/single.html`.

**Privacy.** The link holds the circuit after the `#`. Browsers do not send that part to the host. The viewer loads no
outside fonts, scripts or analytics.

### The web app (app.bspicesim.com)

**https://app.bspicesim.com** is the whole editor in a browser tab, free, with nothing to install: the library, the
Inspector, the live view, Simulate and the analyses on the built-in engine (WebAssembly), the calculators, the examples,
import, export, reports, share links and Help > Report a problem. What needs the desktop app: ngspice and PSpice for
vendor subcircuits (the web app lists every model and runs the parts that carry a Generic tag on our own models), the native live engine for heavy boards, native
Open and Save (the web app uses the browser's file picker and downloads), recent files, file associations, reloading a
file changed on disk, the agent connection on port 47800 (the web app has **Help > Connect Claude…** instead) and
updates (a tab says when a newer build is published and reloads without losing unsaved work).

- **Short links.** File > Share link in the web app keeps a copy of the circuit on the BetterSPICE server and gives a
  short link, which opens the circuit in the full app. Each link is kept for a year. **Your short links** in the Share
  dialog lists the links this browser made, each with **Delete** (asked once more): a deleted link stops opening for
  everyone who has it. Deleting needs the key this browser kept, so clearing the site's data loses the way to delete
  them. Another Cloudflare location may serve a cached copy for up to a day ([PRIVACY.md](PRIVACY.md)).
- **A phone-wide window** (under 640 px) says "This screen is too narrow for the editor" and offers the viewer, which
  runs the circuit live and lets you change values and move parts, or the editor anyway. The choice is kept for the tab.
- **Two tabs** each keep their own unsaved work (section 12).
- **After a crash** of the tab, the next start asks the same Reopen or Start fresh question as the desktop app.

## 16. Calculators

**Tools > Calculators…** (**Ctrl+Shift+C**, from anywhere in the app) opens a picker with a search box. Type a word
("filter", "led", "via", "dB") and press Enter to open that calculator. The last three you used are under *Recent*, and
**1**, **2** and **3** open them from an empty box. With parts selected, the picker lists the calculators that fit them
first, with their values already filled in. **Tools > Calculator window** opens the window with all calculators in a
list on the left, a search box, and the overview of every calculator. A part's right-click menu has **Calculate…**, and
Ctrl+K lists each one as "Calculator: name".

There are 17 calculators in four groups, each with a Simple and an Advanced view.

| Group | Calculators |
|---|---|
| Circuit | Voltage divider, Low pass / high pass filter, LC resonance and Q, Reactance, Time constant, Attenuator pads |
| Parts | LED resistor, Op-amp gain, 555 timer, Buck and boost stage, Crystal load capacitors, Heatsink and junction |
| PCB | Trace current and width, Via current and parasitics, Trace impedance, Wire gauge and fusing |
| Units | dB and unit converter |

**Simple and Advanced.** Each calculator has two views, switched with the two large buttons beside its title.
**Simple** is the calculator described below: the main values, one set of results and a plot. **Advanced** is the full
design view: the operating range with its corners, tolerance and temperature, checks with their margin (a green tick,
an amber warning or a red cross, and the margin beside it), the parts to order with the ratings they need, warnings that
give the fact, the number and the fix, and plots over the whole range. In the window the Advanced view is split into
tabs (for the buck and boost stage: Design, Inductor, Capacitors, Losses and heat, Power stage response, Frequency,
Verify in simulation), and a dot on each tab shows whether its checks pass. A value typed in one view is the same in
the other. The window remembers which view each calculator was in.

**Full screen.** **F11**, or the **Full screen** button in the window's top bar, gives the calculator window the whole
screen: the calculator list folds to a column of icons and the Advanced view shows every section at once, with no
scrolling of the page (a card with more rows scrolls inside). F11 or **Window** goes back.
In a window narrower than 820 px (a phone, a small window, the calculators on the website) there is no full screen:
the button is not shown, the calculator already fills the window in one column, the Advanced view puts its inputs over
its results, and its sections take their own height while the page scrolls.

**Verify in simulation.** The last tab of every Advanced view places the calculator's circuit and runs it: corners
side by side, a step, a Monte Carlo or worst-case tolerance run, noise, or an AC sweep, with measurements whose pass
limits are the calculator's own numbers. A row the simulator cannot check shows the reason.

**Parts from the library.** The buck and boost stage picks its inductor and its regulator, and the op-amp gain stage its
op-amp, from the model library. **Inductor from library**, **Regulator from library** and **Op-amp from library** open a
picker: filters set from the design, a ranked list in which every row is the whole design worked out with that part
(ranked by the figure that matters: inductor loss and saturation margin, total loss, worst-case DC error), a sheet of
the selected part with the source of every figure (*model*: read from the vendor model, *datasheet*, *header*, *est.*),
and **Use this part**, which fills the calculator's fields and runs every check again. **Place with this model** places
the vendor part in the circuit. A figure the catalog does not have shows *not in catalog* and is never guessed.

**One calculator.** The left card holds the inputs. A field that can be worked out has a small **SOLVE** label above its
box (a tooltip says *Work this value out from the others*). Press it on the value you want to find, the label then reads
**SOLVED** and the others stay as you typed them. A field that can read a selected part or a measured value of the running
circuit has a second small label beside it that says what it reads (for example a selected resistor's value), and a click
copies that value in. Values take SI prefixes and units, and engineering forms: `4k7`, `10k`, `1.5M`, `4R7`, and the
unit letter as the decimal point (`3V3` is 3.3 V). A number with no unit is in the unit the field's menu shows. A number
written with its prefix or base unit is that value whatever the menu shows (`4k7` or `470Ω` in a field shown in kΩ is
4.7 kΩ or 470 Ω), and so is a number written with one of the menu's units (`10mil`, `1in`, `3cm`, `1oz`), and the menu
switches to it. Text that is not a number, or an emptied field, puts back the value the field had before. **Reset to the
defaults** clears the card. The right side shows the
formulas, the result tiles, warnings in amber (a value outside the range of the method) and plain notes, then drawings
of the circuit, the board or the curve. **Copy values** puts the inputs and results on the clipboard as text.

**Buttons that act on the circuit.** The primary button places the circuit the calculator worked out, drawn with
library symbols and wires, a source and probes, at a free spot in the view, and runs the analysis that checks it (AC,
transient, DC or the live view). The chip *Results checked by the simulator* marks a calculator whose result is checked
this way. The placed circuit is one undo step, and its part names and net names are changed (V1 to V2, OUT to OUT2)
when the open circuit already uses them. **Apply to the selected ...** writes the result into the parts you have
selected, also one undo step.

**The voltage divider.** **Mode** at the top of the card picks one of two. **Solve for any value**, the default, has
Vs, R1, R2 and Vout, each with a **SOLVE** label: press it on the unknown and fill in the other three. The results are
Vout, the ratio Vout / Vs, the divider current, the power in R1 and in R2, the output (Thevenin) resistance R1 ∥ R2 and
the total power. A solved R1 or R2 names the nearest E24 and E96 values. **Load on the output** set to **Resistor**
adds a load across R2 that counts in every result, and the output with no load and the power in the load are shown
beside them, with a warning when the load is heavy. Impossible inputs (Vout at or above Vs, a negative value, a zero
resistor, a load that makes the output unreachable) give a plain message and no results. A plot shows the output against
R2. **Pick from a series** is the mode of earlier versions: the best E12, E24 or E96 pairs for an output, ranked by the
error they really give, in a table. Both modes have **Place and run live**, **Place and check the operating point** and
**Apply to selected resistors**. With two resistors selected the calculator opens in Solve mode with R1 from the first
and R2 from the second.

**The PCB calculators.**

- *Trace current and width*: IPC-2221 or IPC-2152, outer or inner layer, copper weight, temperature rise. Solves the
  width or the current, and gives resistance, voltage drop, loss and trace temperature. IPC-2152 counts the board
  thickness and the distance to a copper plane under the trace (a plane 0.2 mm below lets a trace carry about twice the
  current for the same rise). It can add the trace as a resistor in series with the selected wire.
- *Via current and parasitics*: resistance, inductance, capacitance, thermal resistance, current and the number of vias
  a current needs. It can add the via's R and L in series.
- *Trace impedance*: microstrip, buried microstrip, stripline and the differential pairs, with the delay per length and
  the width for a target impedance. The differential figures come from the same coupled-line model the simulator's
  line parts use, so the calculator and a placed line agree. It can place a transmission-line test circuit, or apply Z0
  and delay to a selected line part.
- *Wire gauge and fusing*: AWG or mm², resistance, drop, the current the wire carries in still air from a heat balance
  of the conductor and its insulation (insulation class and wall thickness), and the Onderdonk and Preece fusing limits.

The methods and sources are named at the bottom of each calculator. The Overview page of the window shows every calculator as a card with a one-line description, the list on the left filters as you type, and a *Related* column on the right links to the calculators that go with the one you are in.
