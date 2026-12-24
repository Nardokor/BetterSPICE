// "What's new": the new features of each version, shown once on the first start after the version changed
// (WhatsNewDialog.tsx), and from Help > What's new. Newest version first. Plain English, one short sentence or two per item.
// A version without an entry here (a patch release) shows nothing and is only remembered as seen.

export interface WhatsNewItem { title: string; text: string }
export interface Release { version: string; items: WhatsNewItem[] }

export const WHATS_NEW: Release[] = [
  {
    version: '1.3.0',
    items: [
      { title: "More vendor models live", text: "150,957 of 160,527 catalog models run live, up from 128,613. Simulate still runs the vendor model." },
      { title: "Encrypted models live", text: "Most encrypted regulators, converters and eFuses run live on the figures of their datasheet." },
      { title: "Vendor models in Simulate", text: "Model cards with a multiplier, LTspice ideal diodes and BSIM3 MOSFETs run as the vendor wrote them." },
      { title: "Transistor size in Simulate", text: "A MOSFET, transistor or diode with a model card runs with its own width, length and area." },
      { title: "Your own subcircuits", text: "In LTspice, KiCad and Altium schematics, they connect by the pin map of their symbol." },
      { title: "Operating point", text: "More circuits start live, also with the supply pins of an op-amp still open." },
      { title: "Loss model", text: "A MOSFET, IGBT or diode adds up its own losses. Set Loss model to Yes and copy the energies from the datasheet." },
      { title: "Play a Faust program", text: "File > Export Faust program > Listen plays your audio circuit. Move a pot in the schematic and the sound follows." },
      { title: "Faust at any level", text: "An exported diode clipper follows the circuit at any input level, with fewer solver steps." },
      { title: "German, Japanese, Polish and Turkish", text: "The Languages menu has four more languages, next to Chinese (Simplified)." },
      { title: "Energy flow from rails", text: "A wire from a power flag, a net label or a sheet port shows its current and its energy." },
      { title: "Install for everyone", text: "The Windows setup asks Just me or Everyone on this PC. The app updates both." },
      { title: "Generic tag", text: "A part on a generic model shows a tag with its error against the vendor model." },
      { title: "Vendor parts in the browser", text: "The web app lists the whole catalog. A part with a Generic tag runs there, live and in Simulate." },
      { title: "Live view equals Simulate", text: "The live view uses the integration method of the Simulation setup, Gear included." },
      { title: "Report from the command line", text: "bspice report-problem and the MCP tool report_problem send a problem report. You see it before it is sent." },
      { title: "Probe names in Math", text: "V(V3 PIN 1) reads a probe name with spaces. A probe named INP answers to INP and V(INP)." },
      { title: "Switches in Simulate", text: "Panel switches run in Simulate at the position they have in the schematic." },
      { title: "Guitar pedals", text: "New examples: a RAT distortion, a Bad Monkey overdrive and a Harmonic Percolator fuzz." },
    ],
  },
  {
    version: '1.2.0',
    items: [
      { title: "BetterSPICE in Claude", text: "bspice mcp shows the schematic and the plot as a card in the Claude chat. Open in BetterSPICE continues there." },
      { title: "THD tab", text: "Simulation setup has a THD tab next to FFT, with Spectrum, Harmonics and Sweeps views. THD and THD+N are also measurements." },
      { title: "Model import", text: "Assign model > Add model file opens a Model found card. Edit the text, pins and symbol, then add it." },
      { title: "Failure estimate", text: "A Failure estimate tab gives the chance a measurement leaves its limits. Fail this part tries a fault live." },
      { title: "Derating", text: "Analysis > Derating lists every rated part as a percent of its rating. The report has a Derating and smoke section." },
      { title: "Floating inputs", text: "A warning for an input nothing sets. The part shows in2 floating, and Add pull-down in Diagnostics fixes it." },
      { title: "Transfer function and sensitivity", text: "Analysis > Transfer function (.tf) and Sensitivity (.sens) give the DC gain, the resistances and the parts that move an output." },
      { title: "Waveform math", text: "The Math button in the Transient plot and live scope takes templates and functions such as ddt and integ." },
      { title: "Wheel step", text: "The mouse wheel changes any number. Shift is fine, Alt is x10." },
      { title: "KiCad and EasyEDA export", text: "bspice export-kicad and export-easyeda write a KiCad or EasyEDA Pro project. File > Export bill of materials writes the BOM." },
      { title: "Export Faust", text: "File > Export Faust program writes an audio circuit as a Faust plugin. Linear, nonlinear or wave digital, with pots as sliders." },
      { title: "Language packs", text: "The app speaks Chinese (Simplified). Languages > Manage language packs edits a pack, makes a new one and checks what is missing." },
      { title: "Symbol assign", text: "Assign model gives a placed part the LTspice symbol of its model. One undo step, and the wires follow the pins." },
    ],
  },
  {
    version: '1.1.0',
    items: [
      { title: "Suggest a feature", text: "Help > Suggest a feature sends what you would like to the developer, with up to 3 pictures. You see everything before you press Send." },
      { title: "Datasheet status on every model", text: "Models not yet checked against their datasheet carry an amber Unverified tag. Models fixed from their datasheet show Corrected from datasheet in the library." },
      { title: "Updated model library", text: "Thousands more models checked against their maker's datasheet, and the ones that disagreed corrected. The vendor's original files stay as they were." },
      { title: "Live view speed you can trust", text: "The toolbar and status bar show how fast the live view really runs and the step it actually takes." },
      { title: "Safer SPICE runs", text: "Only reviewed lines from circuit and model files reach ngspice. Lines that could read files or start programs are left out, with a warning that names them." },
      { title: "Exported netlist matches Simulate", text: "File > Export SPICE netlist writes the same deck Simulate runs." },
      { title: "ngspice help for your system", text: "If ngspice is missing, the message gives the fix for Windows, macOS or your Linux." },
      { title: "Fixes", text: "Simulate in the web app no longer fails on long runs, the live view stops offering false start-up kicks, vendor counter models load again, and Save As never writes over another design." },
    ],
  },
  {
    version: '1.0.0',
    items: [
      { title: "Report a problem to the developer", text: "Help > Report a problem sends what happened, with the version and the diagnostics, to the developer. You see every field before you press Send. The circuit, a picture of the schematic and your address go only when you tick them." },
      { title: "Probe a motor's speed", text: "A motor's speed and angle, a relay's armature, a thermistor's temperature and the other physical quantities of a part are signals now. Right-click the part, choose Probe a physical quantity, and plot it in its own unit on the scope and in Simulate." },
      { title: "Duty cycle in %", text: "Pulse sources have a Duty cycle field and slider under the pulse width, and their labels show the duty. Gate drivers, PWM controllers, LED drivers and H-bridges show the duty and the period they switch at." },
      { title: "More vendor models in the live view", text: "Nearly 2,000 dual diodes, bridge rectifiers and diode arrays now conduct in the live view as the vendor's own network, and behavioural sources (SPICE B, E and G VALUE) run there too. Op-amp and comparator stand-ins follow their vendor models more closely." },
      { title: "Nothing to run on an empty schematic", text: "Run and Simulate stay off until you place a part. In the live view an oscillator that sits exactly balanced gets the same 5 µV start-up kick as in Simulate." },
      { title: "Back after a crash or an update", text: "After BetterSPICE ended without closing, the next start asks whether to reopen your circuits or start fresh, and File > Recover unsaved circuits keeps the copies for 7 days. After an update the Updates dialog shows how to go back to the version before." },
      { title: "Datasheet checked marks", text: "Models compared with their maker's datasheet carry a mark in the library and the Inspector, with a Datasheet checked filter. Helper models and process cards that are not parts left the library, which holds 160,784 models." },
      { title: "More than 80 fixes", text: "A bug hunt and a code review fixed more than 80 problems, among them values like 4k7 read as 4.7 kΩ, pulse sources written with ngspice's names, the gain margin of a conditionally stable loop and freezes in the via and LED calculators." },
    ],
  },
  {
    version: '0.9.0',
    items: [
      { title: "Bypass a part", text: "Leave a part out of the simulation without deleting it: Ctrl+Shift+D, the right-click menu or the Inspector's Simulation row. Open is the part not fitted, short is a wire between its two pins. It stays in the drawing, faint and hatched, and every analysis leaves it out." },
      { title: "Temperature sweep and corners", text: "Parameter step (Shift+F7) can step the circuit temperature, for example -40, 25 and 85 °C, or run the worst-case corners of supply low, nominal and high at each temperature. The runs are overlaid one shade per run, labelled like VIN 10.8 V, -40 °C, with the measurements in one column per run. Simulation setup (F6) sets the circuit temperature for every analysis and the live view." },
      { title: "Import SPICE, Multisim and Altium", text: "File > Import and drag and drop take SPICE netlists (.cir .net .sp), Multisim (.ms11 to .ms14) and Altium (.SchDoc, .PrjPcb or a .zip). The circuit is drawn with wires, and the Import report lists what matched, what was approximated and what was left out." },
      { title: "Find a part by its plain number", text: "Type 1N5819, AMS1117 or TPS54331 in the library search and the vendor model is found, with the voltage versions listed when there are several." },
      { title: "1,000 examples", text: "Every part type now has at least three working examples, 1,000 in all, each with notes on what it does, how it works, what to watch and what to try." },
      { title: "Live view equals Simulate", text: "At Simulate's step the live view gives the same numbers as Simulate, to the last digit." },
      { title: "Steadier models", text: "Convergence retries stop instead of running on. The triac, LDO, PID, IGBT, audio amplifier, PIR, power supply module and NTC models are corrected, checked against ngspice and datasheets." },
    ],
  },
  {
    version: '0.8.3',
    items: [
      { title: "Slate theme", text: "View > Theme has a fifth theme between Graphite and Gray: Slate, a cool blue-gray. Ctrl+Shift+L steps through all five: Dark, Graphite, Slate, Gray, Light." },
      { title: "Your unsaved edits stay", text: "When another program touches the open file, BetterSPICE no longer reloads it over edits you have not saved." },
      { title: "No more freezes", text: "A very big drawn circle or diagonal wire, long wrapped lines in the Console, a huge pasted search text and circuits with huge coordinates no longer freeze the window." },
      { title: "Quit and the log folder", text: "File > Quit closes the app (unsaved tabs still ask first), and Help > Open log folder shows where the log is kept." },
      { title: "Clearer messages", text: "A loop with no resistance, a mistyped part setting, a bad circuit file, a paste that is not a circuit, an export with no ground and a negative value in a calculator field are now named in plain words, with what to do." },
      { title: "Undo goes further", text: "The undo history holds up to 2,000 steps (300 on big boards), keeps the Simulate analysis, and says when it has to drop old steps." },
      { title: "Fits smaller windows", text: "The library and Inspector get narrower at 1100 px and below, and the menu bar fits down to 600 px. Every text colour in Dark reads at 4.5:1 or better." },
    ],
  },
  {
    version: '0.8.2',
    items: [
      { title: "Graphite and Gray themes", text: "View > Theme has two new themes between Dark and Light: Graphite, a softer dark gray, and Gray, a light gray with no white. Ctrl+Shift+L steps through all four." },
      { title: "BetterSPICE in your web browser", text: "View > Open in browser opens the installed app in a tab of your web browser, with ngspice, the model library, Open and Save. It stays on this computer (127.0.0.1 only, with a key in the address)." },
      { title: "Share links that work", text: "File > Share link gives a link that opens on bspicesim.com/view/ and copies it at once. Anyone can open it in a browser, with nothing to install." },
      { title: "Edit in the viewer", text: "Share links, Interactive HTML and the website demo can draw wires (W), delete (Del), undo and redo (Ctrl+Z, Ctrl+Y), with Select, Wire, Delete, Undo and Redo buttons." },
      { title: "The viewer on phones and tablets", text: "Two fingers move and zoom the circuit and a tap clicks. In a web page one finger scrolls the page, in its own tab one finger moves parts and draws wires. The Inspector fills its column, and a phone on its side gets a side-by-side layout." },
      { title: "Calculators in a small window", text: "In a window narrower than 820 px the calculators no longer go full screen, and their sections fit the width." },
      { title: "The BetterSPICE website", text: "https://bspicesim.com has a simplified live demo to try in the browser, the online manual and the calculators. Help > BetterSPICE website opens it." },
    ],
  },
  {
    version: '0.8.1',
    items: [
      { title: 'Simple and Advanced calculators', text: "Every one of the 17 calculators keeps the view you know as Simple and gains an Advanced view: corners, tolerance and temperature, checks with their margin, the parts to order, warnings that say what to change, and plots over the whole range. Values typed in one view carry to the other." },
      { title: 'Full screen calculators', text: "F11 or the Full screen button gives the calculator window the whole screen, with every section of the Advanced view at once." },
      { title: 'Power stage design', text: "The buck and boost calculator sizes the inductor from the three peak currents (full load, current limit, start-up) at every input corner, with losses and efficiency, output and input capacitors after DC bias, the power stage response and a frequency sweep." },
      { title: 'Parts from the library', text: "Pick the inductor and the regulator of a buck or boost, and the op-amp of a gain stage, from the model library: every part runs the whole design and is ranked by its result, then placed with its own model." },
      { title: 'Checked in the simulator', text: "Each Advanced view places its circuit and runs it: corners, step, Monte Carlo, noise and AC runs, with the calculator's numbers as the pass limits." },
      { title: 'Corrected calculators', text: "Trace widths over a plane follow the IPC-2152 data (they came out about twice too wide), differential impedance uses the coupled-line model of the simulator, wire current comes from a heat balance, and via plating follows IPC-6012." },
      { title: 'LEDs and heat', text: "An LED's forward voltage now falls with temperature as real LEDs do (it rose before). The 555 takes a bipolar or CMOS family and a propagation delay." },
      { title: 'Steadier vendor runs', text: "ngspice no longer opens \"Assertion failed\" message boxes, and a vendor model next to a capacitor with a DC-bias curve no longer crashes the run. Vishay inductors saturate in the live view too." },
    ],
  },
  {
    version: '0.8.0',
    items: [
      { title: 'Readout digits and clear axes', text: 'A Digits control beside the trace values in the Analysis and in every scope sets the readouts from 3 to 9 digits. Axes never repeat a label: a tiny change on a large value is written as offsets from one base.' },
      { title: 'The divider solves any value', text: 'The voltage divider calculator solves any one of Vs, R1, R2 and Vout from the other three, with the current, the power in each resistor, the output resistance, the nearest standard values and an optional load.' },
      { title: 'Slider ranges stay with the part', text: 'The Min, Max and Log you set on an Inspector slider stay with that part until you delete it, through slider moves, Undo and Redo, saving and copying.' },
      { title: 'Run time estimates and a memory warning', text: 'The time left follows the speed of the run and says at least when the run slows down. A vendor-model run heading for a huge result warns while it runs and stops at the memory limit, with Keep less one click away.' },
      { title: 'More accurate vendor models', text: 'LTspice OTAs and PSpice LAPLACE blocks follow their own simulators, two vendor libraries in one circuit keep their own parts, TI op-amps such as the OPA2990 converge, and encrypted models and the MAX4091 run right.' },
      { title: 'Relays keep datasheet time', text: 'Operate and release time mean what a datasheet means: the NO contact closes t_op after the rated coil voltage is applied, and the NC contact closes t_rel after the coil power is removed.' },
      { title: 'Parts that follow their datasheets', text: 'A ceramic capacitor loses capacitance with DC bias, an inductor saturates at isat, CD4000 logic slows at a low supply, CAN and RS-485 drivers give their standard levels, and a typed Rds(on) counts.' },
      { title: 'Live view fixes', text: 'The live view starts on the exact step of Simulate, starts its step again after an edit, keeps a frequency you change while it runs, and runs the UC3843 examples on fitted stand-ins.' },
      { title: 'The fallback engine runs every part', text: 'Where the WASM engine cannot load, the JavaScript fallback now runs every part type, microcontrollers and their programs included, on the same equations, with an operating point and edges in the right place.' },
      { title: 'Verify and the command line', text: 'bspice --timeout takes 30, 5min or 2h and --max-memory 500meg or 2G. No command writes over the circuit it reads, and two agents editing one file through the CLI or MCP keep each other’s edits.' },
      { title: 'A beta test suite', text: 'One runner now checks every release: 438 circuits against ngspice, the live view against Simulate, about 1,100 checks in the real app and edge-case fuzzers. Most of the bugs it found are fixed in this release.' },
      { title: 'Fixes', text: 'KiCad and EasyEDA import read resistor values as ohms, the window fits a 1366 × 768 laptop, and a +5 V and -5 V supply drawn with power flags runs.' },
    ],
  },
  {
    version: '0.7.1',
    items: [
      { title: 'Power flags follow their voltage', text: 'A flag named after its voltage takes the new name when you change the voltage: +5V set to 10 V is +10V, and every flag of that rail changes with it.' },
      { title: 'Two grounds on isolating parts', text: 'The isolated DC/DC and the isolated gate driver have an input ground and an output ground, so each side can sit on its own ground.' },
      { title: 'The Analysis shows your probes', text: 'After Simulate the plot shows exactly the probes of the live view, with their names and colours. Add more signals as you like.' },
      { title: 'Zoom kept', text: 'Each analysis tab and view keeps its zoom and position when you switch away and back, and a new run keeps the window it still covers.' },
      { title: 'Keys taken by other programs', text: 'On Windows the app finds shortcut keys another program holds for the whole PC, such as a graphics driver recording keys, and Keyboard shortcuts marks them.' },
    ],
  },
  {
    version: '0.7.0',
    items: [
      { title: 'Calculators', text: 'Tools > Calculators (Ctrl+Shift+C) has 17: filter, divider, LED resistor, via, trace width and impedance, wire gauge, dB and more. A button places the circuit and runs the analysis that checks it.' },
      { title: 'Power flags that supply', text: 'A power flag with a voltage, such as VCC +3.3V, is an ideal DC source on its net. The library has +5V, +3.3V, +12V, -12V and -5V rails.' },
      { title: 'Datasheet parameters and curves', text: 'Passives, sources, semiconductors, op-amps, regulators, logic and timers have many more datasheet fields. Values that are curves, such as capacitance against bias, use a table editor you can paste into.' },
      { title: 'Tolerance, self-heating and POLY', text: 'About 20 more kinds of part have a tolerance. Diodes, transistors, regulators and op-amps can heat with their own power, and controlled sources take POLY coefficients.' },
      { title: 'More parts in the ngspice export', text: 'Comparators, 555 and 556 timers, regulators, LDOs, supercapacitors, ferrite beads, crystals and varistors export to ngspice, each checked against it.' },
      { title: 'Real fuses', text: 'Fuses follow datasheet time-current families. A blown fuse pops on the schematic, and Replace fuse or Reset breaker closes it. Resettable fuses follow a datasheet too, and the library has fuse parts.' },
      { title: 'Probe names and colours', text: 'Name a probe, and the name and its colour follow it into every scope, analysis, export and report.' },
      { title: 'Smoother live editing', text: 'A dragged slider moves the value smoothly while the circuit runs, and a capacitor or an inductor keeps its voltage or current when you change its value.' },
      { title: 'Drawing', text: 'Paste, duplicate and new parts land centred on the mouse, hand-drawn wires go exactly where you draw them and join what they cross, and LEDs glow brighter.' },
      { title: 'Keys', text: 'Space rotates, Ctrl+R runs and pauses, and every shortcut can be changed in Keyboard shortcuts.' },
    ],
  },
  {
    version: '0.6.0',
    items: [
      { title: 'Faster big circuits', text: 'Heavy boards run the live view on the native engine, about 1.4 times as fast as before with the same frames, and Simulate is about 15 % faster on a 578-part board. Every result stays the same, bit for bit.' },
      { title: 'Start where you left off', text: 'The tabs you had open come back at the next start. With nothing to reopen you get a blank sheet. File > Reopen last session on start turns it off.' },
      { title: 'Everything rotates', text: 'Grounds, test points, connectors and power and rail flags turn like every other part, and keep their turn when copied.' },
      { title: 'Calmer plots', text: 'The notes about a result are one small chip that opens a panel, and Energy view follows the scope when you scrub back through a paused run. The tolerance band is easier to see.' },
      { title: 'Newton predictor, off by default', text: 'Simulate > Newton predictor trades exact results for speed on smooth analog circuits. A run made with it names the predictor and how much it can differ.' },
      { title: 'Fixes', text: 'A probe stays selected when you switch it between voltage and current, pole-zero says when a transfer is zero, and the guides name the right tolerance command.' },
    ],
  },
  {
    version: '0.5.0',
    items: [
      { title: 'Big boards simulate faster', text: 'A big circuit evaluates its parts on several cores during Simulate, and adds them in the same order as one core, so every result stays the same, bit for bit. A 578-part board runs about 15 % faster.' },
      { title: 'One math library everywhere', text: 'The desktop, the command line and the live view share one correctly rounded math library, so a circuit gives the same numbers on Windows, Linux and macOS.' },
      { title: 'A smoother plot', text: 'The Analysis plot draws its traces on the graphics card, up to 144 frames a second with 100 traces. View > Plot drawing picks the graphics card or the processor, and the processor takes over where the card cannot.' },
      { title: 'Live tolerance band', text: 'View > Tolerance band shades the range each scope trace can take with the parts at their tolerance, worked out by extra engines in the background. It is off until you turn it on, and the trace itself is unchanged.' },
      { title: 'A quieter window', text: 'The schematic is drawn again only when something on it changes, and the current dots draw on the graphics card, so the app uses far less of the machine while it runs.' },
      { title: 'Big results in less memory', text: 'A big Simulate run needs about 40 % less memory on the way to the plot, and Simulate shows every run as numbered steps, from setup to wrapping up.' },
    ],
  },
  {
    version: '0.4.2',
    items: [
      { title: 'Every step of a big run', text: 'Simulate keeps every signal at every step, gigabytes too. Keep less, before a big run, keeps the probes at every step and thins the rest only when you choose it.' },
      { title: 'Watch a long run', text: 'A long Simulate run draws its waveform while it goes, and CSV export writes every row of a long run.' },
      { title: 'MCU debugger', text: 'Click a line number in the Code tab to set a breakpoint. The circuit stops there, and Step, Continue, Pause and a variables panel take you through the program.' },
      { title: 'Logic in ngspice', text: 'Gates, flip-flops, latches and the counter run in ngspice runs and verify too, and their outputs switch at the input crossing, to the picosecond.' },
      { title: 'More accurate', text: 'A transient starts exactly at the operating point with JFETs, capacitors and inductors, the parallel R and C of an inductor reach ngspice, and a new warning marks nodes that only leakage holds.' },
      { title: 'Fixes', text: 'Space presses a focused button, four turns of a selection put it back exactly, femto values show on the schematic, large pastes are fast, and the stepper example turns.' },
    ],
  },
  {
    version: '0.4.1',
    items: [
      { title: 'More accurate simulation', text: 'The Auto step resolves rings of device capacitance against an inductor, a failed vendor-model run retries in a fresh ngspice, the neon lamp converges at every step, and vendor parts return their pin currents.' },
      { title: 'Noise, pole-zero and loop gain', text: 'Three new analyses, each checked against ngspice: noise density and its sources, poles and zeros with frequency and Q, and loop gain with crossover, phase margin and gain margin.' },
      { title: 'Realistic MOSFETs', text: 'New MOSFETs and IGBTs get the capacitances of a real part, and Set from rating fills a part from a datasheet class. Your saved circuits keep their values.' },
      { title: 'The live view', text: 'A voltage legend for the New look, live values when you point at a pin, and the operating point written on the schematic after F9.' },
      { title: 'Logic and digital', text: 'CAN, 1-Wire, PWM and Manchester decoders saved in the circuit, channel rows that scroll, JK and T flip-flops and latches, and 7-segment displays that light up.' },
      { title: 'Probing and references', text: 'Right-click a pin to probe its current, keep up to five reference runs, and compare two or three models before you assign one.' },
      { title: 'Eight new microcontroller examples', text: 'A DAC sine, a servo, a stepper, a thermostat, a button state machine, SPI to a 7-segment, UART commands and a touch pad, in Digital control.' },
    ],
  },
  {
    version: '0.4.0',
    items: [
      { title: 'A new live look', text: 'One voltage scale from 1 mV to 1 kV: pale yellow to green at 48 V, blue past 50 V, red to purple for negative. Current dots grow into dashes with the current. View > Live look switches back to Classic at any time.' },
      { title: 'The library, redesigned', text: 'Every group is one block with its symbols and its vendor models apart. Each model shows once, and Show all models opens the whole group with search.' },
      { title: 'A better Inspector', text: 'Values sit in groups (Levels, Timing, Edges), the arrow keys nudge the focused value (Shift ten times, Ctrl a tenth) and a changed value has a reset to its default. Every slider stays.' },
      { title: 'Probe suggestions', text: 'A circuit without probes suggests a few in the empty scope, once per circuit. You can turn it off.' },
      { title: 'Auto maximum step', text: 'Simulate picks the maximum step from the circuit (its sources and time constants) and says why under the field. A value you type still wins.' },
      { title: 'A start-up kick for oscillators', text: 'An oscillator that sits exactly balanced, and would wait for noise, can get a few microvolts on one input at the start. Kick it once, or always.' },
      { title: 'Threads in the status bar', text: 'The status bar says that a transient runs step by step on one thread, and that parameter steps and tolerance runs use many.' },
    ],
  },
];

