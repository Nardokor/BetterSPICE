# Device types (contract for `.bsc`, engine, editor symbols)

Pin order is fixed per type. Pin currents are reported **into** the part. Defaults apply when a key is missing.

## Passive and sources

| type | pins | params (default) | notes |
|---|---|---|---|
| `res` | a, b | `r` (1000), `tol` | datasheet extras (`tc1`, `tc2`, `vc1`, `vc2`, `esl`, `cp`): see below |
| `cap` | a, b | `c` (1e-6), `ic` (none), `esr` (0), `esl` (0) | extras (`rleak`, `cbias`, `tc1`, `tc2`): see below |
| `ind` | a, b | `l` (1e-3), `ic` (none), `dcr` (0), `cp` (0), `rp` (∞) | extras (`srf`, `lisat`, `isat`, `tc1`, `tc2`): see below and DEVICES_EXT.md (`isat`: L(i) = l / (1 + (i/isat)²), a `lisat` curve wins) |
| `wireseg` | a, b | `len` (1 m), size: `mm2` (0.5) or `awg` or `d` (m), `material` cu / al, `temp` (20 °C) | plain wire: R = ρ(T)·len/A, L = 2e-7·len·(ln(2 len/r) − 0.75); simulates and exports as L + series R |
| `pot` | a, b, wiper | `r` (10000), `pos` (0.5), `r_end` (0.005·r, at each end) | variant sets the taper: `log` (audio), `rlog` (reverse log), else linear (`lin`, `trimmer`, `slide`, `rheostat`) |
| `xfmr` | p1, p2, s1, s2 | `lp` (1e-3), `ratio` (1), `k` (0.999) | coupled inductors |
| `xfmr_wdg` | one pin per terminal of every winding (named in `windings`) | `windings` (list), `core` (`lp`, `al`, `geom`), `lp` (1e-3), `k` (0.999), `al`, `ae`, `le`, `mur`, `lg`, `bsat`, `lsat`, `knee`, `rc`, ... | transformer with any windings and taps, saturating core, leakage, DCR, capacitance, core loss: [TRANSFORMER.md](TRANSFORMER.md) |
| `switch` | a, b | `closed` (1), `ron` (0.01), `roff` (1e9) | clicking toggles |
| `vswitch` | a, b, c+, c− | `von` (1), `voff` (0), `ron` (0.01), `roff` (1e9), `hold` (0), `ic` (0) | `hold` 1: SPICE's switch with hysteresis, on above von, off below voff, its state kept between them, `ic` 1 starts it on. `hold` 0: smooth transition between voff and von, no hysteresis: ln g moves from ln(1/roff) to ln(1/ron) along 3u² − 2u³, u = (vc − voff)/(von − voff) clamped to 0..1 (von below voff turns it on at low control). Exported to ngspice (0.8.0) as a B source with the same law, compared point by point by verify |
| `fuse` | a, b | `irated` (1), `itrip` (minimum fusing current: 1.6 very fast, 1.9 fast / slow, 1.3 breaker × irated), `i2t` (0.15 very fast, 0.7 fast, 6.5 slow, 20 breaker × irated²), `k_body` / `tau_body` (slow 0.3 / 200 s: time-lag body node), `ibreak` (breaking capacity, none), `t_arc` (0), `replaced` (Replace fuse count), `r` (0.1/irated^1.3 cold), `r_hot` (4), `vrated` (250), `imag` (10·irated, breaker), `t_open` (98 °C; 70 thermostat), `t_close` (t_open − 15), `t_amb` (25), `rth` (50 °C/W), `tau_th` (10 s), `roff` (1e9), `blown` (0) | variant `veryfast` \| `fast` \| `slow` \| `breaker` (I²t melting, breaker also trips at once above `imag`; see DEVICES_EXT A8 for the datasheet check), `thermal` (open when `t_amb` ≥ `t_open`), `thermostat` (self-heating, recloses at `t_close`); no variant: `r` (0.01), opens at once above `itrip` (1). At the operating point no fuse opens on its current: it is the state at t = 0, so an overloaded fuse is shown closed and cold (W_RATING) and opens in the transient, which is also what the ngspice export (the cold resistor) gives (DEVICES_EXT A8) |
| `vdc` | +, − | `v` (5) | |
| `vsin` | +, − | `amp` (5), `freq` (50), `offset` (0), `phase` (0, degrees), `delay` (0, s) | before `delay` the value holds where the sine starts (offset + amp·sin(phase)); exports as SPICE SIN with TD. Edited live (a slider or a typed value) the sine keeps its angle, so a new `freq` continues the cycle instead of jumping by whole turns (the stored `phase` moves by the difference) |
| `vpulse` | +, − | `v1` (0), `v2` (5), `delay` (0), `rise` (1e-9), `fall` (1e-9), `width` (5e-6), `period` (1e-5) | PWM / clock; times must be ≥ 0 (E_PARAM names the key); rise + width + fall longer than the period warns `W_PARAM` with the largest width or the smallest period that fits. Edited live, a new `period` keeps the place in the cycle |
| `vpwl` | +, − | `points` ([[0,0]]), `td` (0, s), `r` (unset, s) | array of [t, v]; `td` starts the list that much later (the first value holds until then); `r` (SPICE `r=`) repeats the section from time `r` to the last point forever after the last point (`r` = 0 repeats the whole list); an `r` outside the list warns `W_PARAM` and the list plays once. SPICE export `PWL(...) r= td=` |
| `vfunc` | +, − | variant / `wave` square \| sine \| triangle \| sawtooth; `freq` (1e3), `vpp` (5), `levels` from0 (0…vpp) \| centred (±vpp/2) \| custom (`offset` = mid level), `duty` (0.5: square high time at the 50 % level, triangle rising part), `rise`, `fall` (1e-9; sawtooth fall), `phase` (deg, advances), `delay` (s: every wave holds its start-of-period level until then; the sine holds the mid level) | function generator; square/triangle/sawtooth are exact PWL pulses (SPICE PULSE on export) |
| `vsquare` | +, − | `vlo` (0), `vhi` (5), `freq` (1e3), `duty` (0.5, high time at the 50 % level), `rise`, `fall` (optional, s), `delay` (0, s: low until then) | simple square wave; unset `rise` / `fall` give 1 ns edges, set ones are clamped to 1 ps … 45 % of the period and the duty stays measured at the 50 % level |
| `ifunc` | +, − | as `vfunc` with `ipp` (2e-3) | current function generator; current leaves the + pin |
| `idc` | +, − | `i` (1e-3) | current leaves the + pin into the circuit |
| `isin` | +, − | `amp` (1e-3), `freq` (50), `offset` (0), `phase` (0), `delay` (0) | as `vsin`; current leaves the + pin |
| `vcvs` | +, −, c+, c− | `gain` (1) | E |
| `vccs` | +, −, c+, c− | `gm` (1e-3) | G |
| `ccvs` | +, −, s+, s− | `rt` (1000, Ω) | H: V(+, −) = rt · I(sense). The sense port s+ to s− is a 0 V branch (an ideal ammeter): wire it in series with the branch to sense; the current into s+ is positive. Readout `i_sense`. SPICE export: `V<id>_SENSE s+ s− 0` plus `H<id> + − V<id>_SENSE rt` |
| `cccs` | +, −, s+, s− | `gain` (1) | F: gain · I(sense) flows into + and out of − through the source (as `vccs`); sense port as `ccvs`. Readout `i_sense`. SPICE export: `V<id>_SENSE` plus `F<id> + − V<id>_SENSE gain` |
| `gnd` | a | `net` (""), `r_iso` (1e9), `c_iso` (1e-11) | no name (or `GND` / `0`): joins net 0. A name (`ISO1`) makes an isolated ground domain, tied to net 0 only through `r_iso` ∥ `c_iso` (SYMBOLS.md rule 3a); variant `iso` is the library's isolated-ground symbol |
| `battery` | +, − | `v` (3.7), `r` (0.05), `capacity_ah` (2); with a chemistry variant also `soc` (0.8), `cells` (1; 3 for `lipo_pack`), `r1` (0.02), `c1` (2000 F) | variant `liion` \| `lifepo4` \| `nimh` \| `alkaline` \| `coin` \| `leadacid` \| `lipo_pack`: open-circuit voltage = cells × the chemistry's curve at `soc`, `soc` falls with the charge drawn (`capacity_ah`), polarisation `r1` ∥ `c1` in series with `r` (coin `r` 15 Ω). Setting `v` pins the voltage (no discharge). No variant: a fixed `v` behind `r` |

ngspice's names of the source parameters are read too (a hand-written file, a converted netlist, an agent): `vpulse` `td`, `tr`, `tf`, `pw`, `per` (PULSE) are `delay`, `rise`, `fall`, `width`, `period`; `vsin` / `isin` `vo`, `va`, `td`, `fc` (SIN, SFFM, AM) are `offset`, `amp`, `delay`, `freq`. The file opens with the BetterSPICE names; a part that sets both names uses its own one and warns `W_PARAM_KEY`.

Inspector sliders of the waveform sources: the square and pulse types (`vsquare`, `vpulse`, `vfunc` / `ifunc` as a square) show sliders for frequency (`period` and `width` for `vpulse`), duty cycle, rise time and fall time; the sine types (`vsin`, `isin`, `vfunc` / `ifunc` as a sine) for frequency, phase and DC offset. They edit the running simulation, one undo step per drag; a typed value works as before, and the small slider button beside a label hides one.

