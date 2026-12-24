# Faust export (`bspice export-faust`)

`bspice export-faust` writes a [Faust](https://faust.grame.fr) program of an audio circuit: a `.dsp` file that
compiles to a plugin, a web page, a microcontroller or any other Faust target. This page is the contract of the
export as it stands: what it writes, how close the program is to the circuit, and what it cannot do. The later phases
of the work are not part of this page.

The export has three methods:

- `sos`: the small-signal transfer from each input to each output at the operating point, as a cascade of
  second-order sections. It is exact for linear circuits (tone controls, filters, crossovers, mixers) and gives the
  small-signal behaviour of the others.
- `dk`: the circuit with its distortion, by the nodal DK method: a state-space system around the diodes, transistors
  and multipliers, solved by Newton's method at each sample.
- `wdf`: a wave digital filter written with the `wdmodels.lib` library of Faust, for the series-parallel circuits of
  resistors, pots, capacitors and inductors with one input source and at most one diode port. It is taken only when
  asked for.

The `dk` program also makes the pots and the resistors with a slider live: sliders of the program. By default a
circuit with a diode, LED, BJT, JFET or analog multiplier, or with a control `dk` can make live, takes `dk`, any other
`sos`.

## Using the program

The `.dsp` file is plain Faust. Compile it with the Faust compiler (`faust -double file.dsp`) or any of its
`faust2...` scripts for a plugin, a web page or a board, or open it in the Faust IDE. Two things to know before you
do:

- **Signal level**: sample value 1.0 is 1 V. A circuit with diodes or transistors sounds different at another level,
  so scale the input to the volts of the real signal. The header of the program says it too.
- **Sample rate and precision**: compile with `-double`. A `sos` program runs at any rate from twice `fmax` upwards, a
  `dk` program holds matrices for the rates in `--sr` (each from 1 kHz to 768 kHz) and runs the nearest one at any
  other rate, and `wdf` runs at any rate.
- **Compiler version**: the export is tested with Faust 2.95.5, which compiles all 508 programs the examples export
  under the 120 s limit, the slowest in 34.4 s. A `dk` program with 6 or more port voltages may be slow on Faust 2.70.3: its
  dense `nv x nv` Newton solve took the five programs the review timed out at 120 s there
  (`class-ab-complementary-emitter-follower-diode-bias`, 507 s and 3.2 GB when let run, `class-ab-push-pull`,
  `class-ab-vbe-multiplier`, `bulk-capacitor-ripple-current-esr-heating` and `cockcroft-walton-x6`); with 2.95.5 the
  five compile in 0.5-3.3 s. On 2.70.3, export the `sos` program instead where the export offers one: it compiles in
  0.1 s, but it is the small-signal model and has no distortion. It is offered for 4 of the 5, not for
  `bulk-capacitor-ripple-current-esr-heating` (whose AC rebuild is refused), and `wdf` is refused for all five. A `dk`
  export with 6 or more port voltages prints a `W_FAUST` note naming the count, the tested compiler version and the
  `sos` alternative where one exists: a warning, never a refusal, because 2.95.5 compiles every one of them.

## Command

```
bspice export-faust <file.bsc> [--method auto|sos|dk|wdf] [--source V1,V2] [--output VOUT] [--fmax 20k]
                   [--sr 44100,48000] [--iters 8] [--controls P1,P2|none] [--oversample 4]
                   [--opamps linear|rails] [--solver newton|table|omega] [--list] [-o out.dsp]
bspice verify-faust <file.bsc|folder>...
```

| Option | What it does |
|---|---|
| `--method` | `sos`, `dk`, `wdf`, or `auto` (the default, above; it never takes `wdf`). |
| `--source` | The input sources, by id, in the order of the Faust inputs. Default: below. |
| `--output` | The output nets (`OUT`, or `OUT,REF` for a difference), in the order of the Faust outputs. Default: below. |
| `--fmax` | `sos`: poles and zeros above this frequency become a constant factor. Default 20 kHz. |
| `--sr` | `dk`: the sample rates the program holds matrices for, each from 1 kHz to 768 kHz. Default 44.1, 48, 88.2 and 96 kHz. |
| `--iters` | `dk`: Newton iterations per sample. Default: chosen for the circuit, below. |
| `--controls` | `dk` and `wdf`: the controls the program makes live, by part id. Default: every one it can (below); `none` freezes them all. |
| `--oversample` | `dk`: K sub-steps per sample, 1 to 16, between an interpolation and a decimation filter (Oversampling, below). Default 1. |
| `--opamps` | `dk`: `linear` keeps the op-amps' small-signal model (the default); `rails` makes each op-amp a port that clips at its rails (Op-amps at their rails, below). |
| `--solver` | `dk`: how each sample finds the port voltages: `newton` (the default), `table` or `omega` (Port solvers, below). |
| `--list` | Prints the inputs, outputs and controls the export can take, the default method and the parts it keeps nonlinear, and writes nothing. |
| `-o`, `--out` | The file to write. Without it the program goes to stdout. |

The notes of the export (code `W_FAUST`) go to stderr as JSON lines, so the program on stdout stays clean. An error
goes to stdout as a JSON line and the command exits with 1. `bspice verify-faust` is described below.

## In the app and for agents

- **File > Export Faust program (.dsp)…** opens a dialog that shows the program as the options change: the method
  (Auto names the one it takes), the inputs and outputs (ticked: the defaults), the op-amps (Linear or Clip at the
  rails) when the circuit has some, for `dk` and `wdf` the live sliders, and for `dk` the sample rates, the port solver and the
  oversampling. Its notes show under the program. Export .dsp saves `<name>.dsp` (a download in the browser), Copy
  puts the text on the clipboard. Compile compiles the program in the app with the Faust compiler (libfaust 2.95.5
  from faustwasm 0.25.1, `-double`, in a worker that loads on the first compile) and shows the compile time, the
  program's inputs, outputs and sliders, or the compiler's error with its line. Listen hands the program to the
  **Faust** tab of the bottom dock, which plays it with a test signal (a sine, a sweep, noise or impulses) or an
  audio file, at a level in volts, or with the circuit's own input sources (the input the export chooses its Newton
  iterations on), in a loop, or with a live input: a microphone or an audio interface, without the browser's echo
  cancellation, noise suppression or automatic gain, its full scale in volts, on a low-latency audio context, open
  only while the program plays (the web app's permissions policy allows the microphone for its own pages; the desktop
  app answers the webview's request, and the Mac app declares why it asks). The tab sets which inputs get it and which outputs go left and right, the monitor level in dB
  per volt (−20 dB to start) and the program's sliders, and shows the outputs' peak in volts. Before it plays,
  the program runs offline for one second on that input and is refused if it gives a value that is not a number
  or goes beyond 1 kV. The speakers are clamped at full scale, and a `dk` program is exported again at the audio
  device's rate. While it plays, the schematic stays in the loop: a pot or slider resistor moved in the circuit moves
  the program's slider, a slider moved in the tab moves the part, and any other change of the circuit (or Listen
  again with other options) exports, compiles and checks the program again and swaps it in with a 20 ms crossfade.
  A circuit that no longer exports leaves the last program playing, with a note. **Render** runs the program offline
  on the circuit's own sources and draws it in the tab against the export's model run in Rust and the transient
  analysis, with the relative RMS differences `verify-faust` measures: `verify-faust` as a picture, on the program
  the Faust compiler built. **Save WAV** renders the program offline on the tab's input (5 s, or a whole file) and
  saves every output as a channel of a 32-bit float WAV file at the device's rate, 1.0 = 1 V (not for a live input). Sheets are flattened
  first, as for the SPICE netlist. The desktop app and the browser both run the export in the WASM engine
  (`exportFaust`, `faustInterface`, `faustDrive`).