/** "0.4.0" from "v0.4.0", "0.4.0-beta", "0.4.0 (browser)". Empty when there is no version in it. */
export function plainVersion(v: string | null | undefined): string {
  const m = /(\d+)\.(\d+)\.(\d+)/.exec(v ?? '');
  return m ? `${+m[1]}.${+m[2]}.${+m[3]}` : '';
}

/** The notes of a version, if it has any. */
export function notesFor(version: string): Release | null {
  const v = plainVersion(version);
  return WHATS_NEW.find(r => r.version === v) ?? null;
}

/** a.b.c order: negative when `a` is older than `b` */
function cmpVersion(a: string, b: string): number {
  const x = a.split('.').map(Number), y = b.split('.').map(Number);
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] - y[i];
  return 0;
}

/** What to show at a start: the newest notes after the version seen last, up to `current`, else nothing. A patch release
 *  without notes shows nothing after its own minor version (0.4.0 to 0.4.1), and one that skipped a version with notes
 *  shows those (0.3.8 or an install from before the notes to 0.4.1: the 0.4.0 notes, which it never showed). */
export function toShowAtStart(seen: string | null, current: string): Release | null {
  const cur = plainVersion(current), was = plainVersion(seen);
  if (!cur || was === cur) return null;
  return WHATS_NEW.find(r => cmpVersion(r.version, cur) <= 0 && (!was || cmpVersion(r.version, was) > 0)) ?? null;
}