Duty cycle (from 1.0.0): every square and pulse source shows its duty in %, next to its frequency or period, in the Inspector, on the schematic label and in the Measurements value column ("0 V–5 V · 1 kHz · 27 %"). It is the high time at the 50 % level over the period, the same as the `duty` measurement and the scope's Duty column. `vsquare` and `vfunc` / `ifunc` as a square store it as `duty` (0 to 1, edited in %). `vpulse` stores `period` and `width`: its Duty cycle field and slider sit under Pulse width and read (width + (rise + fall) / 2) / period; typing or dragging a duty sets `width` (period and edges stay), and a new width, period or edge moves the duty. A vpulse duty runs from (rise + fall) / 2 over the period (width 0) to 1 minus that (the width that leaves only the edges); outside that it is refused with the limit. The engines' duty readouts (`out_duty` of `pwmgen`, `out<k>_duty` of `ctrl` and `timer_pwm`, `<pin>_duty` of the MCU's `pwm()` / `analogWrite` pins) show in the Inspector's Live values in % ("Duty cycle PB1 42.5 %"), and over the pin on the schematic. The gate-drive models report the duty and period of their outputs too, as `<pin>_duty` (0 to 1) and `<pin>_period` (s) under the symbol's pin name: `gatedrv` `OUT_duty` (low, isolated), `HO_duty` (high_boot), `HO_duty` and `LO_duty` (half_bridge); `pwmctl` and `ledctl` `GATE_duty` (and `HO_duty`, `LO_duty` with `sync`); `hbridge` `OUT1_duty` and `OUT2_duty` (the time the high side drives the output); `uc384x` `OUT_duty`. Each is the last full switching cycle's: the time from the start of a rise to the start of the next fall over the time from that rise to the next one (the high time at the 50 % level for edges of equal length); before the first full cycle, and once the output has stood still for three periods, the duty is the present level (0 or 1) and the period 0. They are readouts only: nothing the engine solves depends on them, and the WASM, native and JS engines give the same.

### Power flag with a voltage (0.7.0)

Not a part but a flag field: `power: [{ net, at, v }]` (volts, any sign; `style` `gnd` never). The netlister adds one
ideal `vdc` `PWR_<net>` from the net to the main ground per net that has a flag with `v` (SYMBOLS.md rule 3b); live
edits of `v` go through `set_param("PWR_<net>", "v", x)` in place. Exported to SPICE as an ordinary `V` source to 0.
The id writes `+` as `P` and `-` as `N`, and any other character that is not a letter, digit or `_` as `_` (0.8.0:
`+5V` is `PWR_P5V`, `-5V` is `PWR_N5V`, so a split supply drawn with flags has two sources; both had been `PWR__5V`).
The rule is `circuit.rs power_source_id` in Rust and `powerSource.ts powerSourceId` in the UI.

### Datasheet parameters of passives and sources (0.7.0)

A part that sets none of these keys is the plain part above, with the same stamps and results as before; setting one routes the part through `crates/bs-engine/src/devices/passive_x.rs` (and the sources' own code). Every value is in the Inspector (Parameters or All parameters, with the unit and a note) and is exported to ngspice (`export.rs`); `verification/params/` holds the circuits that compare each with ngspice (`bspice verify verification/params`).

| part | key (default) | meaning | ngspice |
|---|---|---|---|
| `res`, `cap`, `ind` | `tc1` (0, 1/°C), `tc2` (0, 1/°C²), `temp` (27 °C), `tnom` (27 °C) | value × (1 + tc1·ΔT + tc2·ΔT²), ΔT = `temp` − `tnom` | instance `tc1 tc2 temp`, model `tnom` |
| `res` | `vc1` (0, 1/V), `vc2` (0, 1/V²) | R(v) = r (1 + vc1·v + vc2·v²), v across the resistive element; the factor is held at 0.001 or more | behavioural `R='…'` |
| `res` | `esl` (0, H), `cp` (0, F) | series inductance, capacitance across the whole part | `L` and `C` cards |
| `cap` | `esl` (0, H) | equivalent series inductance (engine and export as before; now in the Inspector) | `L` card |
| `cap` variant `supercap` | `r2` (10 × `esr`, Ω), `c2` (0.1 × `c`, F) | the slow branch: `r2` in series with `c2`, across the part (charge redistribution); read by devices/ext/board.rs | `R` and `C` cards |
| `cap` | `rleak` (0 = none, Ω) | insulation resistance across the capacitor proper (after ESR) | `R` card |
| `cap` | `cbias` ([[V, ratio]], none) | DC-bias derating curve: small-signal capacitance = `c` × ratio(abs v). The charge is q(v) = c·sgn(v)·∫₀^|v| ratio, so the same capacitance is seen by a large signal; points are linear, the ends are flat | `q='…'` expression |
| `ind` | `cp` (0, F), `rp` (∞, Ω) | winding capacitance and parallel loss (engine and export as before; now in the Inspector) | `C`, `R` cards |
| `ind` | `srf` (0 = none, Hz) | self-resonant frequency: `cp` = 1 / (L (2π·srf)²) when `cp` is not given | `C` card |
| `ind` | `lisat` ([[A, ratio]], none) | saturation curve: small-signal inductance = `l` × ratio(abs i); the flux is the integral, v = L(i)·di/dt | `L='…'` expression |
| `vdc`, `vsin`, `vpulse`, `vpwl`, `vsquare` | `rs` (0, Ω) | series resistance of a real source (a battery keeps `r`) | `R` card in the + lead |
| `vsin`, `isin` | `theta` (0, 1/s) | damping: amplitude × exp(−theta·(t − delay)) | SIN `theta` |
| `idc`, `isin` | `rp` (0 = none, Ω) | parallel (output) resistance of a real current source | `R` card across it |
| `vsin`, `isin` with `wave` = `exp` | `v1` (0), `v2` (5 V / 1 mA), `td1` (0), `tau1` (1e-3), `td2` (td1 + 1e-3), `tau2` (1e-3) | EXP: v1 until td1, then towards v2 with tau1, from td2 back towards v1 with tau2 | `EXP(v1 v2 td1 tau1 td2 tau2)` |
| `vsin`, `isin` with `wave` = `sffm` | `offset` (0), `amp`, `freq` (1e3, carrier), `mdi` (5), `fs` (100) | offset + amp · sin(2π freq t + mdi · sin(2π fs t)) | `SFFM(vo va fc mdi fs)` |
| `vsin`, `isin` with `wave` = `am` | `amp`, `oc` (0), `fm` (100), `freq` (1e3), `delay` (0) | amp · (oc + sin(2π fm (t − delay))) · sin(2π freq (t − delay)) from `delay`, 0 before | `AM(va oc fm fc td)` |
| every independent source | `ac_mag` (1), `ac_phase` (0, °) | the small-signal drive when this is the source an AC analysis sweeps (`bspice ac --source`). Noise, Loop gain and Pole-zero do not use it, by design: input-referred noise and the poles and zeros are per unit of the source (ngspice `.noise` and `.pz` ignore `AC mag phase` too, checked in `crates/bs-cli/tests/p2_ngspice.rs`) and loop gain is a ratio of two responses to one injected test source | `AC mag phase` |
| `vcvs`, `vccs`, `ccvs`, `cccs` | `poly` (none): coefficients `p0 p1 p2 ...` as a list or text | SPICE POLY source: the output is a polynomial of the control quantities (voltages for E / G, sense currents for H / F). One control uses the four pins: `p0 + p1 x + p2 x^2 + ...`. n controls (2 to 4) use variant `poly<n>` with pins `+ - c1+ c1- c2+ c2- ...` (`s1+ s1- ...` for H / F) and the terms in ngspice order: constant, then each degree with the exponent of x1 running from high to low (n = 2: `p0 + p1 x1 + p2 x2 + p3 x1^2 + p4 x1 x2 + p5 x2^2 + p6 x1^3 + ...`). Missing trailing coefficients are 0. Gain keys and limits are ignored. AC uses the gradient at the operating point. The editor draws the variants as a box with the output pins above and below, the control pairs down the left edge labelled 1+ 1- 2+ 2- ... (s1 s2 ... with an ammeter bar for H / F), and POLY with the letter E, G, H or F in the box. The JS fallback engine runs them too (`ui/tests/p2-js-poly.test.mjs`) | `E / G / F / H ... POLY(n) ...` |
| `vcvs` | `vmin`, `vmax` (none) | output = limit(gain · v(c+, c−), vmin, vmax); either may be left out | `vol='limit(…)'` |
| `vccs` | `imin`, `imax` (none) | output current = limit(gm · v(c+, c−), imin, imax) | `cur='limit(…)'` |
| `bsrc` | `out` ("i" / "v"), `expr`, `ns` (0) | behavioural source (V4, `devices/bsrc.rs`, JS `j6/bsrc.ts`): SPICE's `B` source and the `E` / `G` `VALUE` / `TABLE` sources of vendor networks (`bspice models equiv` writes them; not on the part palette). Pins `+ -`, then the control pins the expression reads, then one `s+ s-` pair per sensed current (`ns`, each a 0 V branch). `out = "i"`: `expr` flows from + through the source to − (SPICE `B n+ n- I=`); `"v"`: V(+) − V(−) = `expr`. Grammar of ngspice-47's B source, precedence measured on the dll (lowest first): `c ? a : b`, `\|\|`, `&&`, `== !=`, `< > <= >=`, `+ -`, `* /`, unary `- + !`, `^` / `**` (left associative, binding tighter than a unary minus: −2^2 = −4, 3^2^0.5 = 3). Operands: plain numbers, `v(k)` (pin k to ground), `v(j,k)`, `i(k)` (sense branch k), `time` (0 at a DC point), the constants `pi` and `e` (1.0.0). Functions abs sqrt exp ln log log10 sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh floor ceil int nint sgn u uramp min max pow pwr limit if pwl (number points, end segments continued). ngspice's numbers where they are not IEEE's: a / b by b ± 1e-32 (1/0 = 1e32), a negative base only with an exponent within 4.5e-11 of an integer (else 0), pow(0, −1) = 0, u(0) = 0.5, nint half to even, ln(0) = −1e99; where ngspice stops (ln or sqrt of a negative number, overflow) the part goes on with a finite number. One Newton stamp of the value and its exact derivatives for op, transient and AC | `B` with the same text |
| `dnet` | `net` | digital network (`devices/dnet.rs`, JS `j6/dnet.ts`): the gates, latches and flip-flops of a vendor logic model as one event-driven part (`bspice models generic` writes it; not on the part palette). Pins by number, all against ground. `net` holds one element per line, split by `;`. Digital nodes are numbers from 0, `~4` reads node 4 inverted, `-` is an open port, times in s (1 ns when left out). `adc PIN NODE low high rise fall`: input, unknown between the two levels. With `low` above `high` it is a Schmitt input: 1 from `low`, 0 down to `high`, held between them. `dac NODE PIN low high unknown trise tfall`: output, a voltage source with a smooth edge. `and`, `nand`, `or`, `nor`, `xor`, `xnor`: `IN.. > OUT rise fall`. `buf`, `inv`: `IN > OUT rise fall`. `tri IN EN > OUT delay`. `oc IN > OUT open fall`, `oe IN > OUT rise open`. `pu > OUT`, `pd > OUT`: resistive 1 and 0. `dff D CLK S R`, `tff T CLK S R`, `jkff J K CLK S R`, `srff S R CLK S R`: `> Q QN clk set reset ic rise fall`. `dlat D EN S R`, `srlat S R EN S R`: `> Q QN data en set reset ic rise fall`. Pin numbers count from 0. Values are 0, 1 and unknown, the strongest driver of a node wins. Rules and event times as ngspice 47 measured them: set, reset, enable and clock act at a firm 1 only, set with reset gives unknown. |

Curves are stored on the part as an array of `[x, y]` pairs in SI units, sorted by x (a ratio is 1 for the nominal value). The Inspector draws them with the curve editor (`ui/src/panels/inspector/CurveEditor.tsx`): a table of points, add / insert / delete, a datasheet table pasted from a spreadsheet or a PDF (tab, comma or space separated, a header line is skipped, `%` and SI prefixes allowed), a live preview of the curve the engine uses, undo as one step. The engine reads a curve with `devices::curve::Curve::read` and `Curve::at`, which interpolate as the editor's preview does (piecewise linear, linear in log x or log y for a log axis, flat beyond the ends).

## Ratings and the derating report

A rating is a note on the part: a key beside `p`, never a parameter inside `p`. A level-2 MOSFET has a `vmax`
model parameter of its own and a Darlington array an `imax`; those are not ratings. The simulation never reads the
rating keys, and a part without one is never warned about. The engine's rating check
(`crates/bs-engine/src/stress.rs`, `check_op` / `check_waves`) compares them on a finished operating point or
transient and warns with `W_OVER_POWER`, `W_OVER_VOLTAGE` or `W_OVER_CURRENT`; the derating report
(`bspice derate`, MCP `get_derating`, the report's Derating and smoke section) judges every non-ground part
against every rating its kind carries, as a percent of it (PASS / DERATE / SMOKE). Both use this one key table,
figure and sign rule. The separate `W_DIODE_ACROSS_SOURCE` warning needs no rating and is not part of the derating
report.

| Key | Unit | Part kinds and variants | Figure compared | Statistic |
|---|---|---|---|---|
| `prated` | W | `res`, `pot`; `diode` variant `zener` | power taken in: V(first pin) − V(last pin) times the current into the first pin for a two-pin part, Σ V(pin)·I(pin) over the pins for more | absolute value, peak over the run; the `W_OVER_POWER` warning uses the largest average over 1 % of the run (the derating report also gives it as `avg` / `avgPercent`) |
| `vwork` | V | `cap`, every variant | V(first pin) − V(last pin) | absolute value, peak |
| `iwork` | A | `ind` | current into the first pin | absolute value, peak |
| `ifmax` | A | `diode` except variants `tvs` and `varactor`; `led` | current into the first pin, forward direction only (a reverse-biased diode reads 0) | peak of the positive part |
| `vrmax` | V | `diode` except variants `zener`, `tvs` and `varactor` | V(first pin) − V(last pin), reverse direction only (a forward-biased diode reads 0) | peak of the reverse voltage as a positive size, max(−V) |
| `vmax` | V | `npn`, `pnp`, `nmos`, `pmos`, `njf`, `pjf`, `igbt`, every variant | V(first pin) − V(last pin) | absolute value, peak |
| `imax` | A | the same seven transistor kinds | current into the first pin | absolute value, peak |
| `pmax` | W | the same seven transistor kinds | power taken in, as `prated` | absolute value, peak (the warning's average as `prated`) |
| `vreverse` (derived, no part key) | V | `cap` variants `polarized`, `tantalum`, `polymer` and `supercap` that also carry `vwork` | max(−V) across the part | peak; compared with the fixed 0.5 V a polarised part takes, so its percent is a margin, not a user rating |

The figure follows the pin order in this file: a resistor's `a` to `b`, a diode's anode to cathode, a BJT's
collector to emitter, an NMOS's drain to source (`V(first pin) − V(last pin)`, pin currents into the part). A
`tvs_bi` diode is the one variant the table does not name specially: it gets `ifmax` and `vrmax` like a plain
diode. A value is a number or SI text (`"50m"`), and must be finite and over 0; a missing, zero, negative or
unreadable value is not a rating.

A rating is set in the Inspector (the rating fields) or written beside `p` in the `.bsc`:

```json
{"id": "R1", "type": "res", "pins": [[0, 0], [4, 0]], "p": {"r": 1000}, "prated": 0.05}
```

The kind decides, not the key: a `prated` typed on a fuse is ignored, and the part reads "no rating". Every kind
not in the table above carries no rating, including all sources (`vdc`, `vsin`, `vpulse`, `vpwl`, `vsquare`,
`vfunc`, `ifunc`, `idc`, `isin`, `vcvs`, `vccs`, `ccvs`, `cccs`, `bsrc`, `battery`), `switch` / `vswitch`, `relay`,
`fuse`, `pptc`, `motor` / `stepper`, `lamp`, `speaker` / `buzzer`, `conn`, `opamp`, `comparator`, `vref`, `reg`
(every kind), `timer555`, `logic` gates, `mcu`, `ctrl` blocks, `xfmr` / `xfmr_wdg`, `xtal` / `resonator`,
thermistors and `ntc`, `mov`, `darr`, `adc`, `dac`, `pll`, `cmc`, `tline`, the wire (`wireseg`) and every ext
block. The `tvs` and `varactor` diode variants are excluded by the table above. In the derating report such a part
is listed as `NO RATING`, never left out; a bypassed part is `NOT CHECKED` with the note `bypassed` (it is not in
the circuit, so its rating cannot be read). Ground symbols carry no rating either and are the one kind the report
leaves out (a ground is not a part to judge).

On a report row, the worst figure over the run is the verdict: SMOKE when it is over 100 % of the rating
(strictly: exactly 100 % is not a smoke; at the default 80 % limit it is a derate), DERATE when it is over the
derating limit, PASS otherwise. The report's `--limit` and the MCP `limit` set that limit. How to run it:
[AGENT_API.md](AGENT_API.md#derating-and-smoke-report); how to read it: [USER_GUIDE.md](USER_GUIDE.md#write-a-report).

## Junction self-heating

A diode, LED, BJT, MOSFET (level 1 to 3 and VDMOS), JFET, IGBT (channel and diodes), generic regulator (`reg`), `ldo` (its `tc` / `tc2` output drift follows Tj), voltage reference (`vref`) or op-amp with a thermal resistance heats itself: Tj = Ta + P Rth, and the temperature-dependent parameters of its model follow Tj. Off by default: a part with none of the keys below is not wrapped at all and every result is bit-identical to a run without this feature (`crates/bs-engine/src/devices/selfheat.rs`).

| keys | unit | meaning |
|---|---|---|
| `rth_ja` | K/W | junction to ambient. When absent, `rth_jc` + `rth_ca` is used. Without a resistance there is no self-heating |
| `rth_jc`, `rth_ca` | K/W | junction to case, case (heatsink) to ambient |
| `cth` | J/K | thermal capacitance of the junction (0 = none: Tj follows the power at once). The time constant is Rth Cth |
| `tamb` | °C | ambient. Default: the part's `temp`, else its own default device temperature: 25 for `reg`, `ldo`, `vref` and `opamp`, 27 for the diodes and transistors |

P is the sum of V times I over the pins. The operating point (and a transient without `cth`) finds the fixed point Tj = Ta + P(Tj) Rth inside the Newton iteration, which counts as converged only when Tj moves by less than 2 mK (the temperature moves, at most 10 K at a time, only between Newton solutions that already agree on the voltages, so a stiff model is not thrown around by the power of a wild iterate). A transient with `cth` takes the thermal equation C dT/dt = P - (T - Ta)/Rth with the trapezoid rule, implicit in the power of the iterate. The model sees `temp` = Tj, so the per-model temperature keys (`tnom`, `xti`, `eg`, `tcvth`, ...) apply as for a part with that `temp`. Tj is clamped at 400 °C. The live value `tj` (junction temperature) is in the Inspector live values and in the frame readouts. The ngspice export writes the VDMOS thermal network (`thermal` instance, `RTHJC`, `CTHJ`, an ambient source on the case node) for VDMOS parts only, other models export at their ambient `temp` without self-heating. The browser's JS fallback engine heats `reg`, `vref` and `opamp` (the parts it gives a temperature) with the same keys, once per accepted step and so one step behind the power, and shows `tj`; its diodes, transistors and MOSFETs have no temperature model there, so they do not heat, and it has no `ldo`. Checked in `crates/bs-engine/tests/p2_selfheat.rs` against the hand calculation (steady state `Tj = Ta + P Rth` and the model at that temperature, the 63.2 % rise at one time constant) and in `crates/bs-cli/tests/p2_ngspice.rs` against ngspice's VDMOS thermal model (operating points to 0.2 %, a heating transient to 0.03 %).

## Loss model of MOSFET, IGBT and diode

`loss_model` = 1 on an `nmos`, `pmos`, `igbt` or `diode` (not `zener`, `tvs`, `tvs_bi` or `varactor`) runs the part as an ideal switch and adds up its losses from the headline figures of its datasheet. Without the key nothing changes, bit for bit (`crates/bs-engine/src/devices/loss.rs`, twin `ui/src/engine/js/loss.ts`).

| key | unit | parts | meaning | default |
|---|---|---|---|---|
| `loss_model` | | all | 1 = loss model | 0 |
| `lm_ron` | Ω | MOSFET | Rds(on) at the working temperature, both current directions | `rds_on`, else by class |
| `lm_vce` | V | IGBT | Vce(sat) at `lm_itest` | `vce_sat`, else 1.5 |
| `lm_vf` | V | all | forward voltage of the diode, body diode or freewheel diode at `lm_itest` | `vf` (diode), `fwd_vf` (IGBT), else by class |
| `lm_rd` | Ω | IGBT, diode | slope of the drop: v = drop + `lm_rd` (i − `lm_itest`) | 2 % of the drop at `lm_itest` |
| `lm_eon`, `lm_eoff` | J | MOSFET, IGBT | turn-on and turn-off energy at `lm_itest`, `lm_vtest` | by class |
| `lm_err` | J | all | recovery energy of the diode, body diode or freewheel diode (`fwd` = 1) | by class |
| `lm_itest`, `lm_vtest` | A, V | all | current and voltage at which the datasheet gives the energies | by class |

The gate turns the switch on above `vto` (`vth` for an IGBT) and off 10 % below it, and the instant is found as an event, so the losses do not depend on the step. Everything open leaks 1 nS and `bv` clamps when set. The junction, charge and capacitance keys of the analog model take no part.

**Formulas.** Conduction loss is the integral of v·i. Every switching event adds E = E_test · (I / `lm_itest`) · (V / `lm_vtest`), so a hard-switched converter loses (Eon + Eoff + Err) · f. The ideal switch has no transition of its own, so V and I are read over the overlap time tw = 2 E_test / (V_test I_test): turn-on takes V at the gate edge and I at tw later, turn-off takes I at the edge and V at tw later, recovery takes the largest diode current of the last tw and the reverse voltage tw after the current ends. A switch that turns on into its conducting body diode, a channel that carries reverse current and a diode that ran empty before it is reversed therefore cost nothing. The switch pays `lm_eon` and the diode pays `lm_err`, so one commutation is never counted twice.

**Limits.** The straight line is exact at the test point. Real parts bend: SEMIKRON AN 1403 gives E ~ V^1.2 to V^1.4 for an IGBT and I^0.5 to I^0.6, V^0.6 for a freewheel diode. Take the figures near the working point. Capacitors across the switch add no turn-on loss, forward recovery is not included, and `lm_ron` does not follow the gate voltage or the temperature.

**Readouts** (probe or `@M1[p_loss]`): `p_loss` = `p_cond` + `p_sw` (W, averages of the last switching period), `e_on`, `e_off`, `e_rr` (J, the last event), `e_cond`, `e_sw` (J, since the start) and `tj` with a thermal resistance (`rth_ja` and the other keys above). The `loss` measurement gives the average loss of one part or of all. `pmax` counts the switching loss. The ngspice netlist carries the ideal switch without the losses, and there is no Faust export.

## Tolerance analysis keys

The Tolerance analysis (Monte Carlo and worst case, `crates/bs-engine/src/tolerance.rs`) varies resistors (`r`), capacitors (`c`), inductors (`l`), DC sources, batteries and references (`v`), `ldo` (`vset`) and DC current sources (`i`) through `tol` as before. It now also varies the parts below when they set the tolerance key (a part without it is exact). `tolDist` is `gauss` (the tolerance is the 3-sigma limit, draws cut at ±3 sigma) or `uniform`, for every kind. Relative keys are percent of the value, absolute keys are in the unit of the varied key.

| part | tolerance key | varies | kind |
|---|---|---|---|
| `reg` | `tol` (%) | `vset` | relative |
| `buckic`, `boostic` | `tol` (%) | `vref` (default 0.8 V / 0.6 V) | relative |
| `opamp`, `comparator`, `inamp`, `csa` | `vos_max` (V) | `vos` | absolute |
| `led`, `diode` | `vf_tol` (V) | `vf_dev`, the shift of the forward voltage at fixed current (the saturation current scales by exp(-vf_dev / (n Vt))) | absolute |
| `diode` (zener) | `bv_tol` (%) | `bv` | relative |
| `xtal`, `osc` | `ppm_tol` (ppm) | `ppm` | absolute |
| `resonator` | `tol` (%) | `freq` | relative |
| `xfmr`, `xfmr_multi` | `ratio_tol` (%) | `ratio` | relative |
| `timer555`, `timer556` | `kthr_tol`, `ktrig_tol` (%) | `kthr`, `ktrig` | relative |
| `ntc` | `tol`, `beta_tol` (%) | `r25`, `beta` | relative |
| `ptc` | `tol` (%) | `r25` | relative |
| `rtd` | `tol` (%) | `r0` | relative |
| `asensor` | `sens_tol` (%), `offset_tol` | `sens`, `offset` | relative, absolute |
| `hall` | `sens_tol` (%) | `sens` | relative |
| `solar` | `tol` (%) | `isc` | relative |
| `adc`, `dac` | `ofs_max` (LSB), `gain_max` (%) | `ofs_lsb`, `gain_err` | absolute |

Draws: the kinds of the first release (R, C, L, sources, batteries, references, `ldo`) draw exactly the numbers they always did from the stream of the seed. The kinds above draw from a second stream of their own, so adding such a part never changes the value of any other part and an old circuit and seed give the same runs. Checked in `crates/bs-engine/tests/p2_tolerance.rs`: the stream of the old kinds against a copy of the first release's algorithm, the spread of a 1 % divider (4000 runs) and of an op-amp offset, a regulator and an LED against the closed-form sigma (gauss: tol / 3 corrected for the cut at ±3 sigma, uniform: tol / sqrt 3) within 4 to 6 %.

## Semiconductors

| type | pins | params (default) | variants |
|---|---|---|---|
| `diode` | anode, cathode | `is` (1e-14), `n` (1), `rs` (0), `bv` (inf), `ibv` (1e-3), `cj0` (0), `tt` (0); plus every ngspice level-1 diode parameter (see "Full SPICE device models" below) | `rectifier`, `signal`, `schottky`, `zener`, `tvs`, `varactor` (symbol only; physics from params) |
| `led` | anode, cathode | `color` ("red"; orange, yellow, green, blue, white, uv, ir); `is`, `n`, `rs` default by colour: red 1e-18 / 1.9 / 2, orange / yellow 1e-19 / 1.9 / 2, green 1e-20 / 2.0 / 2, blue / white / uv 1e-22 / 2.6 / 2, ir 1e-16 / 1.6 / 1; plus the diode parameters; `vf_tc` (V/K): the forward-voltage tempco, default by colour: red / orange / yellow / amber -2.5 mV/K (OSRAM LO M67F, LY T676), green / blue / white / UV -3.0 mV/K (InGaN: Kingbright -2.9), IR -1.3 mV/K (OSRAM SFH 4248). Unless `eg` is given, EG = Vj - XTI Vt - T TC with Vj the junction voltage at `if_test` (20 mA) of the part's own IS, N, RS, so the level-1 IS(T) law gives that tempco (with the silicon 1.11 eV a white LED at 20 mA rose from 3.184 V at 27 °C to 3.560 V at 85 °C, now 3.008 V). The JS fallback engine has no diode temperature law | glow ∝ current |
| `npn`, `pnp` | c, b, e | `is` (1e-14), `bf` (100), `br` (1), `vaf` (inf), `rb` (0), `cje` (0), `cjc` (0); plus the full ngspice Gummel-Poon set | `darlington` (symbol) |
| `nmos`, `pmos` | d, g, s [, b] | `vto` (2 / −2), `kp` (0.1), `lambda` (0.01), `bodyDiode` (1 for power), `cgs` (0), `cgd` (0), `rg` (0), `rds_on` (derived); `cgdmax`, `cgdmin` (0) and `a` (1) for the VDMOS gate-drain curve in place of `cgd`; `level` 1/2/3 with all ngspice MOS1/2/3 parameters, `level` 7, 8 or 49 with the BSIM3v3.1 and 3.2 parameters, or `vdmos` (variant or param) for the ngspice VDMOS. A new part is placed with the capacitances of a real part of its class (see "Generic MOSFET and IGBT defaults" below) | `enh` (default), `dep` (depletion: vto sign flipped), `4pin` (adds bulk pin b), `power` (3-pin, body diode drawn), `gan`, `sic` (symbols) |
| `njf`, `pjf` | d, g, s | `vto` (−2 / 2), `beta` (1e-3), `lambda` (0); plus every ngspice JFET (level 1) parameter | |
| `igbt` | c, g, e | `vth` (5), `kp` (1), `vce_sat` (1.5), `cgs` (0), `cgd` (0); a new part is placed with `cgs` 0.9 nF, `cgd` 0.2 nF | |

### Generic MOSFET and IGBT defaults

The engine default of `cgs` / `cgd` is 0, and a gate without capacitance switches at once (no Miller plateau, no gate
charge). So the editor places a generic MOSFET or IGBT (library tile, hotkey, palette, an agent's `add` without the keys)
with the capacitances of a real part of its class, written into `p` (`ui/src/editor/symbols/catalog.ts`). Files saved
before keep their values and results. Each set was checked with a datasheet gate-charge test (constant gate current,
drain current clamped at VDD) in the engine and in ngspice (the two agree within 0.1 nC):

| Variant | Class (datasheet) | Values placed | Gate charge here (datasheet) |
|---|---|---|---|
| `nmos` enh, dep, 4pin | 60 V 0.2 A (2N7000: C_iss 20 pF, C_rss 4 pF at 25 V) | `cgs` 20 pF, `cgd` 6 pF (level 1) | 0.41 nC at 10 V, 25 V (not given) |
| `pmos` enh, dep, 4pin | 50 V 0.13 A (BSS84: C_iss 73 pF, C_rss 5 pF) | `cgs` 50 pF, `cgd` 10 pF (level 1) | Qgs 0.20, Qgd 0.29, Qg 0.55 nC at -5 V (0.2, 0.3, 0.9) |
| `nmos` power | 55 V 47 A logic level (IRLZ44N: C_iss 1700, C_oss 400, C_rss 150 pF at 25 V) | VDMOS: `vto` 1.5, `kp` 20, `lambda` 0.01, `rd` 7 mΩ, `rs` 3 mΩ, `rg` 1.5 Ω, `cgs` 1.55 nF, `cgdmin` 40 pF, `cgdmax` 2.9 nF, `a` 0.4, `is` 1 pA, `cjo` 1.4 nF, `vj` 0.8, `m` 0.5, `tt` 8 ns | Qgs 4.8, Qgd 18.0, Qg 31.5 nC at 5 V, 44 V, 25 A (max 8.6, 25, 48) |
| `pmos` power (also gan, sic) | -55 V -31 A (IRF5305: C_iss 1200, C_oss 520, C_rss 250 pF) | VDMOS: `vto` -3, `kp` 8, `lambda` 0.01, `rd` 25 mΩ, `rs` 5 mΩ, `rg` 1.5 Ω, `cgs` 0.95 nF, `cgdmin` 60 pF, `cgdmax` 2 nF, `a` 0.15, `is` 1 pA, `cjo` 1.5 nF, `tt` 10 ns | Qgs 5.5, Qgd 23.8, Qg 42.7 nC at -10 V (max 13, 29, 63) |
| `nmos` gan | 100 V 16 A (EPC2045: C_iss 767, C_oss 295, C_rss 3 pF at 50 V, RG 0.6 Ω) | VDMOS: `vto` 1.4, `kp` 32, `mtriode` 2, `rd` 1 mΩ, `rs` 0.3 mΩ, `rg` 0.6 Ω, `cgs` 0.76 nF, `cgdmin` 1 pF, `cgdmax` 0.2 nF, `a` 0.63, `cjo` 0.8 nF, `vj` 5, `m` 0.38, body diode made negligible (`is` 1e-28, `n` 2): reverse conduction through the channel | Qgs 1.84, Qgd 0.80, Qg 5.3 nC at 5 V, 50 V (1.9, 0.8, 6) |
| `nmos` sic | 650 V 37 A (C3M0060065D: C_iss 1020, C_oss 80, C_rss 9 pF at 600 V, RG 3 Ω) | VDMOS: `vto` 2.3, `kp` 0.5, `mtriode` 4, `rd` 12 mΩ, `rs` 5 mΩ, `rg` 3 Ω, `cgs` 1.01 nF, `cgdmin` 6 pF, `cgdmax` 1.2 nF, `a` 0.25, `is` 1e-25, `n` 3.2 (V_SD about 5 V), `cjo` 0.6 nF, `vj` 3, `m` 0.4, `tt` 5 ns | Qgs 9.8, Qg 43.8 nC from 0 to 15 V at 400 V (Qgs 14, Qg 46 from -4 to 15 V) |
| `igbt` | 600 V 20 A (IKW20N60T: C_ies 1100 pF, C_res 32 pF at 25 V) | `cgs` 0.9 nF, `cgd` 0.2 nF (the mean C_res over the collector swing) | Qg 112 nC at 15 V, 480 V, 20 A (120) |

The small-signal and IGBT parts keep fixed capacitors, so their `cgd` is the mean C_rss over the drain swing, which gives
the datasheet gate charge. The power, GaN and SiC parts run the ngspice VDMOS model (`vdmos` 1): C_rss is non-linear
(`cgdmin` / `cgdmax` / `a`), C_oss comes from the body diode junction (`cjo`, `vj`, `m`) and `rg` is the internal gate
resistance. On-resistance from the same values: 16 mΩ at 10 V and 25 mΩ at 5 V (IRLZ44N class), 48 mΩ at -10 V (IRF5305),
5.7 mΩ at 5 V (EPC2045), 60 mΩ at 15 V (C3M0060065D).

No breakdown (`bv`) is set: a generic part used above its class does not clamp. Set `bv` for avalanche.

A vendor model's live-view fit (and a `.bspart`'s datasheet values) is the whole device: placed or assigned on a power
symbol, a level-1 fit gets none of the VDMOS values, only what the power symbol always gave it where the fit sets nothing
(`vto` 1.5 V, `kp` 11.4, `cgs` 1.5 nF, `cgd` 150 pF; P: -2 V, 6, 1 nF, 100 pF; `mosFitDefaults`). A fit with
its own gate-drain curve (`cgdmax`) gets no `cgd`. The same holds for a
part added with its own level-1 values (`add` with `cgd`, `bodyDiode`, `rds_on` or `level` in `p` and no `vdmos`), so an
agent's level-1 power MOSFET simulates as before, and for a variant change of a part that runs level 1 on a power symbol
(`mosVariantPresets`). A Quick model on a VDMOS part clears the VDMOS values, since it is level 1.

The inspector shows one quiet line under the model of a generic MOSFET or IGBT ("Capacitances typical of a 55 V, 47 A
part. Larger parts have more. Draw package inductance (LG, LS, LD) as inductors, or assign a vendor model." with a link to
the manual). A part without gate capacitance (saved before) shows that it has none instead. Not shown for a part with a vendor model.

On an N-channel MOSFET the same line ends in a quiet **Set from rating** menu: it fills the VDMOS values of a real part of
the class chosen (one undo step; the symbol variant follows, and the keys of another class are cleared), and the line
then names the part. Each set is fitted to its datasheet and checked with the datasheet gate-charge test in the engine
and in ngspice (constant gate current, drain held by a clamped current source):

| Menu | Datasheet | Values | Here (datasheet) |
|---|---|---|---|
| 30 V 5 A | AO3400A (Alpha and Omega): C_iss 630, C_oss 75, C_rss 50 pF at 15 V, RG 3 Ω, 18 mΩ at 10 V | `vto` 1, `kp` 40, `rd` 10 mΩ, `rs` 5 mΩ, `rg` 3 Ω, `cgs` 0.58 nF, `cgdmin` 20 pF, `cgdmax` 0.395 nF, `a` 0.32, `cjo` 0.111 nF, `tt` 0.5 ns | Qg 5.5, Qgd 1.8 nC at 4.5 V, 15 V, 5.7 A (typ 6, 1.8); 18 / 22 / 32 mΩ at 10 / 4.5 / 2.5 V (typ 18 / 19 / 24, max 26.5 / 32 / 48) |
| 60 V 30 A | FQP30N06L (onsemi): C_iss 800, C_oss 270, C_rss 50 pF at 25 V, 27 mΩ at 10 V | `vto` 1.7, `kp` 16, `rd` 12 mΩ, `rs` 6 mΩ, `rg` 1.5 Ω, `cgs` 0.75 nF, `cgdmin` 20 pF, `cgdmax` 1.81 nF, `a` 0.93, `cjo` 1.25 nF, `tt` 3 ns | Qg 15.0, Qgd 9.2 nC at 5 V, 48 V, 32 A (typ 15, 8.5); 25 / 37 mΩ at 10 / 5 V (typ 27 / 35) |
| 100 V 50 A | IRF3710 (Infineon): C_iss 3130, C_oss 410, C_rss 72 pF at 25 V, 23 mΩ max at 10 V, gfs 32 S | `vto` 3, `kp` 18, `rd` 8 mΩ, `rs` 4 mΩ, `rg` 1.5 Ω, `cgs` 3.06 nF, `cgdmin` 40 pF, `cgdmax` 6.5 nF, `a` 3.14, `cjo` 1.92 nF, `tt` 24 ns | Qg 101, Qgd 28.5 nC at 10 V, 80 V, 28 A (max 130, 43); 20 mΩ, gm 32 S at 28 A |
| 650 V SiC 30 A | C3M0060065D (Wolfspeed), the SiC symbol's own values above | as the `nmos` sic row | as above |
| 100 V GaN 30 A | EPC2204 (EPC): C_iss 644, C_oss 304, C_rss 2.3 pF at 50 V, RG 0.4 Ω, 4.4 mΩ at 5 V | the EPC2045 fit scaled: `kp` 41, `rd` 0.77 mΩ, `rs` 0.23 mΩ, `rg` 0.4 Ω, `cgs` 0.64 nF, `cjo` 0.84 nF, the rest as the gan row | Qg 4.7, Qgd 0.78 nC at 5 V, 50 V, 16 A (typ 5.7, 0.8) |

All have `vdmos` 1, `lambda` 0.01 (not GaN or SiC), `is` 1 pA, `vj` 0.8, `m` 0.5 unless the row says otherwise.

**ngspice export.** The IGBT is written as the engine builds it: a diode from the collector to an inner node (`IS` 1 pA,
`N` from `vce_sat`), then a level-1 NMOS from that node with `vth`, `kp`, `lambda` 0.001 and the gate capacitors
(collector voltage within 0.5 % of the engine on a 100 V, 10 Ω switching test). A P-channel VDMOS with both `rb` and `bv`
fails in ngspice's own VDMOS code (time step too small at the first steps; the same values on an N-channel part, or
without `rb` or `bv`, run), so its body diode is exported as an ngspice diode from the drain to the source (`RS` = `rb`,
the same equations) and the VDMOS card keeps none of it.

## Analog ICs

| type | pins | params (default) | variants |
|---|---|---|---|
| `opamp` | in+, in−, out [, v+, v− [, null1, null2 / en]] | `gain` (1e5), `gbw` (1e6), `slew` (1e6 V/s), `vos` (0), `rail` (0 for rail-to-rail, else headroom V), `iq` (1e-3), `rout` (50); datasheet extras below | `3pin` (ideal rails ±15 V internal), `5pin` (rails from v+/v−), `8pin` (offset null, physics: null pins unloaded), `sd` (6 pins: en pin, output off when en < v− + 0.8 V) |
| `comparator` | in+, in−, out, v+, v− | `hyst` (0), `tpd` (1e-7), `opendrain` (0); datasheet extras below | |
| `vref` | out, gnd | `v` (2.5), `rout` (0.1); datasheet extras below | TL431 style uses `shunt` variant (cathode, anode, ref) |
| `timer555` | gnd, trig, out, reset, ctrl, thr, dis, vcc | | behavioural: comparators at vcc/3, 2vcc/3, SR latch, discharge switch |

### Datasheet parameters of the generic analog ICs (0.7.0)

Every key below is off until the part sets it: with none of them set the model is the macromodel above, bit for bit. Each is
a field of the Inspector (Inspector > All parameters, under the group named here), is written to the ngspice export where
the part is exported, and moves the result the way the datasheet line it is named after says (tests
`crates/bs-engine/tests/w2b_params.rs`, and `ui/tests/w2b-js-parity.test.mjs` for the JS fallback engine, which runs the
scalar keys and ignores the loops, the second pole, the input capacitance, the short-circuit current, the input range,
the noise and the curves). White noise (`en`, `inoise`) is exported as a noisy 1 kΩ resistor read by a controlled source,
so ngspice's `.noise` finds it; a 1/f corner (`en_fc`) is not exported.

**Voltage reference, series (`vref`, pins out, gnd)** and **shunt** (variant `shunt`, pins cathode, anode, ref)

| key | unit | default | datasheet line | model |
|---|---|---|---|---|
| `tc`, `tc2` | ppm/°C, ppm/°C² | 0 | temperature coefficient, curvature | `v` × (1 + 1e-6 (tc ΔT + tc2 ΔT²)), ΔT = `temp` − `tnom` |
| `temp`, `tnom` | °C | 25 | device and model temperature | the two ends of ΔT |
| `tol`, `tolDist` | % | 0 | initial accuracy | read by the Tolerance analysis (it moves `v`); a normal run keeps `v` |
| `ilim` | A | none | output current limit, cathode current limit | smooth limit x / (1 + (x / ilim)⁴)^¼ on the sourced / sunk (series) or cathode (shunt) current |
| `en`, `en_fc` | nV/√Hz, Hz | 0 | output noise density, 1/f corner | voltage noise behind `rout` (series) in the Noise analysis |
| `fu`, `rol`, `fp2` | Hz, Ω, Hz | none, 100, 10 fu | stability with a capacitive load | series: `fu` turns on the buffer loop: DC gain a0 = rol / rout − 1, first pole fu / a0, second pole `fp2`, output stage `rol`; the DC output stays `v` behind `rout`; with a load capacitor the loop gain is a0 / ((1 + s/ωp1)(1 + s/ωp2)(1 + s rol C)): a part with no capacitor ESR rings or oscillates, one with enough ESR is damped |
| `zka` | Ω | 0.02 | dynamic impedance | shunt: error amplifier gain 1 / zka (A/V) |
| `iref` | A | 0 | ref pin current | shunt: current into the ref pin, out of the anode |
| `vkmin` | V | 1 | minimum cathode-anode voltage | shunt: where the regulation switches on (smooth over 0.1 V) |
| `ikmin` | A | 1e-5 | minimum cathode current for regulation (1 mA TL431, 60 µA TLV431) | shunt: the knee of the error amplifier's current: pos(x, ikmin) with x = (ref − v) / zka, quadratic below `ikmin`, so at low cathode current the ref pin must rise above the set voltage and the part drops out of regulation |
| `fgm`, `fp2` | Hz | none, 10 MHz | stability with a capacitive load | shunt: two unity-gain poles in the error amplifier path; with a cathode capacitor the part rings for some capacitor and current values |
| `vt_curve` | points of [°C, V] | none | output voltage against temperature | the voltage is scaled by curve(temp) / curve(tnom) on top of `tc`, `tc2`; entered in the curve editor |

**Op-amp (`opamp`)**

| key | unit | default | datasheet line | model |
|---|---|---|---|---|
| `vos_tc`, `temp`, `tnom` | µV/°C, °C | 0, 25 | offset drift | `vos` + vos_tc × 1e-6 × (temp − tnom) |
| `ib`, `ios` | A | 0 | input bias, input offset current | in+ takes ib + ios/2, in− ib − ios/2, out of the negative rail |
| `cmrr_db` | dB | ideal | common-mode rejection | input offset + (V_cm − mid-supply) × 10^(−cmrr/20) |
| `psrr_db`, `vs_nom` | dB, V | ideal, 5 | supply rejection | input offset + (V+ − V− − vs_nom) × 10^(−psrr/20) (5-pin parts) |
| `rail_hi`, `rail_lo` | V | `rail` | output swing to each rail | the headroom to the + and − rail separately |
| `isc` | A | none | output short-circuit current | smooth limit on the output current |
| `icmr_hi`, `icmr_lo` | V | rail to rail | input common-mode range | the gain collapses smoothly (50 mV) past V+ − icmr_hi and V− + icmr_lo |
| `cin` | F | 0 | input capacitance | from each input to the negative rail |
| `pm` | ° | one pole | phase margin | a second pole at gbw / tan(90° − pm) |
| `fp2` | Hz | from `pm` | second pole | replaces the pole of `pm` |
| `fz2` | Hz | none | zero beside the second pole | (1 + s/fz2) / (1 + s/fp2) in the loop. Negative: a right-half-plane zero, which takes phase without taking gain. Lets gain-bandwidth, crossing and phase margin all match a vendor model |
| `en`, `en_fc`, `inoise` | nV/√Hz, Hz, pA/√Hz | 0 | voltage noise, its corner, current noise | input-referred sources in the Noise analysis |

**Comparator (`comparator`)**: `vos` (V, 0) and `vos_tc` / `temp` / `tnom` (input offset and its drift), `ib` (A, 0: bias current at
each input), `tpd_f` (s, = `tpd`: the falling output takes this long, the rising one `tpd`), `rout` (Ω, 10) and `iq` (A, 1e-4).
`voh_drop` and `vol` (V, 0) put the push-pull output's high level that far below v+ and its low level that far above v− (a TTL-level output); an open drain does not use them.
`tpd_od` (points of [overdrive V, delay s], log axes, none): the output starts to move that long after the input crosses,
read at the largest overdrive the input has reached since the crossing (an input that goes back before the delay has run
cancels it; V4: it was read at the step that located the crossing, a few mV of a 100 mV step, so the delay depended on where
that step landed); entered in the curve editor. With `opendrain` the output transistor sinks toward a level that falls with
the output edge, v− + (v+ − v−) s / (2 (1 − s)), and never pushes up: an output pulled up through any resistor much larger
than `rout` crosses its middle level when the push-pull output would, half way through the edge (V4: the conductance
(1 − s) / `rout` crossed a 5 kΩ pull-up's middle after 0.2 % of the edge, 35.9 ns of a 1.3 µs `tpd`). The comparator is exported to ngspice (0.7.0): the difference plus the offset goes into two adc_bridge blocks (set above +hyst/2, reset at or
below -hyst/2), a d_dlatch with ic = 0 is the memory, a dac_bridge ramps the edge over `tpd` (rising) or `tpd_f` (falling) and a B source maps
the ramp through the engine's smoothstep, behind `rout`, with the supply current, the bias currents and the open-drain conductance as B
sources. A sentinel (a 1 pF capacitor charged to tanh of the difference) makes ngspice's step control land on the crossings. ngspice puts an edge
at one of its own time points, so on a slow input the edge is late by about the step the sentinel resolves (tens of nanoseconds at 1 V per
millisecond): the verification circuits use fast input edges or edges of microseconds. The `tpd_od` curve is not exported (the engine looks the
delay up at the overdrive of the accepted step, which a netlist has no equivalent of), the export uses no delay.

**Power block (`reg`, kinds ldo, buck, boost, buckboost, iso, ref)**: `lnr` (mV/V, 0) with `vin_nom` (V, vset + vdo + 1): line
regulation, the set voltage moves by lnr × (V_in − vin_nom); `psrr_fc` (Hz, 159.154943 = the 1 ms average): the corner of the
input-ripple average of `psrr_db`, so the rejection is `psrr_db` at and above the corner and improves 20 dB per decade below it
(a flat PSRR curve is a corner below 100 Hz, a 20 dB per decade one a corner far above 10 kHz); on kind `ref` the PSRR path is off
unless the part sets `psrr_db`; `tc`, `tc2`, `temp`, `tnom` as for the reference; `en`, `en_fc` output
noise; `vdo` on kind `ref` (unset: none) gives a reference a dropout; `tss` (s, 0: none) is a soft start (the target ramps up
over that time after the input comes up, starting again at every power-up, and is 0 while the input is down, 0.9.0); `ifold` (A, none) is a foldback current (the limit falls from `ilim` to it as the
output falls to 0 V); `fu`, `rol`, `fp2` on kinds `ldo` and `ref` turn on the same output-capacitor loop as the reference
(the stable ESR window then follows from the output capacitor and its ESR). `noise_vrms` (set by a .bspart import) is accepted
and unused by the engine. The isolated kind (`iso`, 4 pins) exports its barrier as a resistor and a capacitor between gnd and gnd2, with
the output side's B sources referenced to gnd2. The power block is exported to ngspice (0.7.0) as the same expressions as `Reg::currents` in B sources: the lag node
(`tau`) and the input low-pass of the PSRR are RCs, the low-pass's time constant 1 / (2π `psrr_fc`) (the AC, noise and loop gain analyses of the engine take the
low-pass too since 0.9.0, psrr × jωτ / (1 + jωτ); with the default `psrr_fc` that is the documented 1 ms average, τ = 1 ms: they were flat at psrr; the pole-zero analysis still holds it fixed), the soft start is a timer node, the loop poles are RCs. Not exported: the ripple of the
switching kinds (the engine adds it only when the run's maximum step is below a tenth of the switching period, so it is not a property of
the circuit) and the 1/f part of the noise. The extension type `ldo` is exported the same way for its fixed variants (fixed3, en5, en_pg,
neg3, ams1117), not for adj3 and adj5.

**ADC and DAC static errors** (`adc`, `dac`; keys `ofs_lsb` (LSB, 0), `gain_err` (%, 0), `inl` (LSB, 0), `inl_curve` (points of [fraction of full scale, LSB], none), `dnl` (LSB, 0)): the transfer in LSB is code (1 + gain) + offset + INL(code / full scale) + DNL(code). INL is a sine bow of peak `inl` plus the stored curve; DNL is a fixed hash of the code in the range ± `dnl` / 2, so a step between two codes is off by at most `dnl`; the errors are the same on every run. All off by default (the ideal quantizer is untouched). A converter with an error starts at the level of code 0. Not exported to ngspice (event model); not in the JS engine (it has no converters).

**Logic gates and flip-flops** (`not` ... `srlatch`): `tplh`, `tphl` (s, = `tpd`: the delay and edge time of a rising and a
falling output), `vil`, `vih` (V, half the supply: an input below `vil` reads low, above `vih` high, in between it keeps its
last value), `voh`, `vol` (V, supply and 0: the output levels), `cin` (F, 0: from each input to ground). Exported to
ngspice: `voh`, `vol`, `cin`; not exported: thresholds with hysteresis, separate rising and falling delays.

**555 timer** (`timer555`): `rdiv` (Ω, 5000: each of the three divider resistors), `kthr` (1) and `ktrig` (0.5) (threshold and
trigger as fractions of the control voltage), `vreset` (V, 0.7), `ithr`, `itrig` (A, 0: pin currents into the threshold and
trigger pins), `voh_drop` (V, 1.7: high level below the supply), `vol` (V, 0.1), `rout` (Ω, 10), `rdis` (Ω, 10), `tpd` (s, 1e-7:
the output edge time), `tdelay` (s, 0: propagation delay from the comparator trip to the start of the output and discharge edge, not exported to ngspice), `iq` (A, 3e-3), `family` (`bipolar` NE555, the defaults above; `cmos` TLC555 / LMC555 / ICM7555: `rdiv` 100 k, `voh_drop` 0, `vol` 0, `rout` 200 Ω (TLC555 VOH 4.8 V typ at -1 mA), `iq` 180 µA, `ithr` / `itrig` 10 pA; a key given wins). Exported to ngspice (0.7.0), the 555 and the 556 (both halves): the three comparisons (reset below
`vreset`, trigger below `ktrig` x control, threshold above `kthr` x control) go through adc_bridge blocks into a d_dlatch (transparent while any
is active, data = trigger and not reset, so reset beats trigger beats threshold), the output edge is a dac_bridge ramp through the smoothstep,
the divider, the discharge conductance, the pin currents and the supply current are B sources and resistors. Crossings of slow RC waveforms
are found by ngspice within its step control (about 0.1 us on a millisecond timer), so the verification circuits give the 555 edges of tens of
microseconds.

Switches, relays, solid-state relays and the windings-and-taps transformer (`xfmr_wdg`) already carry their datasheet fields
(contact resistance, bounce, coil resistance and inductance, pull-in and drop-out voltage, operate and release time,
winding resistance and leakage, core loss, saturation); see DEVICES_EXT.md.

## Power blocks (fast behavioural, live-view friendly)

| type | pins | params (default) | physics |
|---|---|---|---|
| `reg` | in, out, gnd (kind `iso`: in, out, gnd, gnd2) | `kind` (the `kind` key, else the variant, else "ldo": a block placed or imported as variant `buck` with no kind is a buck, the same in Rust `ics.rs reg_kind`, the export, the JS engine and the Inspector, 0.8.0), `vset` (5), `vdo` (0.3), `rout` (0.05), `iq` (1e-3), `ilim` (1), `psrr_db` (60; on kind `ref`: off unless the part sets it), `psrr_fc` (159.154943, the PSRR corner in Hz), `eff` (0.9), `fsw` (5e5), `ripple` (0.02), `tau` (2e-5), `uvlo` (1, input voltage where the block turns on), `mult` (−1; charge pump out / in: −1 inverter, 2 doubler), `r_iso` (1e9) and `c_iso` (1e-11, kind `iso`: the barrier between gnd and gnd2) | `ldo`: out = min(vset, vin − vdo) + PSRR-scaled input ripple; `buck`/`boost`/`buckboost`: averaged out with first-order response `tau`, triangle ripple at fsw, input current = Pout / (eff · vin); `chargepump`: out = −vin or 2·vin with rout; `iso`: isolated DC/DC with two grounds, gnd (GND1) is the input return and gnd2 (GND2) the output return, the output, its lag and its current are referenced to gnd2, the input current returns through gnd, and the two grounds are joined only by `r_iso` ∥ `c_iso` (1 GΩ ∥ 10 pF, an isolated module's isolation resistance and capacitance), so the output side can sit on an isolated ground (SYMBOLS.md rule 3a) at any common-mode voltage; a 3-pin `iso` (files from before 0.7.1) keeps one ground for both sides and simulates as before; `ref`: precision source |

All power-block kinds limit output current at `ilim` and report thermal power `(vin − vout)·i` (LDO) or `Pout·(1/eff − 1)` (switchers).

## Digital (behavioural, threshold vdd/2, own supply param)

| type | pins | params |
|---|---|---|
| `not` | in, out | `vdd` (5), `tpd` (1e-8), `rout` (50) |
| `and`, `or`, `nand`, `nor`, `xor` | in1, in2, out | `vdd`, `tpd`, `rout` |
| `dff` | d, clk, q, qn | `vdd`, `tpd`, `rout` |
| `counter4` | clk, q0, q1, q2, q3 | `vdd`, `tpd`, `rout` |
| `jkff` | j, clk, k, set, rst, q, qn | `vdd`, `tpd`, `rout` |
| `tff` | t, clk, set, rst, q, qn | `vdd`, `tpd`, `rout` |
| `dlatch` | d, en, q, qn | `vdd`, `tpd`, `rout` |
| `srlatch` | s, r, q, qn | `vdd`, `tpd`, `rout` |

The sequential parts use the D flip-flop's electrical model: inputs switch at vdd/2, outputs are vdd or 0 behind
`rout`, each output edge starts tpd/2 after the input crossing and lasts tpd. `jkff` changes on the rising clock edge:
J K = 00 holds, 10 sets, 01 resets, 11 toggles. `tff` toggles on the rising edge while t is high. Their `set` and
`rst` are asynchronous and active high (an open pin reads low and may stay unconnected). Set and reset together drive
q and qn both high (74xx behaviour) and keep the stored bit for when they are released. `dlatch` is transparent while
en is high and holds while it is low. `srlatch` is the NOR pair: s sets, r resets, s = r = 1 drives q and qn both low.
The input released last wins. A release of both in the same instant leaves the latch reset (a real pair goes
metastable and settles either way). All power up with q low. Every logic part (gates, dff, counter4, jkff, tff,
dlatch, srlatch) goes to ngspice as XSPICE digital primitives between adc / dac bridges with the engine's threshold
(vdd / 2), delay, edge shape and rout (`crates/bs-engine/src/export_logic.rs`), so verify and vendor-model runs include
them. `crates/bs-models/tests/seq_ngspice.rs` checks them against the XSPICE d_jkff, d_tff, d_dlatch and a d_nor pair.

## Mixed-signal control (digital code drives the analog circuit)

| type | pins | params (default) | physics |
|---|---|---|---|
| `pwmgen` | ctrl, out, gnd | `freq` (1e5), `vramp_lo` (0), `vramp_hi` (1), `vhi` (5), `rout` (10), `tr` (1e-8) | analog PWM modulator: duty = clamp((v_ctrl − vramp_lo)/(vramp_hi − vramp_lo), 0, 1) compared against an internal sawtooth |
| `ctrl` | ain0 … ain(N−1), out0 … out(M−1), gnd | `inputs` (2), `outputs` (2), `fs` (1e5, update rate Hz), `bits` (12, ADC), `vref` (3.3), `vhi` (3.3, output high), `rout` (50), `tr` (1e-8, output edge time), `code` (string) | programmable controller. Every 1/fs: sample ain pins (quantized to `bits` over 0..vref, inputs are high impedance 1 MΩ to gnd), run `step`, update outputs. Outputs are voltage sources with `rout` and finite edge time `tr`. PWM edges and sample instants are engine breakpoints, so the timestep lands on them exactly. |

`ctrl` code is **Rhai** (sandboxed Rust scripting, runs in native and WASM). Contract:

```rust
fn init(s) { s.integ = 0.0; }                 // once at t = 0; `s` is persistent state (object map)
fn step(s, t, ain) {                          // every 1/fs; ain = array of sampled volts
    let err = 5.0 - ain[0] * 6.0;             // e.g. divider 1/6 on the output
    s.integ = clamp(s.integ + 0.002 * err, 0.0, 0.95);
    pwm(0, 200e3, s.integ);                   // channel, frequency (Hz), duty 0..1
    dout(1, err > 0.5);                       // digital output high/low
}
```

Built-ins: `pwm(ch, freq, duty)`, `dout(ch, bool)`, `dac(ch, volts)` (0..vhi), `clamp`, `min`, `max`, `abs`, `sqrt`, `exp`, `ln`, `sin`, `cos`, `pi()`, `log(msg)` (to the Console panel, rate-limited). Limits: 100 000 operations per `step` call. Compile and runtime errors are `E_SCRIPT` Diags with the part id, line, column and the exact Rhai message ("U3 line 4 col 18: variable 'erro' not found"). An over-budget `step` is `E_SCRIPT` "U3: step() exceeded 100 000 operations at t = 1.23 ms".

### `ctrl` peripherals (MCU-class block)

Beyond `step`, the `ctrl` block exposes MCU-style peripherals so real firmware patterns work:

- **Timers / PWM:** `timer_pwm(ch, freq, duty, opts)` with `opts = #{ complementary: ch2, deadtime: 100e-9, center_aligned: false, phase: 0.0 }`; `timer_every(period, "fn_name")` periodic callback.
- **ADC:** `adc_config(ch, #{ bits: 12, fs: 1e6, trigger: "pwm0_mid" })`, callback `fn on_adc(s, ch, v)`; sampling can be triggered mid-PWM like real current-sense ADCs.
- **Comparators:** `comp_config(ch, #{ ain: 1, threshold: 1.0, hyst: 0.05 })`, callback `fn on_comp(s, ch, high)` for cycle-by-cycle current limit.
- **GPIO edges:** `fn on_edge(s, pin, rising)` on any input treated digitally.
- **DAC:** `dac(ch, volts)`; **UART text:** `print(msg)` goes to the Console.
- Fixed-point option: `#{ q: 15 }` in `init` makes arithmetic helpers saturate like Q15 firmware.

The `mcu` part (DEVICES_EXT.md B9) runs the same Rhai API on mapped pins, or, the usual choice for new circuits, a program in the MCU language: GPIO, ADC, DAC, PWM, UART, I2C, SPI and CAN with electrical behaviour at the pins. The code can be written like Arduino code (`pin VOUT_SENSE = PA0 analog 12bit`, `setup { ... }`, `loop { ... }`, `every(50us) { ... }`, `on(BTN, FALLING, debounce: 20ms) { ... }`, `digitalWrite`, `analogRead`, `duty`, `Serial.println`, `fn`) or in the older line statements (`pin LED out`, `loop` ... `end`, `send OLED 0x3C ...`), and both run on one engine. The names the code uses become the chip's pins, with the chip pin or board name (`D13`, `A0`) as an alias. The part parameter `lang` (`auto`, `mcu`, `rhai`) fixes the language. Only the WASM engine runs it. See docs/MCU_PERIPHERALS.md. The `ctrl` block stays Rhai-only (a behavioural block without supply pins); the MCU language lives on `mcu`, which has the VDD / GND pins its drives, pull-ups and thresholds need.

## Controller and driver ICs (behavioural, parametrised from datasheets)

One engine model per control architecture; real parts are `.bspart` presets that fill the params (see `parts/library/`).

| type | variants (`variant`) | pins | key params |
|---|---|---|---|
| `pwmctl` | `vmode` (voltage mode, error amp + ramp), `cmode` (peak current mode + slope compensation), `hyst` (hysteretic), `cot` (constant on-time), `pfc_tm` (transition-mode PFC), `llc` (resonant, 50 % duty, frequency control), `qr` (quasi-resonant flyback) | VIN, GND, FB, COMP, CS, GATE, SS, EN, RT (sync variants add SW, BOOT, HO, LO) | `vref` (0.8), `fsw` (2e5), `ea_gm` (1e-3) or `ea_gain` (1e4), `ea_gbw` (1e6), `dmax` (0.9), `dmin` (0), `slope` (V/s), `cs_gain`, `cs_limit` (1.0 V), `ss_time` (1e-3), `uvlo_on` / `uvlo_off`, `deadtime` (5e-8), `dt_lo` (before LO turns on, default `deadtime`), `gate_drive` (source/sink A), `ton` (for cot), `ton_auto` (0; 1 with cot: the on-time is the mean duty over `fsw`, at least `ton`), `fsw_v` (0; with vmode and cmode the frequency per volt at RT), `blanking` (1e-7) |
| `uc384x` | none | COMP, FB, CS, RTCT, GND, OUT, VCC, VREF (the UC3842 / UC3843 DIP order) | the live view's stand-in for vendor UC384x subcircuits (`p.equiv` of a `subckt`; Simulate runs the vendor model): UVLO `uvlo_on` / `uvlo_off` (8.4 / 7.6 V), supply `iq_off` / `iq_on` (0.5 / 11 mA, the start-up and operating currents of TI SLUS223 6.5), clamp `vz` / `rz`; VREF `vref` (5 V) behind `ref_rout`, limit `ref_ilim`, line regulation `ref_lnr` (V/V of VCC away from `ref_vnom` 12 V, default 0), `ref_roff` when off; error amplifier `ea_gm`, `ea_rout`, `ea_cout`, `ea_isrc` / `ea_isink`, COMP between `ea_vlo` and `ea_vhi`, reference `ea_ratio` x V(VREF); RT/CT oscillator `osc_hi` / `osc_lo` (2.8 / 1.1 V), discharge `idis` (8.3 mA) after `osc_td` with the lag `osc_tau` (off: `osc_tau_off`); current sense min(max((V(COMP) - `cs_off`) / `cs_gain`, 0), `cs_max`) (1.4 V, 3, 1 V), with V(COMP) at or below `cs_off` the comparator trips from 2 mV below 0 V, so a COMP pulled low holds the output low with CS at 0 V (the datasheet's shutdown), the latch set by the oscillator pulse once the comparator releases it, reset wins; output from VCC through `vser` and `ron_hi`, `ron_lo` to GND, `td_on`, `tpd`, `out_tr`; `half` 1 leaves out every other pulse, the 50 % types |
| `gatedrv` | `low`, `high_boot` (bootstrap), `half_bridge` (HO/LO with dead time), `isolated` | IN (or HIN, LIN), VDD, GND, OUT (or HO, HS, LO, VB); `isolated`: IN, VDD1, GND1, OUT, GND2, VDD2 (input side referenced to GND1, OUT driven between VDD2 and GND2 with its own UVLO `vb_uvlo` and no bootstrap diode, GND2 tied to GND1 only by `r_iso` ∥ `c_iso`; a 4-pin `isolated` from before 0.7.1 keeps the `low` pins and one ground) | `vdd_uvlo` (4.5) and its hysteresis `vdd_hys` (0.3), `vb_uvlo` (4.2, the supply VB − HS), `src_a` (2) / `snk_a` (3) (peak currents), `tpd` (20e-9), `tpd_off` (as `tpd`: the turn-off delay), `deadtime` (0), `dt_min` (0: the least time from one output's turn-off to the other's turn-on), `vth` (1.65) and `vhys` (0.8) of the inputs, `interlock` (0; 1 holds both outputs low while both inputs are high), `iq` (1e-4), `boot_diode` (1; `high_boot` and `half_bridge`: a built-in diode from VDD to VB without series resistance, about 0.8 V at 1 A; 0 leaves it out, for a circuit that draws its own diode and resistor); `isolated`: `r_iso` (1e12), `c_iso` (1e-12: the barrier of an isolated driver, UCC5350 / Si823x class) |
| `ledctl` | `buck_cc`, `boost_cc` | VIN, GND, CS, GATE, DIM | `vcs` (0.2), `fsw`, PWM/analog dimming |
| `chgctl` | `cccv` (Li-ion), `float` (lead-acid) | VIN, BAT, GND, CS, GATE | `ichg`, `vfloat`, `iterm`, `precharge` |
| `hbridge` | `pwm_dir`, `in1_in2` | VM, GND, IN1, IN2, OUT1, OUT2 | `rds_on`, `deadtime`, `ilim` |
| `supervisor` | `uvlo`, `reset`, `window` | VIN, GND, OUT | thresholds, hysteresis, delay |

## Mixed-signal building blocks

| type | pins | key params | notes |
|---|---|---|---|
| `adc` | ain, clk (optional), d0…d(n−1) or `bus` output, gnd | `bits` (8), `fs` (1e5; 0 = on clk edges), `vref` (vhi), `arch` (sar / sigma_delta), `tconv` (0.5/fs), `osr` (64, sigma-delta); digital I/O `vhi` (5), `vth` (vhi/2), `hyst` (0.02·vhi), `rout` (50), `tr` (1e-8) | digital bus shown in the logic analyzer |
| `dac` | d0…d(n−1) or `bus`, out, gnd | `bits`, `vref`, `tsettle` | |
| `sh` | in, ctrl, out, gnd | `tacq`, `droop` | sample and hold |
| `vco` | ctrl, out, gnd | `f0` (1e3), `kvco` (1e3 Hz/V), `fmin` (1e-3·f0), `fmax` (inf), `duty` (0.5), `vhi`, `rout`, `tr` | |
| `pfd` | ref, fb, up, dn, gnd | | phase-frequency detector for PLLs |
| `divider` | in, out, gnd | `n` | frequency divider |
| `pid` | in, sp, out, gnd | `kp`, `ki`, `kd`, `fs`, `out_min`, `out_max` | no-code discrete PID; the operating point is the loop's steady state, out = clamp(kp (V(sp) − V(in)) + integ) solved with the circuit, with the integrator holding its state (0 at the start) and no derivative, and the samples go on from there (0.9.0: the DC solve held one sample of its first guess, so a closed loop's operating point was out = kp·sp and the first transient sample moved it) |
| `filter` | in, out, gnd | `kind` (fir / iir / biquad), `coeffs`, `fs` | digital filter block; the inspector edits `coeffs` as tables: FIR taps, IIR b and a, biquad sections b0 b1 b2 a1 a2 |
| `fsm` | inputs…, outputs…, gnd | `states`, `transitions` (JSON), `clk` | state machine (no states given: one idle state `s0` with every output low, as placed from the library); the inspector edits states (name, output bits), the initial state and transitions (from, to, after, when) as tables, renaming a state renames it in the transitions |
| `lut` | in, out, gnd | `table` ([[x, y]…]), `interp` | lookup table / nonlinear map; the inspector edits `table` as an In / Out table (inputs sort themselves) |
| `deadtime` | in, outA, outB, gnd | `td` | complementary PWM with dead time; outB starts from the operating point (high when the input is low), and the edges start at the interpolated input crossing (0.8.0) |
| `softstart`, `uvlo`, `ocp` | per block | softstart `vset` (1), `tss` (1e-3), `tdis` (1e-5); uvlo `von` (4.5), `voff` (von − 0.5), `tpd` (1e-7); ocp `vth` (0.1), `tdelay` (1e-6), `latch` (1), `tretry` (1e-3), `invert` (0); all with the digital I/O keys | protection building blocks |
| `hdl` | per module ports | `source` (Verilog subset), `clk` | phase 2: Verilog-subset interpreter for logic; accurate mode via ngspice XSPICE / GHDL |

All digital outputs are sources with finite edge time; digital buses and states are recorded for the **logic analyzer** view next to the analog scope. Every block reports exact Diags (e.g. `E_PARAM` "U2 pwmctl: dmax 1.2 out of range 0..1").

## Electromechanical and switching parts (seed; full list in `docs/DEVICES_EXT.md`)

| type | variants | pins | params (default) | physics |
|---|---|---|---|---|
| `relay` | `spst_no`, `spst_nc`, `spdt`, `dpdt`, `4pdt`, `reed` | coil+, coil−, then per pole: com, no [, nc] | `vcoil` (5), `rcoil` (70), `lcoil` (0.05), `vpick` (0.75·vcoil), `vdrop` (0.1·vcoil), `ron` (0.05), `roff` (1e9), `t_op` (5e-3), `t_rel` (3e-3), `bounce` (0) | coil is R+L; contacts change after operate/release time once coil current crosses pick/drop (hysteresis) |
| `relay_latch` | `single_coil` (polarity sets/resets), `dual_coil` (set coil, reset coil) | single: coil+, coil−, poles…; dual: set+, set−, reset+, reset−, poles… | as `relay` + `pulse_min` (10e-3) | bistable: state flips only on a pulse of enough voltage and duration, keeps state with coil unpowered |
| `ssr` | `ac`, `dc` | in+, in−, out1, out2 | `vf` (1.2), `if_on` (5e-3), `ron` (0.1), `zero_cross` (1 for ac) | opto-isolated switch |
| `sw` | `spst`, `spdt`, `dpst`, `dpdt`, `push_no`, `push_nc`, `toggle`, `slide`, `dip4`, `dip8`, `rotary` (n positions) | per pole: com, a [, b] | `ron` (0.02), `roff` (1e9), `state` (0 / position), `bounce` (0) | click toggles or cycles; push buttons are momentary (held while the mouse is down) |
| `amux` | `1x8` (4051), `2x4` (4052), `3x2` (4053), `1x16`, `spst_quad` (4066) | per channel I/O pins, common pins, select pins S0…, EN (active low), VDD, VSS [, VEE for 1x8 / 2x4 / 3x2 like the real 4051/52/53] (exact order in DEVICES_EXT.md) | `ron` (100), `roff` (1e9), `vth` (vdd/2), `tsw` (1e-7) | select pins decoded each step; EN high opens all channels; on-resistance between selected channel and common |
| `opto` | `transistor`, `darlington`, `triac` | anode, cathode, collector, emitter (triac: mt1, mt2) | `ctr` (1.0), `vf` (1.2), `vce_sat` (0.2) | LED drives a CTR-scaled collector current |

## Transmission lines (full spec in `docs/DEVICES_EXT.md` B16)

| type | pins | params | physics |
|---|---|---|---|
| `tline` | A+, A−, B+, B− | variant = cross section (`ideal`, `microstrip`, `stripline`, `cpwg`, `wire`, `pair`, `coax`, `twisted`); `len`; ideal: `z0`, `vf` or `td`, `r`, `g`; geometry: `w`, `h`, `t`, `er`, `tand`, `d`, `s`, `ins`, `dout`, … | exact delay (Branin) sections, lumped losses with skin / dielectric cells, exact lossy AC; ngspice `T` / `LTRA` |
| `tline_diff` | A1, A2, B1, B2, refA, refB | variant `microstrip`, `stripline`, `twisted`, `wires`, `ideal`; `len`; ideal: `z0o`, `z0e`, `vf`; geometry as above | even / odd modes (Zdiff = 2 Zodd, Zcm = Zeven / 2), each an exact delay line |

## Generic subcircuit / IC

| type | pins | params | physics |
|---|---|---|---|
| `subckt` | from `pinout` ("name:side name:side …", sides l/r/t/b), drawn as the generic IC box. This is the one generic IC of the library (tile "Generic IC", hotkey X): edit the pin count, names and sides in the Pins field of the Inspector, the title in Title, move the pins with Move pins, attach a vendor `.subckt` with Assign model. The older chip box (`chip`, variant `generic`, "Generic (pinout)") is no longer in the library; circuits that hold one open and run as before, and the importers still create it | `title`, `model` (vendor `.subckt` name), `lib` (file), `pinmap` (our pin index to subckt node order), `pinout` | with a vendor model: runs in ngspice (accurate mode; the live view uses the behavioural equivalent if one exists for the model's kind, otherwise shows "accurate-only" and is excluded from live with a clear Diag `E_MODEL` naming the part). Without a model: no physics, pins left open, warning Diag "X3 has no model: assign one". Importers use it for unrecognised symbols. |

## Measurement (no physics)

`probe` (kind v / i / vd), `label` (net name). Both live in `.bsc` under `probes` / `labels`, not `parts`.

## Full SPICE device models (diode, BJT, MOSFET, VDMOS, JFET)

The semiconductor devices in `crates/bs-engine/src/devices/semi/` are ports of ngspice's `dio`, `bjt`, `mos1`/`mos2`/`mos3`, `vdmos` and `jfet` (BSD-3). A vendor `.model` card simulates with ngspice's equations when its parameters are put on the part under their ngspice names (lower case; aliases such as `cjo`/`cj0`, `vaf`/`va`, `vto`/`vt0`, `bex`/`mu` are accepted). The exporter writes the same card back for verification.

Shared instance parameters: `temp` (°C, default 27), `dtemp`, `tnom` (model, °C), `mult` (ngspice instance `M`; the diode and VDMOS keep `m` as the grading coefficient), `area` (diode, BJT, JFET), `areab`/`areac` (BJT), `pj` (diode), `l`, `w`, `ad`, `as`, `pd`, `ps`, `nrd`, `nrs` (MOS).

| Device | Implemented | Not implemented (cards that need these stay `approx`) |
|---|---|---|
| diode | IS/JS, N, RS, BV/IBV/NBV (knee matched with the solver reltol), IKF, IKR, ISR/NR, JSW/NS/CJP/PHP/MJSW/FCS/IKP sidewall, JTUN/JTUNSW/NTUN/XTITUN/KEG, CJO/VJ/M/FC, TT, VP soft reverse recovery (ngspice 47: a node QP that carries TT·cd and follows it with the time constant VP·TT, the junction carrying (1 − VP)/TT·(TT·cd − vqp)/VP more), AREA/PJ, TLEV 0/1/2, TLEVC 0/1 and every temperature coefficient | LEVEL 3 geometry, RSW, self-heating |
| BJT | Gummel-Poon: NF/NR, ISE/NE, ISC/NC, IKF/IKR/NKF, RB/IRB/RBM, RE, RC, TF/XTF/VTF/ITF, TR, CJE/CJC/XCJC, CJS/VJS/MJS, ISS/NS, SUBS, IBE/IBC, TLEV 0/1/3, TLEVC 0/1, all T* coefficients; Kull quasi-saturation RCO/VO/GAMMA/QCO/QUASIMOD (DC exact; QCO uses the continuous qco·(K−1) charge, ngspice-47 stops on its charge step; AC in quasi-saturation differs from ngspice-47 by up to 0.6 dB) | PTF excess phase, self-heating |
| MOSFET | LEVEL 7, 8, 49: BSIM3v3.1 and 3.2 with MOBMOD 1 to 3, CAPMOD 2 and 3, binning, junctions, RSH; LEVEL 1, 2, 3; RD/RS/RSH, **RDW/RSW** (series resistance per width: RD = RDW / W at the part's W, so a W changed after placement follows 1/W; an explicit RD/RS wins; the export writes the computed ohms), IS/JS, CBD/CBS/CJ/CJSW/MJ/MJSW/PB/FC, Meyer caps with CGSO/CGDO/CGBO, TOX/UO/NSUB/NSS/TPG, LD; L2: DELTA, UCRIT/UEXP, VMAX, XJ, NEFF, NFS; L3: THETA, ETA, KAPPA, VMAX, XJ, NFS, DELTA, XL/WD/XW/DELVTO | BSIM4 and other levels; BSIM3 CAPMOD 0 and 1, NQSMOD, ACM |
| VDMOS | KSUBTHRES/SUBSHIFT, MTRIODE, LAMBDA, THETA, RD/RS/RG/RDS, RQ/VQ, CGS/CGDMIN/CGDMAX/A, body diode (IS/N/RB/CJO/VJ/M/FC/TT/BV/IBV/NBV/EG/XTI), temperature model | self-heating (`thermal`), VP soft recovery |
| JFET | VTO, BETA, LAMBDA, B, RD/RS, IS/N, CGS/CGD/PB/FC, TCV/VTOTC, BEX/BETATCE, XTI/EG, AREA | JFET2 (Parker-Skellern) |

Parameter ranges (`E_PARAM`, `params.rs`) accept what ngspice accepts and handles: on the VDMOS, RD/RS/RG ≤ 0 means that resistor is absent (no internal node) and KP = 0 means no channel current; on MOS levels 1–3, TOX = 0 means TOX was not given. A negative RD/RS there is still an error, because ngspice would build a negative resistor. RDW/RSW are ohm·m of width: the series resistance is RDW / W at the part's W (an explicit RD/RS wins); placement never rewrites them, so changing W on a placed part scales RD/RS. On the BJT, VAF/VAR = 0 means no Early effect; MJE/MJC above 0.999 are clamped to 0.999 and FC above 0.9999 to 0.9999, as in ngspice `bjttemp.c`.

**Deliberate differences from ngspice.** The device ports follow ngspice's source except where ngspice is wrong and that was proven against a reference independent of both simulators. These are:

* **MOSFET level 2 with `vmax`, between `vbin` and the threshold `von` (and no `nfs`).** ngspice's `mos2load.c` solves a quartic for `vdsat` (Grove-Frohman with velocity saturation). For `vbin < vgs < von` the only positive root of that quartic gives `vdsat < 0`, a saturation point below the source potential, and the current formulas turn it into a channel current that falls from a few tens of microamperes at `vgs = vbin` to zero at `von`. Physically there is no inversion charge at all below the threshold, so the current is zero (without `vmax` ngspice itself clamps `vdsat` at zero and conducts nothing there). BetterSPICE holds `vdsat` at zero in that region, and its derivatives with it. Effects: a CMOS output with its NMOS off reaches the rail (5.000 V, ngspice 4.964 V for the `mos_cmos_l2_tran` card, whose NMOS has `vto` 0.72 V but `vbin` -0.04 V); with `rs` in series the current has a fixed point, so transients that stopped with E_TIMESTEP at `reltol` 1e-4 and tighter run. Verification: `verification/circuits/semi/mos_cmos_l2_tran` lists the signals in its `knownDifferences` (`PASS!` in `bspice verify`), `crates/bs-engine/tests/circuits/semi/deliberate.json` records the operating point, and `crates/bs-engine/tests/df_mos2.rs` checks the current against a charge-sheet integration. A level-2 `.model` exported to ngspice is written with the same card, so a run in ngspice itself still shows its own (wrong) sub-threshold current.

* **BJT Kull quasi-saturation charge (`rco` with `qco`), 1.0.0.** ngspice's `bjtload.c` uses the charges qco·K for a positive epi-layer voltage vrci and 0 below it, so the charge steps by qco·K whenever the collector current reverses; ngspice then stops with "timestep too small". BetterSPICE uses qco·(K − 1), and since 1.0.0 on both sides of vrci = 0 (before, it was still set only for vrci > 0 and stepped by qco·(K − 1), which is large with the B-C junction forward-biased: K = 115 at Vbc 0.85 V). The charges depend on vbci and vbcx alone; the DC currents are unchanged. Effect: a saturated NPN whose collector current reverses (0.3 V 10 kHz sine on the collector, base at 0.85 V) had a collector current alternating between −0.12 A and +0.12 A from step to step around every zero crossing; it is now smooth (largest step-to-step change a few mA, the sine itself). Tests: `quasi_saturation_charges_are_continuous_at_vrci_zero` (bjt.rs) and `crates/bs-engine/tests/fx3_device_derivs.rs` (OR1-1).

* **MOSFET level 3 small-signal conductances, 1.0.0.** ngspice's `mos3load.c` gives gm, gds and gmbs that are not the derivatives of its own drain current: with VMAX the saturation terms leave out the dependence through vdsat (the current and the velocity factor both change with it), the channel-length-modulation terms use −dldvd for d delxl / d vdsat in every region (the true factors are −3.5 delxl / vdsat in the linear region and −7/8 dldvd without VMAX in saturation) and scale the emax term of vds by dvsdvd, weak inversion adds gds0·dvsdvg to gm, and a forward-biased bulk keeps d phibs / d vbs = −1 in the narrow-width term. BetterSPICE uses the exact derivatives; the currents are bit-identical. Effect: AC gain, noise, pole-zero and loop gain of level-3 stages with VMAX were 6-8 % low in saturation (common-source stage, reviewer's card: AC gain / DC slope 0.921 at Vgs 1.2 V, now 1.000000), and Newton converges quadratically on such cards. ngspice's own AC is the old value, so `verification/circuits/semi/mos_dn2530_cs` now differs from ngspice in AC by 2e-4 dB (within tolerance). Tests: `mos3_conductances_are_the_derivatives_of_the_current` (mos.rs, central differences of the current on a bias grid, five cards) and `mos3_vmax_ac_gain_equals_the_dc_slope` (`crates/bs-engine/tests/fx3_device_derivs.rs`) (OR1-2).

* **MOSFET level 2 gm, gds and gmbs, 1.0.0.** ngspice's `mos2load.c` gm, gds and gmbs are not the derivatives of its drain current: in saturation it leaves out d vdsat / d vds (vdsat moves with vds through the `xj` short-channel factor and, with VMAX, the mobility), its VMAX d vdsat / d vgs and d vbs come from another function (`dfund`, mobility held fixed) than the quartic that gives vdsat, the channel-length factor misses its vdsat and mobility terms and keeps a vdsat term below vdsat where it is clamped (gm too: 32 % off in the linear region with VMAX and the `nsub` channel-length model), weak inversion adds a vdsat term to gm although vgs there does not move vdsat (vgsx = von), takes gm's vdsat term into gds with the wrong sign and leaves out vdson d von / d vds, a vdsat held at zero keeps a gm and a gmbs where the current is zero, and on the linearised forward-bias branch the gamma terms use the square-root slope. BetterSPICE uses the exact derivatives for all three (gds and gmbs FX3, gm FX4; BetterSPICE's xn signs were already the true ones and stay); the currents are bit-identical to before. Effect: gds and gmbs up to 50 % off and gm up to 32 % (2.8 % in saturation, 1.6-10 % in weak inversion) before on the ten test cards, now all within 2e-6 of central differences; AC gain of the reviewer's common-source stage 0.987 of its DC slope at Vgs 1.8 V with ngspice's derivatives, 0.996 with exact gds / gmbs, now 1.0000000 (Vgs 1.2, 1.8, 2.5 V against operating points solved at reltol 1e-12); the CD4069-style inverter `verification/circuits/semi/mos_cmos_l2_inverter` at 2.5 V has the DC slope −2.590 (8.265 dB), ngspice's AC 6.880 dB and BetterSPICE's now 8.265 dB (1.00006 of the slope), listed in its `knownDifferences` (bound 1.45 dB, `PASS!`). Tests: `mos2_gm_gds_and_gmbs_are_the_derivatives_of_the_current` (mos.rs), `mos2_ac_gain_against_the_dc_slope` and `cmos_l2_inverter_ac_gain_against_the_dc_slope` (`crates/bs-engine/tests/fx3_device_derivs.rs`) (OR1-3, FX4).

* **Diode VP soft reverse recovery, 1.0.0 (MD1).** ngspice 47's diode has VP (the Diotec card template sets `Vp=.5` on every diode and bridge). The live diode runs it as ngspice does: an internal node QP with vqp / VP + d(TT vqp)/dt = TT / VP · cd(vd) (so vqp = TT · cd in DC), the diffusion charge taken off the junction, and the junction current (1 − VP) / TT · (TT · cd − vqp) / VP added. Checked against ngspice 47: the zero-bias AC of `D(Is=0.25u N=1.3 Rs=0.025 Cjo=100p M=.33 Tt=1500n Vp=.5)` through 100 kOhm within 1e-9 dB and the QP voltage it reports (D1#QP) the same, and its recovery from 1 V to −5 V through 10 Ohm within 1 µV at 2.5, 3 and 4 µs in the Rust and the JS engine (tests `vp_soft_reverse_recovery_is_ngspice_47s`, ui/tests/md1-network.test.mjs). The JS fallback's diode is now the whole diode.rs model (`ui/src/engine/js/dioModel.ts`); before, it had IS, N, RS, BV, IBV, CJO, VJ, M (clamped to 0.9), FC and TT at 27 °C only.
* **Diode ISR conductance and MOSFET level 1 gmbs with a forward-biased bulk, 1.0.0.** ngspice's `dioload.c` differentiates the ISR generation factor ((1 − v/VJ)² + 0.005)^(M/2) without the 1/VJ of the inner derivative and multiplies that term by the factor a second time; `mos1load.c` takes gmbs = gm·gamma / (2 sarg) also on the linearised branch sarg = √phi − vbs / (2√phi) of a forward-biased bulk, whose slope is 1 / (2√phi). Both change only the derivatives (the currents, and so every DC and transient solution, are the same; the diode's AC uses the corrected conductance, which moves the suite's ISR diodes by up to 9e-4 dB from ngspice), and both are now the true derivatives: the diode's conductance was up to 5 % off with ISR (card `is 1e-14 isr 1e-9 nr 2 m 0.5 vj 0.7`, at 0.47 V), the level-1 gmbs 29 % at vbs 0.4 V. Tests: `isr_conductance_is_the_derivative_of_the_current` (diode.rs), `mos1_gmbs_is_the_derivative_with_a_forward_biased_bulk` (mos.rs) (OR1-4). The BJT's base resistance with RBM / IRB (gx depends on qb and on IB, the stamp does not; AC gain 1.2 % below the DC slope, as in ngspice) is not changed yet: it needs two more matrix entries.

* **BJT base resistance with `rbm` / `irb`, 1.0.0.** With `rbm` below `rb` the base resistance rbb falls from RB towards RBM as the base charge qb grows, and with `irb` as the base current grows (rbb = RBM + 3 (RB − RBM) (tan z − z) / (z tan² z)). ngspice's `bjtload.c` stamps gx = 1 / rbb as a plain conductance, so its Jacobian, and its AC, miss the term vrb · d gx / d v of the current gx · vrb through the resistance. BetterSPICE stamps it: d gx / d vbe and d gx / d vbc (through qb, or through the base current with IRB) in two more matrix entries (the base row against e' and c') and the base' row, with the matching right-hand-side constant, so the converged DC solution is the same (DC results unchanged to the Newton tolerance) and the small-signal gain is the derivative of the large-signal curve. The extra entries are only made when rbb can vary (`rbm` given and different from `rb`, or a `trb1`/`trb2`/`trm1`/`trm2` coefficient); every other BJT builds the same matrix as before. Effect: AC gain of a common-emitter stage (RB 200, RBM 20, IRB 100 µA, Ic 5-15 mA) 0.995 / 0.948 / 0.887 of the slope of its own DC transfer curve before, 1.0000000 now; the TIP31C card of `verification/circuits/semi/bjt_temp_100` and `bjt_temp_m40`, V(B3) 0.67 % / 1.06 % high and V(C3) 0.1 % low before (as in ngspice), now equal to the slope: those signals are in their `knownDifferences` (0.058-0.10 dB, `PASS!`). Newton iteration counts unchanged on the 22 BJT verification circuits (one transient 3 iterations fewer). Tests: `base_resistance_derivatives_are_the_derivatives_of_gx` (bjt.rs) and `crates/bs-engine/tests/fx4_device_derivs.rs` (FX4).

**More SPICE parameters in the Inspector (0.7.0).** Every key below was already read by the engine and exported to ngspice; the Inspector (Parameters, All parameters) now lists it with its unit, a note and the engine default, so a datasheet or vendor value can be typed in:

* diode, LED: `kf`, `af` (flicker noise), `ikr`, `ikp`, `ns`, `php` (`vjsw`), `mjsw`, `fcs`, `pj` (`perim`), `jtun`, `jtunsw`, `ntun`, `xtitun`, `keg`, `tlev`, `tlevc`, `gap1`, `gap2`, `cta` (`ctc`), `ctp`, `tpb` (`tvj`), `tphp`, `trs2`, `tm1`, `tm2`, `ttt1`, `ttt2`, `dtemp`.
* BJT: `ptf` (excess phase), `nkf` (`nk`), `iss`, `ns`, the quasi-saturation set `rco`, `vo`, `gamma`, `qco`, `quasimod`, `kf`, `af`, `dtemp`, the quasi-saturation temperature set `vg`, `cn`, `d`, `ibe`, `ibc`, `areab`, `areac`, `tlev`, `tlevc`, the temperature coefficients `tbf1`, `tbf2`, `tbr1`, `tbr2`, `tikf1`, `tikf2`, `tikr1`, `tikr2`, `tirb1`, `tirb2`, `tnc1`, `tnc2`, `tne1`, `tne2`, `tnf1`, `tnf2`, `tnr1`, `tnr2`, `trb1`, `trb2`, `trc1`, `trc2`, `tre1`, `tre2`, `trm1`, `trm2`, `tvaf1`, `tvaf2`, `tvar1`, `tvar2`, `titf1`, `titf2`, `ttf1`, `ttf2`, `ttr1`, `ttr2`, `tmje1`, `tmje2`, `tmjc1`, `tmjc2`, `tmjs1`, `tmjs2`, `tns1`, `tns2`, `tis1`, `tis2`, `tise1`, `tise2`, `tisc1`, `tisc2`, `tiss1`, `tiss2`, `ctc`, `cte`, `cts`, `tvjc`, `tvje`, `tvjs`. Not listed: `subs` (the substrate connection of a vertical NPN / lateral PNP).
* MOSFET levels 1 to 3: `mjsw`, `rsh`, `js`, `tpg`, `nss`, `xl`, `wd`, `xw`, `delvto` (`delvt0`), `ad`, `as`, `pd`, `ps`, `nrd`, `nrs`, `kf`, `af`, `dtemp`.
* VDMOS: `nbv`, `mu` (`bex`), `tcvth` (`vtotc`), `texp0` (Rds(on) × (T / Tnom)^texp0; empty uses the quadratic `trd1`, `trd2`), `texp1`, `trd1`, `trd2`, `trg1`, `trg2`, `trs1`, `trs2`, `trb1`, `trb2`, `tksubthres1`, `tksubthres2`, `tm1`, `tm2`, `ttt1`, `ttt2`, `dtemp`. Rds(on) against temperature is the VDMOS model's own law (`texp0`), not a table; gate charge follows from `cgs`, `cgdmin`, `cgdmax`, `a` (there is no gate-charge table).
* JFET: `betatce`, `xti`, `vtotc`, `kf`, `af`, `dtemp`.

**Datasheet helpers (0.7.0).** A part gives the figures its datasheet states and the model parameters it does not give are solved from them (`crates/bs-engine/src/devices/semi/datasheet.rs`); a parameter the part gives itself always wins, and a part without these keys is exactly what it was. All are in the Inspector under "Datasheet" and in the ngspice export (as the solved model parameters).

| part | keys (default) | what it sets |
|---|---|---|
| `led` | `vf` (V, none), `if_test` (0.02 A) | IS so the diode passes `if_test` at `vf`, with N and RS as given or the colour defaults: IS = I / (exp((Vf − I RS) / (N Vt)) − 1), Vt at `tnom` |
| `led` | `iv` ([[V, I]], none) | IS and N by a least-squares line of ln I against V − I RS through the points (N kept when given); the curve editor, log current axis; `iv` wins over `vf` |
| `nmos`, `pmos` (levels 1 to 3 and VDMOS) | `rdson` (Ω, none), `vgs_rds` (10 V) | KP so the channel, RD and RS give Rds(on) at `vgs_rds` for a small drain voltage: KP = (1 + theta Vgst) / ((Rds(on) − RD − RS) Vgst m W/L) (no W/L for the VDMOS; theta for level 3 and the VDMOS), Vgst = Vgs − VTO. With `kp` given as well (every placed power MOSFET carries its preset's `kp`) the typed Rds(on) still wins: `kp` keeps the channel and RD becomes Rds(on) − RS − the channel's resistance at `vgs_rds`, and only when the channel alone is more than Rds(on) is KP solved as above (0.7.1) |
| `nmos`, `pmos` | `rdson2` (Ω, none), `vgs_rds2` (4.5 V) | with `rdson` as well and no `vto`: VTO = (R1 V1 − R2 V2) / (R1 − R2) of the two channel resistances |
| `nmos`, `pmos` VDMOS | `rds_t` (points [°C, Rds(on)], any unit), `vgs_rds` (10 V) | Rds(on) against junction temperature as a chart: TRD1 and TRD2 are the least-squares solution of Rch(T) + Rs(T) + RD (1 + TRD1 dT + TRD2 dT²) = R(tnom) ratio(T) at every point, Rch and Rs from the model's own laws (MU, TCVTH, THETA, TRS1, TRS2) at `vgs_rds`. With `rdson` and no `rd`, half of the datasheet Rds(on) goes into RD first. A part that gives `rd`, `trd1`, `trd2` or `texp0` keeps them. Exact in ngspice (the card carries TRD1 and TRD2). Stated error: within 5 % of the chart at every point for a smooth curve (tests/p3_exports.rs: 4 % at the cold end of a typical chart) |
| `nmos`, `pmos` VDMOS | `qg` (points [Qg C, Vgs V]), `qg_vds` (V, 48), `qg_id` (A, 0), `crss` (F, none) | gate-charge chart: the slope before the plateau is Cgs + Cgdmin (`crss`, else `cgdmin`, else 20 pF, is Cgdmin), the plateau charge and the end point fix CGDMAX and A through the closed-form integral of the gate-drain capacitance (atan below 0, tanh above), solved by two nested bisections. The plateau is the run of segments whose capacitance is more than 4 times the first one. A part that gives CGS, CGDMAX or A keeps them; a chart with no plateau or no rising run after it leaves the model alone. Exact in ngspice. Stated error: Vgs within 0.6 V (6 % of the end point) at every entered point of a typical chart, the plateau within 0.15 V |
| `diode` (every variant but `tvs_bi`) | `cjv` (F, none), `vr_cj` (V, 0) | the datasheet capacitance at a reverse voltage: CJO = cjv (1 + vr_cj / VJ)^M, so the model gives `cjv` at `vr_cj`; a given `cjo` wins (0.7.0) |
| `ind` | `dcr_tc` (1/°C, none) | winding resistance × (1 + dcr_tc (temp − tnom)), copper 0.0039; the part uses the extended inductor path, the export writes the same resistance (0.7.0) |
| `relay`, `relay_latch` | `tc_coil` (1/°C, none), `temp`, `tnom` (25 °C) | coil resistance × (1 + tc_coil (temp − tnom)); the must-operate and must-release currents stay those of the datasheet voltages at the datasheet resistance, so a hot coil needs more voltage (0.7.0) |
| `logic`, `gate` | `rout` (Ω, family), `icc` (A, family) | output resistance of both levels and the supply current, replacing the family values; the unbuffered inverter (`u04`) always had them (0.7.0) |
| `igbt` | `ic_vce` (1 A), `rce` (0 Ω) | on-state slope: `vce_sat` is given at `ic_vce` with the gate at 15 V, `rce` of it is a series resistance (the collector diode's RS), the channel's triode drop at that current (vth, kp) is taken off, and the rest sets the diode's knee N, so the model passes Vce(sat) at `ic_vce` (0.7.1). `ic_vce` = 1 and `rce` = 0 is the old model (0.6 of `vce_sat` across the diode) |
| `igbt` | `tf` (0 = none, s), `tail_frac` (0.2) | current tail: the channel current is low-passed with `tf`; after turn-off `tail_frac` of the excess keeps flowing collector to emitter, decaying with `tf`. Export: a 0 V sense source in the drain, an RC node of 1 Ω and `tf` farad and a behavioural B source |
| `igbt` | `fwd` (0), `fwd_vf` (1.5 V), `fwd_if` (1 A), `fwd_rs` (0.01 Ω), `fwd_n` (1.2), `fwd_tt` (0 s) | an anti-parallel (co-packed) diode, emitter to collector, IS from its Vf at `fwd_if`; `fwd_tt` is the transit time (reverse recovery) |
| `battery` | `ocv` ([[soc, V per cell]], none) | the open-circuit voltage against the state of charge, instead of the chemistry's 11-point table (the same linear interpolation, flat beyond the ends); `v` set still pins it. The curve editor has a button that copies the chemistry table in. ngspice has no state of charge: the export is unchanged |
| `diode` (every variant but `tvs_bi`) | `vf` (V, none), `if_test` (0.01 A) | IS from Vf at `if_test` as for the LED, with N and RS as given (1 and 0 by default); a given `is` wins |
| `diode` | `ir` (A, none) | the reverse leakage: the model freezes its recombination term at −3 N Vt, so the reverse current is flat above a few Vt and ISR = (Ir − IS) / ((1 − exp(−3 N / NR)) g) with g = ((1 + 3 N Vt / VJ)² + 0.005)^(M/2); NR is 30 unless given (it keeps ISR·exp(Vf / (NR Vt)) small in the forward region: about 26 Ir at 0.7 V); a given `isr` wins. Exported as ISR and NR |
| `igbt` | `cies`, `coes`, `cres` (F, none) | the datasheet capacitances at the Vce it states, used as fixed values: Cgd = Cres (gate to the outer collector pin, so an off IGBT shows Cies = Cgs + Cgd at its gate: 0.7.1), Cgs = Cies − Cres, Cce = Coes − Cres (collector to emitter, new). They replace `cgs` / `cgd` (a placed IGBT carries 900 pF / 200 pF presets), which are used as given only without them. Exported as C cards (gate-emitter, gate-collector, collector-emitter) |
| `diode` variant `tvs_bi` | `bv` (6.8 V), `rdyn` (0.5 Ω), `cj0` (100 pF) | the three keys the model reads, now in the Inspector |

Verification: `crates/bs-engine/tests/circuits/semi` (generated by `gen.py` from vendor cards; `golden.py` records ngspice operating points for `tests/semi_models.rs`), run with `bspice verify crates/bs-engine/tests/circuits/semi`.