- The MCP tool **`export_faust`** takes the options of the command as JSON (`source`, `outputs` and `controls` as
  lists (`outputs` is the command's `--output`), `method`, `sr`, `iters`, `controls`, `oversample`, `opamps`, `solver`, `fmax`) and returns `{text, method, notes, controls}`; `out` also writes the file.
  `bspice mcp` computes it itself, on the window's document when the app runs (`get_engine_input`), else on the
  headless one. `bspice app export-faust` calls it from a shell.

## What the export takes

- **Inputs**: the AC source of Setup (`sim.ac.source`). When the circuit has none, every sine source (`vsin`). An
  input named with `--source` can be any voltage source (`vsin`, `vdc`, `vpulse`, `vpwl`, `vfunc`, `vsquare`,
  `battery`). A current source is refused.
- **Outputs**: every voltage probe, except a probe on a source's own node (it would only show the input). When the
  circuit has no voltage probe, the labels whose name holds `OUT`.
- **Controls**: every pot and dual pot (`pos`), and every parameter with a `sliders` range in the file. `dk` makes the
  pot positions and the resistances of plain resistors live (`--list` marks them with `*`); `sos` freezes every
  control at its value in the file, and so does `dk` for the others (a capacitor, a source). The program's header lists
  the live and the frozen ones.

## Method `sos`

The program holds the small-signal model of every nonlinear part (diodes, transistors, op-amps, OTAs) at the
operating point, so it shows neither clipping nor any other distortion. For each input and output, `pz::pz` gives the
poles, zeros and gain of the transfer, as `bspice pz` shows them. The export then:

1. refuses the transfer when the roots rebuild the AC response worse than 1e-4 (`PzResult::check`), or when a pole
   lies in the right half-plane or at DC (an unstable circuit, or an integrator without DC feedback);
2. drops the pole-zero pairs that cancel (closer than 1e-7 of their size): they come from a part of the circuit the
   output does not see;
3. replaces each pole and zero above `fmax` by its low-frequency value, a constant factor, and reports the change
   this makes at `fmax`. The bilinear transform would otherwise squeeze them below Nyquist and bend the top of the
   band. A zero that needs a pole keeps the lowest of the dropped poles;
4. groups the complex pole pairs, then the real poles two by two, and gives each group its nearest zeros;
5. writes each group as `fi.tf2s` (or `fi.tf1s` for a single real pole) with analog coefficients scaled to the
   group's natural frequency, which is also the prewarp frequency (at most 2π `fmax`). Each section has a gain of 1
   at that frequency, and the rest of the gain is a final `*(g)`.

Faust applies the bilinear transform at the running sample rate, so one file runs at any rate from twice `fmax`
upwards. One input and one output give `process = h_V1_VOUT;`. Several give
`process(x_V1, x_V2) = (x_V1 : h_V1_OUT) + (x_V2 : h_V2_OUT), …;`. A transfer that is zero at the operating point
(a switching stage) adds nothing, and the export notes it (`W_FAUST`).

The header says where the program comes from, the signal level (1.0 is 1 V), the frozen controls and the linearized
parts, and declares `name`, `bspice_version`, `bspice_method`, `bspice_source` and `bspice_fmax`. Each section line
ends with a comment that names its poles and zeros.

## Method `dk`

### The model

The linear part of the circuit is the engine's own: each part that is not one of the ports below gives its G and C
matrices at the operating point (`Engine::linearize_device`). Resistors, capacitors, inductors, transformers and
controlled sources need nothing more. The other nonlinear parts (op-amps, OTAs, MOSFETs, comparators) become their
small-signal model at the operating point: an op-amp keeps its gain and gain-bandwidth, and loses its rails and its
slew rate, unless `--opamps rails` makes it a port (below). A note lists them.

The ports are the parts whose distortion the program keeps:

| Part | Ports | Model |
|---|---|---|
| Diode, LED | 1 | The junction current `IS (exp(v / N Vt) - 1)`, with breakdown at `BV`, at the device temperature, behind `RS`. Diodes without `RS` between the same two nodes, either way round, share one port (`D1+D2`). |
| BJT | 2 (base-emitter, base-collector) | Gummel-Poon at the device temperature: IS, BF, BR, NF, NR, ISE, NE, ISC, NC, VAF, VAR, IKF, IKR, behind RB, RC and RE. With RBM (and IRB) the base resistance follows the bias as in the engine: a third port quantity (below). With junction charges whose current the base resistance carries (RBM, IRB) or the outer part of CJC (XCJC < 1), a third port voltage: the base resistance's current (below). |
| JFET | 2 (gate-source, gate-drain) | The gate diodes and the drain current of ngspice (Shichman-Hodges with the Sydney University `B` parameter, `LAMBDA`), behind RS and RD. |
| Analog multiplier (`mult`) | 2 inputs, 1 output | A voltage source `(X1 - X2)(Y1 - Y2) / scale + Z` behind the engine's 1 Ω. |
| Op-amp, with `--opamps rails` | 1, or 2 with a second pole | The engine's op-amp: the gain stage into its pole node, the anti-windup clamp at the rails, the output clamped softly at the rails behind `rout` (below). |

A note lists what the ports leave out where a model card uses it: the diode's recombination (`ISR`), high injection (`IKF`, `IKR`),
tunnelling and soft reverse recovery; the BJT's `NKF`, quasi-saturation, substrate diode and substrate capacitance
(`CJS`); the multiplier's output swing and bandwidth.

The junction charges follow the bias as in the engine: the depletion charge of each junction (`CJO`, `CJP` with its
sidewall for a diode, `CJE`, `CJC` for a BJT, `CGS`, `CGD` for a JFET), with its quadratic continuation above
`FC` times the built-in potential, and the diffusion charge (a diode's `TT` times its current; a BJT's `TF` times its
forward current and `TR` times its reverse current). Each charge is one
more quantity of the port, in coulombs, at the junction behind the series resistances; the part (1 - `XCJC`) of
`CJC` runs from the outer base, at `vbx = vb'c' + rbb i` (outer base to inner collector), as in the engine. The
trapezoidal rule takes its current, `2/T Q~ - 4/T y'`, with one state `y` per charge (below), where the linear network
had the capacitor at its operating-point value: the program has as many states as before, and `fq` and `fj` one row
per charge. With the `table` and `omega` solvers, which take one port quantity, the capacitances stay at their
operating-point value, and the export notes which parts' capacitances are fixed.

For a BJT, the engine and `dk` apply the transit-time correction (`XTF`, `VTF`, `ITF`) and divide the forward
diffusion charge by the normalized base charge `qb` only for `vbe > 0`. At zero bias the corrected and uncorrected
diffusion charges both vanish, but their slopes can differ. The diffusion contribution to `Cbe` at zero is
the slope of the uncorrected `TF * ibe`, as on the reverse side.

The normalized base charge combines the Early effect factor `q1 = 1 / (1 - vbc / VAF - vbe / VAR)`
with a high-injection term. Let `x = 1 + 4 * q2`, where `q2 = ibe / IKF + ibc / IKR` (an omitted knee current
contributes no term). A reverse-biased collector junction with a small `IKR` can drive `x` to zero or below.
In both the Rust model and the generated Faust program, the root `r` in `qb = q1 * (1 + r) / 2` is `sqrt(x)`
for positive `x` and 1 otherwise. In either case the Newton step uses `dx / (2 * r)` for the change in `r`,
with `dx` taken before limiting. This preserves the engine's slope and avoids division by zero in the Jacobian.

The base resistance carries the inner charges' currents as well as the base current, as the engine's `gx` does. A
fixed RB takes them in the port's series resistances. Where the port needs that current itself, for a
bias-dependent base resistance (`(rbb - RB) i`, below) or for `vbx`, the base resistance's current `i` is a third port
voltage of the transistor, in amperes: it has no terminal voltage, and its row of F adds the currents and the charges'
currents (`2/T` the charge, less `4/T` its state) that pass the base resistance, so it is linear in the others. The
Newton iteration takes the same number of steps, each with one more unknown per such transistor.

With the capacitances fixed, the Maestro FZ-1 fuzz (three germanium 2N270s, TF = 0.156 µs, TR = 1.56 µs) stayed
about 2e-2 off the transient however short the step: 3.2e-2 at 48 kHz, 2.03e-2 oversampled 2 times, 1.98e-2 at 4.
With its charges it is 1.62e-2, 2.66e-3 and 5.0e-4: what remains at 48 kHz is the step itself, 20.8 µs against
the charge the transistors store when they saturate, which oversampling removes
(`junction_charges_that_follow_the_bias_follow_the_transient`). The program runs 6.4 times faster than real time
against 10.5 with fixed capacitances (11 Newton iterations against 8, `faustprobe --double --time`).

Oversampled 8 times, where the step no longer counts, what is left is the model. With the base resistance's current
as a port voltage the FZ-1 is 3.43e-4 off the transient, and 3.48e-4 with XCJC = 0.5 on top of its RBM and IRB;
with rbb carrying the base current only and the outer part of CJC at the inner base it was 3.97e-4 and 4.10e-4
(`the_base_resistance_carries_the_charges_currents_and_the_outer_cjc_sits_at_the_outer_base`). At 48 kHz the
difference is below the step's error. Measured together (`faustprobe --double --time --in sine:440`), the extra
unknown costs the FZ-1 nothing measurable (8.2 times real time with or without it), and 20 to 30 % with XCJC = 0.5
(13.0 to 10.3 times real time without RBM, 11.2 to 7.7 with).

The BJT and JFET junctions take, below -3 N Vt, the reverse cubic `-IS (1 + (3 N Vt / (e v))^3)` that the engine
and ngspice (`bjtload.c`, `jfetload.c`) put in place of the exponential there. With a germanium transistor (IS of
tens of µA) the two differ by a sizeable part of the base current: the input stage of the Maestro FZ-1 fuzz, a 2N270
follower whose base-collector junction sits at -5 Vt, was 3.9e-2 off the transient with the exponential, 2.8e-3
with the cubic and its capacitances fixed, and is 1.65e-4 with its charges following the bias
(`a_germanium_bjt_in_reverse_bias_follows_the_transient`). The diode port keeps the exponential,
whose closed form the `omega` solver and the `wdf` root solve.

A BJT whose model card gives RBM away from RB has the engine's bias-dependent base resistance (`bjtload.c`): with
IRB, `rbb = RBM + 3 (RB - RBM) (tan z - z) / (z tan^2 z)`, z from the base current over IRB; without it,
`rbb = RBM + (RB - RBM) / qb`. RB stays a fixed series resistance, and the rest, `(rbb - RB) ib`, is a third
quantity of the port: a voltage that both junctions lose and that enters no node of the network, so the Newton
iteration keeps its two port voltages per transistor and `fq` and `fj` gain one row. With junction charges the
quantity is `(rbb - RB) i`, i the base resistance's current with the charges' part, a third port voltage (above);
rbb itself follows the base current alone, as in the engine. A model without RBM keeps the
two quantities and the same program as before. The Maestro FZ-1 fuzz with its capacitances at zero, whose germanium
2N270s (RB 308 Ω, RBM 26.8 Ω, IRB 0.686 mA) are driven hard, was 2.40e-2 off the transient with RB fixed and is
6.05e-3, as close as the same circuit without RBM and IRB (6.25e-3;
`a_bias_dependent_base_resistance_follows_the_transient`).

The Rust model (`DkModel::run`) and the generated Faust functions `fq` (port quantities) and `fj` (their Newton
Jacobian) use the same expressions.

### The program

The trapezoidal rule at sample period T turns the circuit into, with `x` the states (as many as the rank of C, in
volts for a capacitor, and one per junction charge, in coulombs: `y = Q~ - y'`), `u` the inputs, `v` the port
voltages and `q` the port currents and charges:

```
p = D x + E u + c0        v = p + F q(v)  (Newton, or a table, or the omega function)        q~ = q - q_op
x' = A x + B u + C q~     y = G x + H u + K q~
```

- **Deviations**: the inputs are the source voltages less their DC value, the outputs have their DC value removed,
  and the program starts at the operating point, with no start-up transient. The header lists the DC values.
- **Newton**: each sample runs a fixed number of iterations (`NI`), each solving the Jacobian by Gaussian elimination.
  On one diode port they start from a bound on the port voltage and keep to a bracket of the answer (see Newton from
  a bound); elsewhere they start from the previous sample's port voltages, and each step is limited junction by
  junction as ngspice limits a junction voltage (`DEVpnjlim`, `pnj` in the program). The states and outputs take the
  currents of the last linearization (the Newton model at the last step): they equal `q(v)` once the iteration has
  converged, and when it has not they still satisfy the linear network's equations, so the program cannot blow up.
- **Iterations**: by default the export runs the model on the circuit's own input sources (over its simulation time,
  10 to 50 ms) at every sample rate it writes, and takes the fewest iterations that stay within 1e-6 (relative RMS)
  of the fully converged model, at most 32; from a bound, on that input from 0.03 to 10 times its level too. The
  header says how many and why. From the previous sample, a louder input than the file's may need more: give them
  with `--iters`.
- **Sample rates**: the matrices depend on T, so the program holds one set per rate in `--sr` and picks the nearest at
  init (`sri`, `rate(…)`). At another rate the nearest set runs, and every frequency of the circuit scales with the
  rate. Each rate must be from 1 kHz to 768 kHz: a rate outside that range is refused before any matrix is built.
- **Precision**: compile with `faust -double`.
- **Names**: the sample function is `dkstep`. It is not named `dk`, the prefix `stdfaust.lib` gives `dkmodels.lib`,
  a library of the same method: a program that imports `stdfaust.lib` cannot define `dk` again.

### Newton from a bound

Newton from the previous sample needs many iterations where a clipper's port voltage moves fast (9 for the diode
limiter, 17 for the overdrive stage), and its limited steps fall behind as the drive grows: a 440 Hz sine of 20 V left
the limiter 4.3e-2 V off the converged model. On one diode port (a diode or LED, or diodes between the same two
nodes, with their charges and breakdown) each sample starts instead from `p` alone. With R = -F the resistance the
port sees, the answer of `v + R i(v) = p` (and the charges' currents, whose F entries have the sign of R) lies between
0 and `p`, and each path that conducts for the sign s of `p`, a diode facing s or one facing -s in breakdown, carries
at most `|p|/R` plus what the other paths carry the other way, at most the saturation currents summed:

```
s v <= shift + N Vt ln(1 + (|p|/R + ΣIS)/IS)        shift 0, or BV with NBV Vt in breakdown
```

The smallest of these and `|p|` is the start (`vst`), and [0, start] the bracket of the answer (`lo0`, `hi0`; `xli`
inverts the exponential continued as its tangent above 80, as the port currents compute it). Where the port's
current is convex on the side of `p` (a diode, two diodes that match both ways), Newton descends from the start to the
answer without overshooting it: no step needs limiting, no exponential goes beyond the bound, and the number of steps
does not grow with the drive. Each step moves one end of the bracket to where it starts, by the sign of the residual,
and a step that would leave the bracket takes its middle (`lo1`, `hi1`, `vb0` in `nwt`), so a port whose current is
not convex there (a zener with large junction charges) still converges. The export takes the bound where every
sample rate, and every corner of the live controls that reach F, sees the port through a resistance (F < 0, and the
charges' entries not positive); elsewhere, and with more than one port voltage, Newton starts from the previous
sample. On one diode, a pair of unequal diodes and a zener with its charges, from 10 Ω to 10 MΩ and `|p|` from 1 µV to
3 kV, the answer lies in the bracket and Newton reaches it within 1e-12 V in at most 7 steps
(`export_faust::dk::tests::the_bound_start_brackets_the_answer`).

On 16 December 2026 (four rate sets, run at 48 kHz, `faustprobe --double --time`, 440 Hz sine), against the model
converged by 40 iterations from the bound, the sine from 0.01 V to 100 V:

| Circuit | From the previous sample | From a bound |
|---|---|---|
| `diode-soft-limiter` | 9 iterations, 53× real time, 4.3e-2 V off at 20 V, 0.40 V at 100 V | 5, 301×, within 1.9e-7 V |
| `overdrive-diode-clipping-stage` | 17, 28×, within 6.6e-7 V | 5, 163×, within 4.2e-8 V |

With 6 iterations from the bound both stay within 4.6e-13 V at every level. Exported at 48 kHz alone, the overdrive
took 12 iterations from the previous sample and was 5.6e-2 V off at 1 V; from a bound it takes 5 at any set of rates.
The differences with the transient analysis do not change (5.04e-5 and 5.31e-3, `bspice verify-faust`).

### Port solvers

With one port voltage, `--solver` gives each sample a start closer to the answer than a bound, which fewer Newton
steps refine (the export chooses their number as above, from 0):

- `table`: the port voltage against `p`, tabulated in Rust at evenly spaced points for every sample rate, over the
  range of `p` that the circuit's own input reaches, widened by half of it on each side. The program reads it with
  linear interpolation (`tw`, `tv`, extrapolated beyond the ends) and the fewest points (a power of two, 128 to 1024)
  that interpolate within 1 mV, close enough for one Newton step. It takes any port with one port voltage (a diode
  or a diode pair, a rail-clipping op-amp), but not a port whose resistance a live control changes: freeze that
  control. The table makes the program 24 kB (256 points at 4 rates) to 95 kB (1024 points) longer.
- `omega`: one diode port (a diode, or diodes between the same two nodes, those facing each way sharing N and the
  temperature) in closed form. With R = -F the resistance the port sees, `v + R IS (exp(v/(N Vt)) - 1) = p` gives
  `v = P - N Vt ω(ln(R IS/(N Vt)) + P/(N Vt))` with `P = p + R IS` (and GMIN). `ω` is the Wright omega function,
  written in the program as in `wdmodels.lib` (a cubic start, a Newton step, two steps of order 4), and solves
  `w + ln w = x` to rounding. For diodes both ways it takes the diodes that conduct for the sign of `p` and the
  saturation current of the others, an error of the order of R IS. Breakdown is left out: a lone diode that breaks
  down below 30 V is refused. R may follow a live control.

Elsewhere the export refuses the option and says which solvers apply. On 5 December 2026 (48 kHz,
`faustprobe --double --time`, 440 Hz sine; `newton` from a bound on 16 December):

| Circuit | `newton` | `omega` | `table` |
|---|---|---|---|
| `diode-soft-limiter` | 5 iterations, 301× real time | 0, 352× | 256 points + 1, 2144× |
| `overdrive-diode-clipping-stage` | 5, 163× | 0, 223× | 1024 points + 1, 475× |

The differences with the transient analysis do not change (5.0e-5 and 5.3e-3), and the programs compute what the
Rust model computes within 1.4e-13 (`crates/bs-engine/tests/export_faust_dk.rs`).

### Live controls

The pots and dual pots (their position) and the resistors with a `sliders` range on `r` become sliders of the program
(`hslider`, labelled with the part id; a resistor's slider has the unit `ohm`, and a log scale when its range is log).
Each slider's default is the value in the file. `--controls P1,P2` keeps only those, and `--controls none` freezes them
all.

Each pot is two resistors (a dual pot four), each a branch of the network with `v = R i`, `R` from the engine's own
taper: `(10^(2 pos) - 1)/99` for `log`, its mirror for `rlog`, plus the end resistance `r_end`, at least 1 mΩ. With
`dR` the resistances less their value in the file, the Woodbury identity gives every matrix as

```
X(θ) = X + K S L,     S = dR (I - W dR)^-1
```

where `X`, `K`, `L` and `W` (the variable resistors' block of `M^-1`, `M = G + 2C/T`) are constants of each sample
rate. Only `S` (r×r, r the number of variable resistors) depends on the sliders. The program inverts `I - W dR` by
Gauss-Jordan elimination without pivoting: each pivot is the determinant of the circuit with some of the resistors
moved, over its determinant with them at their value in the file, so none is 0 in a circuit that has a solution at
every position. It then forms each matrix entry the controls reach (`A0_1 = …`). All of this depends only on the sliders
and the sample rate, so Faust computes it once per block, outside the sample loop: the sample loop costs the same as
with fixed matrices. The sliders are not smoothed, since `si.smoo` would move the whole update into the sample loop. A
fast turn of a pot is a step of the matrices.

The constants follow the pots too. When a pot carries DC, the states and outputs get `Kx S i_op` and `Ky S i_op`
(`i_op`: the variable resistors' currents at the operating point) and the port voltages `c0 + Kv S l0`, so the
program's DC follows the circuit's. The outputs still have the DC of the file's positions removed, so a pot that moves
a bias shifts the outputs' DC, and the export notes it when the circuit has nonlinear ports.

The header declares `name`, `bspice_version`, `bspice_method "dk"`, `bspice_source` and `bspice_sr`, and
`bspice_oversample` when the program is oversampled, `bspice_opamps "rails"` when its op-amps clip,
`bspice_solver` with the `table` or `omega` solver.

### Oversampling

A clipper makes harmonics above Nyquist, and at the program's rate they fold back as inharmonic aliases.
`--oversample K` computes the matrices at K times each rate and runs K sub-steps of the sample function `dkstep` per
sample (`dkos` in the program). The inputs reach the sub-steps through a polyphase interpolator and the outputs leave
through the matching decimator. Both are one low-pass filter (`dk::os_filter`), a Kaiser-windowed sinc of
24 K + 1 taps at the high rate:

- flat within 0.004 dB to 0.41 of the program's rate (19.7 kHz at 48 kHz), and at least 68 dB down from 0.59 of it on,
  so what folds back lands above 0.41 of the rate or 68 dB down;
- each polyphase branch sums to exactly 1/K, so DC passes unchanged and a constant input gives a constant at every
  sub-step; branch 0 is a plain delay;
- symmetric, with an odd length: each filter delays by 12 samples, so the program's latency is exactly 24 samples
  (0.5 ms at 48 kHz).

The cost is K sub-steps per sample plus 24 multiplications per input and output and sub-step. The aliases of a
hard clipper fall by about 10 dB per doubling of K: the overdrive stage driven by a 7.01 kHz tone at 0.6 V goes from
-16 dB at K = 1 to -26, -35, -40 and -51 dB at 2, 4, 8 and 16 (energy outside the harmonics, relative to the output),
and to -39, -50 and -71 dB at 4, 8 and 16 with 30 Newton iterations. The iterations are chosen on the circuit's own
input, so a harder drive than the file's can call for more (`--iters`). K = 2 to 4 suits most clippers.

### Op-amps at their rails

By default an op-amp is its small-signal model, which never clips: a gain of 11 on a 3 V input gives 33 V.
`--opamps rails` (`"opamps": "rails"` for the MCP tool and the sidecar, Clip at the rails in the dialog) makes
each op-amp a port with the engine's own model (`Opamp::currents`), the input stage linear:

- the gain stage drives the pole node, 1 Ω and the pole capacitor, which sets the gain-bandwidth; a second pole
  adds a second node and a second port voltage;
- an anti-windup clamp holds the pole node within 0.2 V of the rails, so the op-amp comes out of clipping at once;
- the output follows the pole node, clamped softly at the rails, behind the output resistance `rout`.

The rails are the supplies at the operating point less the headroom (`rail`): ±13.5 V for a 3-pin op-amp, the
supply pins for a 5-pin one. The slew rate, the supply current and the shutdown pin are left out, and the export
notes it. With an op-amp port, `auto` takes `dk`. The two clipping examples below need 8 Newton iterations and
run about 80 times faster than real time.

## Method `wdf`

`--method wdf` writes the circuit as a tree of `wdmodels.lib` adaptors, the form in which the Faust libraries write
their own analog models. The program reads like the circuit: one line per resistor, capacitor or inductor, and the
series and parallel connections between them. The diode soft limiter, R1 in series with the input and two diodes to
ground, gives:

```
wdf(u0) = wd.buildtree(tree)
with {
    tree = rt : (n3 : ((n2 : n0), n1));
    rt(i) = dioderoot(i);
    n0(i) = wd.resistor(i, 1.0e3); // R1
    n1(i) = wd.resistor_Vout(i, 1.0e12); // probe OUT
    n2(i) = wd.seriesVoltage(i, (0.0 - u0)); // the input source
    n3(i) = wd.parallel(i);
};

process = wdf;
```

What it takes:

- one ideal input source, and resistors, pots and dual pots, capacitors (without ESR or ESL) and inductors (without
  their series resistance or their parallel capacitance and resistance); any other part is refused with the list;
- a circuit whose DC operating point is zero everywhere, the input at 0 V: a bias would need its own sources;
- a network that reduces to series and parallel steps, seen from the root. A bridge (the twin-T) is refused: it
  would need an R-type adaptor, which the export does not write.

The root is the one nonlinear part: the diodes, when the circuit has some, which must all sit between the same two
nets; else the input source (`wd.u_voltage`). The diodes are a root element of the program's own (`dioderoot`),
solved in closed form by the Wright omega function as the `omega` solver of `dk` solves them (Port solvers, above): a
diode's series resistance becomes a resistor of the tree, diodes both ways make a clipper, and breakdown is left out.
When the diodes are the root, the input source sits in the tree as a `wd.seriesVoltage`; a source in parallel with
other parts is refused.

Each output is the voltage across a leaf: the element already between its two nets (`wd.resistor_Vout`,
`wd.capacitor_Vout`...), or a probe of 1e12 ohms added for it, which loads the net by 1e-12 S. A difference output
(`OUT,REF`) works the same way.

The pots and the resistors with a slider are live as in `dk` (`--controls`), the others frozen. The program runs at
any sample rate (`wdmodels.lib` computes the port resistances of the capacitors and inductors from `ma.SR`), so `--sr`
and `--iters` do not apply, and neither do `--oversample`, `--solver` and `--opamps`: the export notes it when they are
given. A rate outside 1 kHz to 768 kHz is refused before the method is chosen (Limits, below).

## How close it is

### `sos`

Measured on the 28 audio circuits of `examples/audio` and `examples/op-amp-circuits` on 5 December 2026. 27 export,
with 52 transfers. The beeper driver has no audio input and is refused. Of the three pedals added on 15 December 2026
(the RAT, the Bad Monkey and the Harmonic Percolator), the RAT exports; the pole-zero analysis of the other two rebuilds
their AC response only to 1e9 or worse, so `sos` refuses them, and their `dk` exports are checked against the transient.

| Comparison | Result |
|---|---|
| The analog cascade against the AC analysis, nothing dropped (`fmax` 1e15) | within 1e-5 relative from 20 Hz to 20 kHz, on every transfer (`crates/bs-engine/tests/export_faust.rs`) |
| The default `fmax` of 20 kHz against the AC analysis | within the change the export reports at 20 kHz, at most 0.79 dB, below 0.01 dB for most transfers |
| The Faust program against the digital response its coefficients predict (`faustprobe --double --freqresp`, 48 kHz) | within 4e-9 relative |
| The Faust program against the analog cascade, at 48 kHz | below 0.06 dB to 20 kHz for flat and band-pass responses. Steep low-pass responses differ by up to 2.6 dB at 10 kHz and 18 dB at 20 kHz, where they are already tens of dB down |
| The same, at 96 kHz | up to 0.6 dB at 10 kHz and 2.7 dB at 20 kHz |

The last two rows are the bilinear transform itself: it is exact at each section's natural frequency and compresses
the response above it towards Nyquist. For a steep low-pass, run the program at 88.2 or 96 kHz.

Compile with `faust -double` when a section sits far below the sample rate (a few Hz at 96 kHz): in single precision
its coefficients lose most of their digits.

### `dk`

Measured on 5 December 2026 with `bspice verify-faust` at 48 kHz: the model against `analysis::tran` on the
circuit's own sources, relative RMS difference of each output. Speed is `faustprobe --double --time` on a 440 Hz sine
(JIT, one core). The first two rows' iterations and speed are those of Newton from a bound (16 December).

| Circuit | Ports | States | `NI` | Difference | Speed |
|---|---|---|---|---|---|
| `diode-soft-limiter` | D1+D2 | 0 | 5 | 5.0e-5 | 301× real time |
| `overdrive-diode-clipping-stage` | D1+D2 (op-amp linearized) | 1 | 5 | 5.3e-3 | 163× |
| `guitar-overdrive-diode-clipper-in-feedback-loop` | D1, D2 (with RS) | 3 | 6 | 2.6e-3 | 60× |
| `jfet-guitar-input-buffer` | Q1 | 2 | 2 | 7.1e-6 | 199× |
| `audio-envelope-follower` | U1 (multiplier), D1 | 1 | 5 | 3.1e-3 (ENV), 2.0e-3 (AM) | 121× |
| `class-ab-complementary-emitter-follower-diode-bias` | Q1, Q2, D1, D2 | 5 | 3 | 1.4e-5 | 55× |
| `tremolo-lfo-multiplier` | U1 (multiplier) | 0 | 2 | 1.0e-3 | |
| `p-channel-jfet-voltage-controlled-attenuator-volume` (inputs VIN and VC) | J1 (op-amp linearized) | 1 | 2 | 6.0e-5 | |
| `rat-distortion-lm308-diode-clipper` (`--opamps rails`) | U1, D1+D2, Q1 | 11 | 11 | 8.5e-3 | 21× |
| `bad-monkey-overdrive-jfet-gyrator-eq` (`--opamps rails`, outputs AMP and MIXER) | U1 to U5, D1+D2, Q1, Q2, Q3 | 24 | 5 | 1.1e-3 (AMP), 2.1e-3 (MIXER) | 12× |
| `harmonic-percolator-germanium-silicon-fuzz` | Q1 (germanium PNP), Q2, D2, D3 | 6 | 10 | 3.9e-3 | 16× |

- The Faust programs compute what the Rust model computes: within 3e-14 relative RMS, rendered by
  `faustprobe --double` from the same input (`crates/bs-engine/tests/export_faust_dk.rs`), and within 4e-16 for the
  programs with live controls, with the controls moved (`faustprobe --set`).
- The BJT regression tests in `dk.rs` compare `Cbe` with the engine at `vbe` of −0.1 nV, 0 and +0.1 nV.
  With `IKR = 10 µA` and `vbc = −2 V`, they check that every Jacobian entry stays finite and that the
  base-emitter charge and both its voltage slopes agree with the engine. A separate test checks the root
  and its Newton slope below, at and above `x = 0`. Run all three with
  `cargo test -p bs-engine --lib export_faust::dk::tests::bjt_`.
- Most of the difference with the engine is the fixed-step trapezoidal rule at 48 kHz against the engine's adaptive
  steps. At 192 kHz the overdrive stage comes to 1.6e-3 and the envelope to 1.4e-4.
- Oversampled, the overdrive stage at 48 kHz comes to 1.75e-3 (K = 2) and 4.0e-4 (K = 4), against the transient
  sampled at the high rate and decimated by the program's filter. The oversampled programs compute what the Rust model
  computes through the same filters within 6.4e-16 (the overdrive at K = 4, the limiter at 2, the JFET buffer at 3,
  the Baxandall with its pots moved at 2).
- Op-amps at their rails, the op-amp examples driven at 3 V peak (`crates/bs-engine/tests/export_faust_dk.rs`):
  `non-inverting-amplifier` comes to 3.7e-3 and peaks at 13.2 V (13.5 V less the drop in `rout` and the soft
  knee), `opamp-with-real-supplies` to 2.0e-3 and peaks at 9.80 V, the value of the transient analysis. Linearized,
  the same exports differ from the transient by 1.0 and 1.6, the whole signal. The programs compute what the Rust
  model computes within 2.1e-15, at 1× and oversampled 2×.
- The rest is the model: the multiplier's 1 MHz bandwidth, which the program leaves out, is a delay of 0.16 µs, the
  floor of 1e-3 to 2e-3 of the multiplier circuits at every rate.

Live controls, on 5 December 2026: the model with each control at 0, 1/4, 1/2, 3/4 and 1 of its range against the AC
analysis of the circuit with the control moved, 20 Hz to 20 kHz, largest relative difference (`verify-faust`, 48 kHz).
For a linear circuit the trapezoidal rule is the bilinear transform, so the model is exact to rounding.

| Circuit | Controls | Variable resistors | Against AC | Against tran (file positions) |
|---|---|---|---|---|
| `baxandall-bass-treble-tone-control-op-amp` | P1, P2 (op-amp linearized) | 4 | 1.3e-14, 5.9e-15 | 3.6e-4 |
| `guitar-pickup-volume-tone-controls-resonance-sweep` | RT, VR | 4 | 3.8e-14, 2.2e-14 | 1.4e-3 |
| `pot-dual-log-stereo-volume-control` | P1 (dual, log) | 4 | 1.6e-15 | 1.5e-5 |
| `pot-dual-pan-control-mono-to-stereo` | P1 (dual) | 4 | 6.9e-15 | 6.8e-6 |

The Baxandall follows the AC analysis within 1e-9 at all 25 pairs of positions of its two pots. A diode biased through
a live pot, moved from 0.5 to 0.25, matches the circuit exported at 0.25 within 2e-9, its DC included.

### `wdf`

Measured on 5 December 2026, `bspice verify-faust` with `"method": "wdf"` on the 12 examples of `examples/audio`,
`examples/filters` and `examples/diode-circuits` the method takes: 9 pass, 2 fail, 1 is refused (a second source).

| Circuit | Difference against tran (48 kHz) | `dk`, same circuit |
|---|---|---|
| `diode-soft-limiter` | 5.0e-5 | 5.0e-5 |
| `diode-clamper` | 3.4e-4 | |
| `half-wave-rectifier`, `-filtered` | 5.7e-6, 4.7e-6 | |
| `guitar-pickup-volume-tone-controls-resonance-sweep` | 1.4e-3 | 1.4e-3 |
| `pot-dual-pan-control-mono-to-stereo` | 6.8e-6 | 6.8e-6 |
| `rc-phase-shift-network-three-section-180-degrees-at-650hz` | 8.9e-3 (OUT) | |
| `rc-high-pass` | 9.5e-3 | |
| `zobel-network-flattens-loudspeaker-impedance` | 9.3e-5 | |
| `speaker-crossover-lc-2way` | 2.2e-2 (fails) | 2.2e-2 |
| `lc-butterworth-5th-order-low-pass-50-ohm-10mhz` | 2.2 (fails) | 2.2 |

- A WDF of a linear circuit is the trapezoidal rule, like `dk`: the two models agree within 1e-6 relative, and with
  the diodes at the root the WDF equals the converged `dk` model (`crates/bs-engine/tests/export_faust_dk.rs`). The
  two failures are the fixed 48 kHz step, the same with `dk`: the Butterworth is a 10 MHz filter, and the crossover
  needs a higher rate.
- The Faust programs compute what the Rust model computes within 2.1e-14 relative RMS (`faustprobe --double`).
- Speed (`faustprobe --double --time`, 440 Hz sine): the limiter runs 490 times faster than real time against 58 for
  `dk` with Newton (350 with `omega`), the half-wave rectifier 250 against 160. A linear circuit with live pots is
  slower than `dk`: the guitar pickup runs 1400 times faster than real time against 4600, as each sample recomputes
  the port resistances of the tree.

## `bspice verify-faust`

`bspice verify-faust` checks each export against the engine, one line per transfer or output, and exits with 1 when a
check fails or a circuit errs. A folder stands for its `.bsc` files.

- `sos`: the cascade, nothing dropped, against the AC analysis from 20 Hz to 20 kHz; largest relative difference,
  tolerance 1e-5.
- `dk`: the model against `analysis::tran` (maximum step a sixteenth of the sample period) on the circuit's own input
  sources, over its simulation time (10 to 50 ms), at 48 kHz; relative RMS difference, tolerance 1e-2. A source that
  moves during the comparison and is not an input is an error: the program would hold it at its DC value.
- `dk` with live controls and no nonlinear port: the model with each control at 0, 1/4, 1/2, 3/4 and 1 of its range
  (geometric steps for a log range), the others at their value in the file, against the AC analysis of the circuit with
  that value, from every input to every output, 20 Hz to 20 kHz; largest relative difference to the largest response,
  tolerance 1e-6. With nonlinear ports the small-signal response would need the operating point at each position, so
  only the transient check runs.
- `wdf` (`"method": "wdf"` in the sidecar): the model against `analysis::tran`, as for `dk`.

A `<name>.faust.json` file next to the circuit changes the defaults:

```json
{"method": "dk", "source": ["VIN", "VC"], "output": ["OUT"], "sr": 96000, "stop": 0.02, "tol": 0.005, "note": "why"}
```

or `{"skip": "why"}`. Two audio examples have one: the JFET attenuator, whose control voltage `VC` ramps and is a
second input, and the beeper driver, skipped. On 15 December 2026 `bspice verify-faust examples/audio` passes 29
circuits and skips 1.

`sr` in a sidecar takes a rate from 1 kHz to 768 kHz and `oversample` 1 to 16, whatever the method.

## Limits

The export is for analog audio circuits. It does not model logic and other event-driven parts (the 555, `fsm`, `adc`, `dac`,
`ctrl` scripts), switching circuits (a class-D stage switches far above any audio rate), vendor subcircuits that only
ngspice runs, encrypted models or tubes (the engine has no tube model): check the result with `bspice verify-faust` when
a circuit holds one. The cost per sample grows with the square of the states plus the ports. A pedal has 10 to 30 states and
runs far faster than real time; a power amplifier with many transistors is much slower. Temperature stays at the
circuit's setting, and noise sources are dropped.

- Live controls are resistances only: a capacitor's or a source's slider stays frozen. They are not smoothed, and the
  operating point of the nonlinear parts stays the one at the file's positions (see Live controls).
- Voltage sources only as inputs (ideal ones for `dk`: a battery with an internal resistance is refused), voltage
  probes only as outputs.
- `sos`: no distortion; stable circuits only (an oscillator or an integrator without DC feedback is refused); at most
  600 unknowns, the limit of the pole-zero analysis.
- An export refuses a sample rate outside 1 kHz to 768 kHz and an oversampling factor outside 1 to 16, whatever the
  method. A `dk` export also refuses a run that would build more than 10,000,000 samples (about 80 MB) to choose the
  iterations, such as many rates at once or 768 kHz with 16 times oversampling on many outputs. An export over a limit
  is refused before any rate-sized allocation, and the error names the limit.
- `dk`: oversampling adds 24 samples of latency.
- `dk`: OTAs and MOSFETs are linearized, and so are op-amps unless `--opamps rails` (which leaves out their slew
  rate); a BJT leaves out `NKF`, quasi-saturation (`RCO`) and the substrate diode (`ISS`), and its base resistance
  with RBM is one more expression per transistor in each Newton step, and one more port voltage (its current) with
  junction charges or with XCJC < 1 (20 to 30 % slower where XCJC alone asks for it); the junction charges follow the
  bias, but a transistor that stores charge for much less than a sample period needs oversampling (the Maestro FZ-1
  fuzz, whose 2N270s have TR = 1.56 µs: 1.62e-2 off the transient at 48 kHz, 2.66e-3 oversampled 2 times), and with the `table`
  and `omega` solvers the capacitances are fixed at the operating point; the Newton iteration has a fixed number of steps and solves its Jacobian without pivoting; the
  `table` and `omega` solvers take one port voltage only; a node that
  only ports touch (two diodes in series with nothing else at their junction) is held to ground by 1e-12 S, and the
  export notes it.
- `wdf`: series-parallel circuits only (no R-type adaptor), one ideal input source, one diode port at the root, no
  bias; capacitors, inductors and diodes without their parasitics.

## Code

| File | What it holds |
|---|---|
| `crates/bs-engine/src/export_faust.rs` | `interface` (inputs, outputs, controls), `live_capable`, `to_faust` and the `Method` choice, `sos_of` (the cascade), `fnum` (Faust number literals), the `dk` header |
| `crates/bs-engine/src/export_faust/dk.rs` | The `dk` method: port expressions (`Ex`, `eval`, `der`), `build` (the matrices, the variable resistors and the Woodbury factors `Wb`), `s_exprs` (S), `DkModel::run`, `run_at`, `mats_at`, `response`, `choose_iters`, `DkModel::faust` |
| `crates/bs-engine/src/export_faust/wdf.rs` | The `wdf` method: `build` (the parts, the series-parallel reduction, the root), `WdfModel::run`, `run_at`, `WdfModel::faust` |
| `crates/bs-engine/src/export_faust/verify.rs` | `verify`, `against_ac`, `against_tran`, `against_ac_controls` and the `.faust.json` `Spec` of `bspice verify-faust` |
| `crates/bs-engine/src/devices/semi/{diode,bjt,jfet}.rs` | `dk`, `dk_cap`, `dk_caps`, `dk_charges`: each device's parameters at its temperature (its charges as `DepQ` and transit times), its capacitances at a bias (the `table` and `omega` solvers' fixed capacitances), and a BJT's charges and transcapacitance (the test in `dk.rs` that the charges and their slopes are the engine's) |
| `crates/bs-engine/tests/export_faust.rs` | The `sos` tests of the table above, and a compile of every program (either method) with the Faust compiler |
| `crates/bs-engine/tests/export_faust_dk.rs` | `verify-faust` on the audio examples, the Faust programs against the Rust model with `faustprobe` (controls moved too; `tools/faust/README.md` says where the tools come from), the Baxandall at 25 pairs of pot positions, resistor sliders, `controls`, and small cases |
| `crates/bs-cli/src/main.rs`, `crates/bs-cli/src/sim.rs` | `bspice export-faust`, `--list` and `bspice verify-faust`; `export_faust_doc`, shared with the MCP tool |
| `crates/bs-cli/src/mcp.rs` | The MCP tool `export_faust` (`faust_doc`) |
| `crates/bs-wasm/src/lib.rs` | `exportFaust` and `faustInterface` for the UI; the options are read by `FaustOpts::from_json` |
| `ui/src/panels/export/ExportFaust.tsx`, `ui/src/engine/wasm.ts` | The File > Export Faust program dialog and its WASM calls |
| `ui/src/faust/` | The Faust compiler of the dialog's Compile button (libfaust from faustwasm in a worker), the player of the Faust tab and its link to the circuit (`ui/tests/faust-compile.test.mjs`, `ui/tests/faust-play.test.mjs`, `ui/tests/faust-link.test.mjs`) |
| `ui/src/panels/faust/`, `ui/src/state/faust.ts` | The Faust tab of the dock: Listen's program, test signal, live input, levels, sliders, meters |
| `tools/faust/verify.py` | The `sos` faustprobe rows of the table above: each program rendered and compared with its coefficients and with the analog cascade |
