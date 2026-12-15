# Verification against ngspice

Every exact-class device (docs/ARCHITECTURE.md, "Verification against SPICE") is checked by running the
same circuit through bs-engine and through ngspice-47 and comparing the results point by point. The tool is
`crates/bs-verify` behind `bspice verify`; the suite lives in `verification/circuits/`.

## What is checked, against what, and what is not (the statement of 20 November 2026)

Three different things are called "verified". They are kept apart here and in the README, and every number is a measured count.

**1. The engine against ngspice (this document).** The same circuit goes through BetterSPICE and ngspice 47 and the signals are compared
point by point. 1.2.0: 462 of 462 circuits, 865 of 865 analyses and 5,818 of 5,818 signals pass (4,698 against ngspice, 1,120 against a closed
form or a datasheet window), and 74 of 74 part-parameter circuits. Measured on 12 December 2026 on the engine and suite of the 1.2.0 release, recorded in `verification/runs/1.2.0.txt`. The 1.1.0 run (measured on 9 December 2026, recorded in `verification/runs/1.1.0.txt`) had 455 circuits, 858 analyses, 5,767 signals; since then the
`.tf` (gain, input and output impedance), `.four` (harmonics and THD) and `.sens` (DC sensitivity) comparisons and their circuits were added.
Re-run it with `bspice verify verification/circuits`. A circuit ngspice
cannot simulate (a microcontroller, a control script, a behavioural block) is **not comparable** and is counted apart: it is never counted as
an ngspice pass and never as a failure. This proves the engine solves the equations the way ngspice does. It does not prove a model is right.

Measured on 1.0.0 (29 November 2026, both simulators at the suite's reltol of 1e-6): operating points 1,098 values above
1 mV or 1 µA, median 0 (603 identical to the last bit), 95 % within 1.3e-12 relative, largest 2.1 ppm. DC sweeps 852 signals, 95 %
within 0.92 ppm, largest 25 ppm. AC 717 signals, magnitude 95 % within 6.3 µdB, largest 8.22 mdB, phase largest 0.044 degrees.
Transients 839 signals that are not flat, median 2.0e-11 of the signal's range, 95 % within 327 ppm, largest 867 ppm. 85 signals with fast
edges are compared by their charge between source corners (largest 270 ppm), and 19 known differences (ngspice wrong) are bounded in their
sidecars. Computed from `bspice verify verification/circuits --json` by the same post-processing as the website's figures.

How sure the suite is to notice a wrong engine: 16 planted engine bugs (a stamp sign, a temperature law, a dropped gmin, the time step error, an AC phase sign, noise scaling, a parameter typo, an off-by-one breakpoint and others, listed in `verification/mutations/set.txt`), each built and run on its own on 5 December 2026: the suite caught 16 of 16. The table is in `verification/mutations/RESULTS.md`.

**2. A library model against its datasheet (the datasheet program, running now).** Every one of the 160,784 catalog models has been run in
a bench and gave values inside a sanity window for its kind: that is what the "works" label means (it simulates and is plausible), not that
it matches the datasheet. The stored fits of a part come from the vendor model, not from the datasheet. A real datasheet comparison
(download the vendor's PDF, read the table, run the part in a bench, compare each limit) has been done for part of the library, and the
number grows while the program runs. **In the 1.2.0 catalog (12 December 2026):** 21,538 of the 160,784 models (13.4 %) carry a
datasheet record, the mark the library, the Inspector and Assign model show (`ui/public/catalog/datasheet-check.json`, made by
`tools/model-index/datasheet_check.py` from the part-check results). A record is written only when the datasheet's own table and the
part's identity agree.

| Datasheet record of a model | Models |
|---|---:|
| PASS (every figure that could be checked is within the datasheet's limit) | 5,976 |
| PARTIAL (the figures that could be checked pass, others could not be checked yet) | 15,205 |
| FLAG (a figure of the model is outside the datasheet's limit; confirmed on the datasheet page) | 357 |

The comparison covers what a datasheet states as limits (offset voltage, quiescent current, gain-bandwidth, and the like). Each
mark says which datasheet and which figures it rests on.

**3. What is not checked.** About 87 % of the library has no datasheet comparison yet. Parts the vendor encrypted (PSpice-encrypted TI
models) need PSpice for TI and otherwise use fitted models, and the run's warnings name them. A model can be accurate for the vendor's test conditions
and wrong outside them. Passive components are checked against the value in their part number (27,879 of them), which is a check of the
naming, not of tolerance or temperature behaviour. 70 of the 125 part types used in the shipped examples have no direct outside check beyond
ngspice. The microcontroller and behavioural parts are checked against closed forms or datasheet windows, not against another simulator.
Accuracy beyond that depends on the model you assign, the solver settings (Simulate > Setup) and the circuit. If a result looks wrong,
compare it with ngspice (the tool is `bspice verify`) and send the circuit with **Help > Report a problem**.

## Run it

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-ngspice.ps1      # once: ngspice.dll into vendor/
cargo build --release -p bs-cli
target/release/bspice verify verification/circuits --html verification/report.html
target/release/bspice verify verification/circuits/rc_step.bsc          # one circuit
target/release/bspice verify verification/circuits --failures           # only failing rows
target/release/bspice verify examples --all                             # examples, auto spec (below)
target/release/bspice verify-vendor --html verification/vendor-report.html
target/release/bspice verify-approx                                     # approximate-class blocks
target/release/bspice report examples/basics/rc-charge.bsc --html out.html
```

`bspice verify` prints one row per circuit, analysis and signal (circuit, analysis, signal, max err,
tolerance, PASS / PASS* / FAIL / SKIP) and exits 1 when anything fails. `--html` writes the report
(summary and per-device table first, then every circuit with overlay plots: ours solid orange, ngspice
dashed, error trace below) and `verification/status.json`, the per-device status that `bspice report`
shows. `--json <file>` writes every number.

Regenerate the suite after editing `verification/tools/gen_suite.py`:
`python verification/tools/gen_suite.py`.

## How a circuit is compared

1. The `.bsc` is loaded with `bs_engine::load_path` (child sheets resolved) and exported with
   `bs_engine::export::to_spice` (`to_spice_ac` for AC). Every model parameter is written explicitly, so
   ngspice defaults never enter.
2. Both simulators run with `reltol = 1e-6` (other options default: vntol 1 uV, abstol 1 pA, trapezoidal).
   The sidecar may override with `"reltol"` or `"options": {"vntol": .., "gmin": .., "abstol": ..}` (applied
   to both), which is how a mismatch is tested for scaling with a tolerance.
3. Signals: every node voltage `V(<net>)` plus the currents ngspice also reports (voltage sources
   `I(V1)`, inductors `I(L1)`, transformer windings `I(T1.p1)`, `I(T1.s1)`). Net names map to ngspice
   node names through the exporter's sanitizing (`S1/VIN` -> `S1_VIN`, `N@3,4` -> `N_3_4`).
4. Transient and DC sweep: both results are linearly interpolated onto the union of their x points.
   AC: compared at the common frequencies (log-interpolated if the grids differ).
5. The scalar analyses are compared against the card ngspice prints for them, on the same exported deck:
   `.tf` (plot `tf1`: `Transfer_function`, `output_impedance_at_<out>`, `<source>#Input_impedance`),
   `.sens` (plot `sens1`: the part's bare element vector `<part>` for its own value, `<part>_<param>` for an
   instance parameter or a controlled-source gain (`<part>_m` for the multiplier), `<part>:<param>` for a model
   parameter, `<part>_scale` for `normalized_relative`),
   and `.four` (shared-library ngspice does not execute the `.four` card, so the same `.tran` is run and the
   `fourier` command is issued through `bs-ngspice`'s `Session`; its printed table has the harmonics and the THD).
   See the rows and tolerances below.

## Analyses: rows and tolerances

| analysis | rows | compared with | pass when |
|---|---|---|---|
| tf | `gain` (V/V, or V/A for a current source), `input_impedance` (ohm), `output_impedance` (ohm) | ngspice `.tf` on the same deck | 1e-6 relative, 1e-12 absolute (both solve the same linearised MNA; measured <= 1.9e-12) |
| four | `H1`..`HN` (magnitude in `max_abs`, phase in `secondary` degrees) and `THD` (dimensionless, `1`) | ngspice's `fourier` table of the same transient (same stop, max step, reltol, grid and periods; a harmonic absent from its table is a failing row) | magnitude 1e-4 relative or 1e-6 V absolute; phase 0.01 deg where both magnitudes are above 1e-6 V; THD 1e-4 relative or 1e-6 absolute |
| sens | every engine row ngspice's `.sens` also computes, named `<part>.<param>` | ngspice `.sens` on the same deck (the bare `<part>` for the part's own value, `<part>_<param>` for an instance parameter or a controlled-source gain, `<part>_m` for the multiplier, `<part>:<param>` for a model parameter; `<part>_scale` for `normalized_relative`) | 1e-5 relative (5e-5 for a diode's `n` row: ngspice's own d1:n is 1.58e-5 off), 1e-9 absolute floor; a row ngspice cannot compute is a `knownDifferences` entry with its proof |

**The `four` reference decks.** The row is measured on four decks in `verification/circuits/`: `four_square.bsc` (a
1 kHz square), `four_triangle.bsc`, `four_sine.bsc` and `four_clipped.bsc` (a diode-clipped sine). Each sidecar runs the
same transient (4 ms at a 0.5 µs maximum step, reltol 1e-6) and `crates/bs-verify/tests/four_measurements.rs` compares
the measurement with ngspice's printed `fourier` table at 9 harmonics on all four decks and at 49 on the square and the
triangle. ngspice prints THD 42.9161 % and 47.5128 %
on the square, 12.0592 % and 12.1291 % on the triangle, 0 on the pure sine and 13.5957 % on the clipped sine, and the
same run compares the harmonic magnitudes and phases. `bspice verify` on each deck compares 10 signals (the harmonics
asked and the THD) and passes.


## Tolerances (exact class)

A sidecar may set `"tranTol"` (fraction of the signal range) for a model that approximates the ngspice one by
design; only `tline_lossy` does (2 %).


| analysis | pass when |
|---|---|
| op | every node within 1 uV or 1e-6 relative; currents within 1 nA or 1e-6 relative |
| tran | max abs(ours - ngspice) <= 0.1 % of the ngspice signal range (flat signals: the op tolerance) |
| ac | abs(d magnitude) <= 0.01 dB and abs(d phase) <= 0.1 deg wherever the ngspice magnitude is within 160 dB of the signal's maximum and of the largest node |
| dc sweep | every point within the op tolerance |
| tf | gain, input impedance and output impedance within 1e-6 relative (1e-12 absolute) |
| four | harmonic magnitude within 1e-4 relative or 1e-6 V absolute; phase within 0.01 deg where both magnitudes are above 1e-6 V; THD within 1e-4 relative or 1e-6 absolute |
| sens | every row both simulators compute within 1e-5 relative (5e-5 for a diode `n` row), 1e-9 absolute floor; a row ngspice cannot compute is a `knownDifferences` entry, never a loosened tolerance |

**PASS\*** (op and dc only): ours is within tolerance of ngspice run at reltol 1e-10, while ngspice at the
suite reltol is itself further than the tolerance from that converged answer (its Newton loop stopped
early). It is printed separately so it is never mistaken for a plain pass.

**PASS~** (tran only): the pointwise check failed, but the edge-aware check passes. Between consecutive
source corners (pulse / PWL breakpoints, where both engines put a time point) the window integral (charge
for a current, volt-seconds for a voltage) of ours and of ngspice, each integrated on its own accepted
points, agree to 0.1 % of the largest window integral, and the settled values just before each corner are
within the pointwise tolerance. With no source corners (sine drives) 200 equal windows are used and the
time points both simulators computed replace the settled values (at least 20 needed). The pointwise
error is then linear interpolation between differently placed points across fast edges (C dv/dt current
pulses at 20 ns gate edges), not a solution difference.

`--grid ngspice` compares on ngspice's own accepted points only (ngspice exact there, ours interpolated)
instead of the union of both grids.

When a transient signal fails, the tool reruns ngspice with a 20x smaller max step and reltol / 100 and
reports which side is closer to that reference, the error on ngspice's own time points (ours
interpolated) and the error at the time points both simulators computed; that separates interpolation
at edges from a real difference. Raw points: `cargo run --release -p bs-verify --example dump -- <bsc> <stop>
<max_step> "<signal>" [t0] [t1]`; gmin scaling: `--example gminprobe`; DC convergence: `--example dcprobe`.

Note on transient tolerances: linear interpolation of a fast edge between differently placed time points
is itself an error of order h^2 v''/8. A suite transient must resolve its edges (max step well below the
edge time) for the 0.1 % rule to measure the simulators rather than the interpolation.

## Suite

`verification/circuits/<name>.bsc` + `<name>.verify.json` (`{"note", "analyses": [{"type": "op"},
{"type": "tran", "stop", "maxStep"}, {"type": "ac", "source", "fstart", "fstop", "ppd"}, {"type": "dc",
"source", "start", "stop", "step"}, {"type": "tf", "source", "output"}, {"type": "four", "freq", "output",
"harmonics", "grid", "periods", "settle", "stop", "maxStep"}, {"type": "sens", "output", "param"}], "signals"?,
"knownDifferences"?}`). Layout follows docs/SYMBOLS.md pin offsets; every pin has a wire stub ending in a net label or a
ground symbol. A `four` sidecar that omits `harmonics` / `grid` / `periods` gets ngspice-47's defaults (9, 200, 1); when
`stop` / `maxStep` are 0 (or absent) the engine's `four_plan` sizes the transient and the same values are given to
ngspice. `grid` and `periods` are sent to the `fourier` command as `set fourgridsize` and `set nperiods`, and ngspice-47
honours both: a sidecar that changes them is compared on its own window and grid (the printed `Gridsize:` /
`No. Periods:` are checked against the sidecar, so a table from another window fails the analysis instead of being
compared).

| circuit | devices / analyses |
|---|---|
| divider | res, vdc, idc: op, dc |
| rc_step, rc_sine | cap, vpulse / vsin (offset, phase): op, tran, ac |
| rl_step, rlc_step | ind (branch current), series RLC ringing: tran, ac |
| rlc_sine_esr | cap esr, ind dcr (internal nodes): tran, ac |
| diode_rectifier, diode_recovery, diode_ac | diode is/n, rs, cj0, tt: tran, op, ac |
| zener_regulator, zener_clipper | diode bv / ibv: op, dc, tran |
| bjt_ce | npn Gummel-Poon subset (is, bf, br, vaf, rb, cje, cjc): op, tran, ac |
| bjt_diffpair | npn pair + pnp mirror, idc tail: op, dc, ac |
| bjt_pnp_switch | pnp saturation with cje / cjc: op, tran |
| nmos_inverter, pmos_inverter, cmos_inverter | level 1 (vto, kp, lambda): op, dc transfer, tran |
| nmos_cs_ac | nmos with cgs / cgd: op, ac, tran |
| jfet | njf common source, pjf follower: op, tran, ac |
| controlled_sources | vcvs, vccs: op, tran, ac |
| tf_opamp | vcvs inverting op-amp stage (Rin 1 k, Rf 10 k, gain -1e5, Ro 50): tf (gain, input and output impedance) |
| tf_opamp_device | built-in 3-pin op-amp (default gain 1e5, GBW 1 MHz) inverting stage (Rin 1 k, Rf 10 k, Ro 50): tf (gain, input and output impedance) |
| four_clipped | 1 kHz sine into a 1 k / diode clipper (is, n, rs): four (H1..H9, THD) |
| sens_diode | diode DC sensitivity (vdc, res, diode is/n/rs): sens (every row both simulators have; ngspice's d1:rs is 0 = known difference) |
| xfmr | coupled inductors (k): tran, ac |
| switch | closed / open switch: op, dc |
| pulse_pwl | vpulse with delay and unequal edges, vpwl: tran |
| current_sources | idc, isin (sign convention): op, tran, ac |
| rc_ladder50 | 50-node RC ladder: op, ac |
| hier/hier_flags | hierarchical sheets, power flags, globals (net-name mapping): op, dc |
| semi/ (110) | full ngspice diode, Gummel-Poon BJT, MOSFET level 1 / 2 / 3, VDMOS and JFET cards: 1N4007, 1N4148, 1N5819, zeners, 2N3904, 2N3906, BC547B, 2N3055, MJE3055, TIP31C, 2SA1576A, full card, temperature -40 / 100 °C: op, dc, ac, tran |
| tline_step | lossless line (ngspice `T`): 50 Ohm step into open, short, 25 Ohm and 100 Ohm loads: op, tran |
| tline_lossy | constant R line against ngspice LTRA (exact convolution) with the engine's lumped-loss sections: op, tran (`tranTol` 2 %; 32 sections agree with LTRA to 0.3 %) |
| tline_stub_ac | open and shorted quarter-wave stubs, exact two-port in AC: op, ac |
| tline_diff, tline_diff_ac | coupled pair by modes (ngspice: one `T` per mode + B / F sources): op, tran with lumped conductor R; lossless ac |
| tline_microstrip | microstrip from geometry with skin / dielectric cells (ngspice runs the same ladder): op, tran |

`bspice verify <dir> --all` also runs circuits without a sidecar: op, a transient from `sim.simulate` (or
3 periods of the slowest periodic source) and AC on the first sine source. Circuits with approximate-class
parts are listed as SKIP with the parts named.

### Sidecar keys of the beta suite (0.7.1+)

- `expect`: closed-form checks on the engine's own result, each `{analysis, nth, signal, measure, at, from, to, level,
  edge, value, rel, abs}` or a datasheet window `{min, max}`, with the `formula` it came from. Measures: the value at a
  point (op, sweep value, time, frequency), final, min, max, mean, rms, pp, cross (time of a level crossing), count,
  freq, period, duty; AC db, mag, phase; noise onoise, inoise (density at `at`), onoise_total. The rows are added to the
  analysis they read and shown as `V(OUT) ... (closed form)`.
- `reference`: `ngspice` (the export, default), `expect` (no ngspice run, the closed forms are the checks: parts with no
  export) or `netlist` with `referenceNetlist` (a hand-written ngspice netlist next to the sidecar: nodes carry the
  circuit's net names, sources the exporter's element names, the AC source its own `ac 1`).
- `{"type": "noise", "output", "source", "fstart", "fstop", "ppd"}`: output noise density and total against ngspice
  `.noise` (relative tolerance `noiseTol`, default 1e-3).
- `{"type": "tf", "source", "output"}`: ngspice `.tf` on the same deck (plot `tf1`): `gain` (V(output)/source, in
  `V/V` or `V/A` when the source is a current source), `input_impedance` at the source and `output_impedance` at the
  output node, at 1e-6 relative (1e-12 absolute). The source must be an independent source and the output a node
  (`OUT`, `V(OUT)` or `V(OUT,REF)`).
- `{"type": "four", "freq", "output", "harmonics"?, "grid"?, "periods"?, "settle"?, "stop"?, "maxStep"?}`: a Fourier
  analysis of the last `periods` whole periods at `freq`, compared with ngspice's `fourier` command on the same exported
  transient. `output` is a node (`V(OUT)`, also `V(OUT,REF)`) or a current ngspice saves (`I(V1)`, `I(L1)`); another
  part's current is refused with the reason, because ngspice has no vector for it. Rows are `H1`..`HN` (magnitude in
  `max_abs`, phase in `secondary` where both magnitudes are above 1e-6 V)
  and `THD` (a fraction). The defaults are ngspice-47's: 9 harmonics, 200 grid points per period, one period; `stop` /
  `maxStep` 0 (or absent) take the engine's `four_plan` transient, and ngspice runs the same stop and step, because the
  phase reference is the window start (`t_end - 1/freq`).
- `{"type": "sens", "output", "param"?}`: ngspice `.sens` on the same deck: every engine row ngspice also computes,
  named `<part>.<param>` (`V1.v`, `R1.r`, `D1.is`, ...), with the compound unit of the sensitivity (`V/ohm`); `param` is
  the engine's row filter (`R1.r`, `R1`, `r`; empty = every row). A row ngspice cannot compute is a `knownDifferences`
  entry with its proof (the diode `D1.rs` row: ngspice's `d1:rs` is 0, ours is +3.4571425e-4 V/ohm, hand-confirmed by a
  whole-operating-point central difference).
- `bug`: a known bug the circuit exposes; it stays failing and every failing row names the id.
- `covers`: the spec's coverage metadata, copied into the sidecar: the part types, variants and keys, and the start
  mode of the transient, `start: ["dc"]` (the default: the transient starts from the DC operating point) or
  `start: ["uic"]` (a capacitor or inductor sets `ic`, so the transient starts with no operating point and every node at
  0 V, like ngspice `.tran ... uic`). `python verification/tools/gen_suite.py --specs --list` prints that axis for
  every generated circuit and `--specs --check` refuses a `start` that disagrees with the circuit's parts.
- A default signal whose net has no element in the reference deck (the open null pins of an 8-pin op-amp) is not compared
  and the analysis note names it (D25). A circuit with a part the exporter leaves out is SKIP with the part named (D19).
- A folder run reports a `.bsc` without a sidecar as an error (D18); sheets used by another circuit of the folder are
  not, and vendor circuits are SKIP (they are compared by `--all`).
- Threads: Auto is at most 6, and any count is lowered to what the free memory holds (512 MB plus 256 MB per thread);
  an ngspice refusal for memory reads "RAM short" (D17). `--all` can cache ngspice results by deck hash and ngspice version
  (`--cache <dir>` or `BSPICE_VERIFY_CACHE`, off by default: the examples take about 9 GB, and a warm run of `verify
  examples --all` saves only about 20 %, 204 s against 257 s on 4 threads, because the engine side is not cached).

`verification/circuits/gen/` is written by `python verification/tools/gen_suite.py --specs` from `verification/gen/`
(see the README there).

### Start mode (dc / uic)

Start mode is an axis of the coverage list: `python verification/tools/gen_suite.py --specs --list` prints, for every
generated circuit, the part types and variants it covers and whether its transient starts from the DC operating point
(`dc`, the default) or from rest (`uic`: a capacitor or inductor sets `ic`, so every node starts at 0 V and no operating
point is solved, as ngspice `.tran ... uic`). A `covers` entry may name its axis in `start`, and `--specs --check`
refuses a `start` that disagrees with the circuit's parts. The `uic` axis holds 13 circuits: `gen_t555_cmos`, `gen_relay_spdt_timing_uic`, `gen_ssr_turn_on_uic`,
`gen_ntc_inrush_uic`, `gen_selfheat_vdmos_uic`, `gen_battery_plain`, `gen_battery_polarisation_uic`, `gen_battery_chemistries_uic`,
`gen_fuse_melt_uic`, `gen_chgctl_precharge_uic`, `gen_batprot_uic`, `gen_scr_uic` and `gen_mov_uic`; the `dc` axis holds the rest of the generated suite (272 circuits), including the
dc counterparts `gen_battery_polarisation` and `gen_t555_noic`. `gen_battery_polarisation_uic` is the battery's
polarisation network started from rest (its note gives the closed form: 11.998800 V once C1 has charged; it was added
after the 1.2.0 run).

## Current results

1.0.0 (28 November 2026, V7): every signal source and variation the app offers is compared with ngspice, signal by signal: `verification/gen/p1_signals.json` writes 17 circuits `verification/circuits/gen/gen_sig_*` (67 analyses, 875 signals): sine delay with phase, negative amplitude, phase past 360 degrees, damping, 100 kHz; current sine delay, damping and `rp`; EXP, SFFM and AM as voltage and current; SFFM and EXP against ngspice's own SFFM() and EXP(); pulse inverted, width 0, no low time, 1 % duty, one shot and the Duty field; PWL `td`, `r = 0`, a vertical step, a list starting after 0, `r` past the end, `r` at a step; function generator levels, offset, duty, edges, phase and delay for every wave (voltage and current); square extremes and a clamped edge; `ac_mag` / `ac_phase` of every independent source; a DC sweep of every source type; noise with each source type as the input; E, G, H, F driven by signals, with limits; voltage-controlled switches driven by a sine and a pulse; `rs` of every voltage source; the behavioural source `bsrc` against hand-written ngspice B sources (op, transient, DC sweep, AC). `bspice verify verification/circuits`: 459 of 459 circuits, 862 of 862 analyses, 5,788 of 5,788 signals pass (the V34 run of 8 December 2026: the `.tf` comparisons are 6 signals over two circuits, `.four` 10 and `.sens` 5, the 21 new ones). Not comparable: ngspice-47's own AM() gives about VA at every time point (AM(1 0.7 1e3 2e4 1e-4): 1.000 V at 337.5 us where the formula gives -1.697 V) and its SFFM() gives 0 at t = 0 instead of VO, so the export writes both as B sources with the formula and closed forms check them. The variation table is in .claude/agent-reports/v7-ngspice-coverage.md.

Latest (0.9.0 beta, 20 November 2026): `bspice verify verification/circuits` runs 438 circuits, 791 analyses and 4892 signals, and all pass: 3,797 signals against ngspice, 1,095 against a closed form or a datasheet window (the generated suite in `verification/circuits/gen` is most of the growth). `verification/params`: 74 circuits, 117 analyses, 417 signals, all pass. `bspice verify examples --all` compares 193 of the 715 examples point by point (3,415 signals): the rest hold approximate-class parts (skipped, with the parts named) or vendor models (APPROX). No count of "715 circuits verified" is right: 715 is the number of examples that open and run, and DEVICES_EXT.md 0.2.1 lists which part types go to ngspice.

0.7.0: `bspice verify verification/circuits` ran 177 circuits, 397 analyses and 2458 signals, and all passed (24 of them, in `verification/circuits/devices`, check every device family at its defaults, its variants and datasheet keys, at -150, -40 and 125 C, POLY sources, a 0 Hz sine and a repeating PWL). `verification/params` holds 74 small circuits, 117 analyses and 417 signals, and all pass (`bspice verify verification/params`). 30 of them (`px_*`) check one datasheet parameter each against ngspice or a hand calculation: resistor and capacitor temperature coefficient, voltage coefficient and leakage, inductor saturation and self-resonance, diode and LED forward voltage and reverse current, IGBT on-state, tail and capacitances, source shapes `sffm`, `am` and `exp`, source resistance, limited controlled sources, MOSFET Rds(on). 42 (`p3_*`) check the ngspice export of parts that had none: comparator, 555 and 556, the `reg` power block, the `ldo` family, supercapacitor, three-terminal capacitor, ferrite bead, crystal and resonator, varistor. 2 (`hi_*`) check the export of a shunt reference whose anode is not ground and of a varistor at surge currents. Old circuits give the same numbers as before: a new parameter left out runs the old arithmetic bit for bit.

Before that (transmission lines added): suite 144 / 144 circuits pass (28 + 6 transmission-line + 110 semi circuits: diode, BJT incl. Kull quasi-saturation, MOSFET level 1-3, VDMOS, JFET; lc_highq included); transmission-line examples (`bspice verify examples/transmission-lines --all`) 10 / 10 circuits, edges as PASS~ (ngspice's `T` does not land arriving edges); examples 43 / 44 exact-class circuits pass (12 signals as PASS~, the one FAIL is ngspice stopping on h-bridge-motor); vendor 12 / 12.

### First run (2026-10-18, main with the merged engine, before the fixes)

Suite: 22 / 26 circuits, 53 / 57 analyses, 381 / 388 signals pass. Worst error per device type:

| device | analyses pass | op | tran (% range) | ac (dB / deg) | dc |
|---|---|---|---|---|---|
| res | 50 / 54 | 1.2 uV | see failures | 6e-6 / 7e-5 | 7.2 uV |
| cap | 30 / 31 | 13 nV | 11.7 (nmos_cs_ac start-up, F3) | 1e-7 / 3e-6 | 1.4 uV |
| ind | 5 / 5 | 0 | 0.028 | 6e-9 / 7e-8 | 0 |
| xfmr | 2 / 2 | 0 | 0.010 | 6e-6 / 7e-5 | |
| diode | 7 / 8 | 0.1 nV | 0.33 (diode_recovery, F2) | 8e-9 / 3e-8 | 6.1 uV (PASS*) |
| npn | 5 / 6 | 1.2 uV | 0.092 | 4e-7 / 3e-6 | 7.2 uV (F4) |
| pnp | 3 / 5 | 1.2 uV | 0.33 (bjt_pnp_switch, F2) | 4e-7 / 0 | 7.2 uV (F4) |
| nmos | 8 / 9 | 5e-15 V | 11.7 (F3) | 3e-8 / 1e-7 | 1.4 uV |
| pmos | 5 / 5 | 9e-16 V | 0.099 | 0 | 1.4 uV |
| njf, pjf | 3 / 3 each | 2e-15 V | 0.0007 | 5e-15 / 0 | |
| vcvs, vccs | 3 / 3 each | 0 | 0.0012 | 5e-12 / 2e-11 | |
| switch | 2 / 2 | 1e-13 V | | | 1e-13 V |
| vpulse, vpwl, vsin, idc, isin, vdc | all pass except the circuits above | | | | |

Open failures and their causes: F2 no LTE check after breakpoints,
F3 first transient step, F4 BJT substrate gmin, F7 timestep collapse in switching converters at tight
reltol. Examples (`bspice verify examples --all`): 17 / 43 exact-class examples pass; the run lists the rest.

Vendor models (`bspice verify-vendor`): 12 / 12 KiCad-Spice-Library models (1N4148, 1N4007, 1N5819,
1N4733A subckt, 2N2222, 2N3906, BC547B, 2N7002 and BSS84 VDMOS, AO3400 subckt, LM358/NS and TL072
op-amp subckts) give identical results through our path (file decoding, extraction with dependencies,
LTspice parameter removal, `ako:` expansion, DEVICES.md -> model node mapping) and a direct ngspice run of
the untouched file. A swapped pin map is detected (test `vendor_path_catches_a_wrong_pin_map`). Vendor
runs use ngspice's default tolerances, as Simulate does (LM358/NS stops with "timestep too small" at
reltol 1e-6 even in a direct run).

## Vendor-model path for `.bsc` files

A `subckt` part (docs/DEVICES.md) with `model`, `lib` and `pinmap` (our pin index for each subckt node,
in node order) is exported by `bspice export-spice` through `bs_verify::vendor::export_with_vendor`: the
model file is found next to the circuit or in KiCad-Spice-Library, decoded, the named `.subckt` /
`.model` is extracted with its dependencies, converted (LTspice informational parameters, `ako:`,
`Rser` / `Rpar` / `Cpar` on C and L, RKM numbers, `temp`, `.param` ordering) and inlined, and the part
becomes `X<id> <nets in pinmap order> <model>`. Constructs ngspice cannot run (LTspice ideal-diode models,
A-devices, encrypted files) are refused with the file, line and construct named.

`bspice verify <dir> --all` also handles circuits with vendor `subckt` parts: when every vendor part has a
behavioural equivalent (`equiv`), ngspice runs the vendor models (default reltol 1e-3, as Simulate) and
bs-engine the equivalents, and the circuit is reported as APPROX ±x % (worst transient voltage error in %
of range), never PASS / FAIL. Without an equivalent the circuit is SKIP ("accurate-only"). Example:
`verification/circuits/vendor/lm358_equiv.bsc` (LM358/NS vs the op-amp macromodel: APPROX ±26.8 %, on the
virtual-ground node; the output is within 0.36 % of range).

From 0.8.0 the vendor side of `verify` is the deck Simulate and `bspice tran` run (`bs_models::accurate`): the model files
are found through the same roots (`BSPICE_MODELS`, the installed Model library, the circuit's folder, the LTspice
library), with KiCad-Spice-Library as the fallback for the fixtures, and a missing file names every place looked. The
APPROX figure of a switching vendor circuit is its steady state (last-quarter means, switching frequency and duty), with
the pointwise figure beside it (boost-uc3843: 2.1 % against 192.1 % pointwise). A circuit compared by its op alone takes
the op's node-voltage error as its figure. Only ngspice's own non-convergence counts as "no DC operating point" (not
comparable). A missing ngspice or model file is an error. A run that compares nothing is a SKIP with the reason and exits
1, never "0 / 0 pass" or APPROX 0.00 %. A circuit over the 64 MB text limit is an error row of its own, as in every other
command.

**Not comparable is not a failure.** A comparison with ngspice fails only when ngspice has the function (a model or
element for the part) and the results disagree. Parts ngspice cannot simulate (the MCU, ctrl scripts, behavioural blocks
with no ngspice element) are checked on the engine's own result against a closed form or a datasheet window (`expect`),
and the run notes "closed-form checks on bs-engine's result (no ngspice reference for these parts)". 162 of the 438
circuits are checked that way. Where ngspice has an equivalent element and the export lacks it, that is a gap to close
(the voltage-controlled switch got its export in 0.8.0).

## Approximate class

`bspice verify-approx` (and the "Approximate class" section of verification/report.html) runs each
behavioural block in a small circuit in bs-engine and the same circuit with a reference in ngspice (vendor
model, transistor-level circuit) or a closed form, and measures gain, -3 dB frequency, slew rate,
output voltage, dropout, ripple, delay, frequency or duty. The worst error per device type is stored in
`verification/status.json` and shown by `bspice report` as "approximate ±x %". Current: opamp ±4.3 %
(TL072 slew; LM358/NS -3 dB at gain 11 within 0.96 %), comparator ±47 % (LM393 delay, F10), reg:buck ±98 % (ripple, F11), reg:ldo ±1.3 %, ldo:adj3 ±0.8 %, buckic:async ±100 % (averaged, F12),
vref ±0.0 %, timer555 ±1.2 %. EXT_MODELS.md reference checks (closed forms or ngspice reference circuits): within 0.1 %: ntc, rtd,
tcouple, xtal, bridge, mov, inamp, mult, dcmotor, relay (coil current and contact time), solar,
photodiode, led_rgb, lamp, digipot, charger; opto 0.33 %; timer556 1.2 %; audioamp 2.5 %; fuse 3.3 %
(hot-resistance effect); boostic:async 8.8 %; darr:uln2003 14 % (F14); ota 78 % (F15). `bspice verify-approx`
prints the full list with values.

Op-amp and comparator, what drives the error (V4, 28 Nov). Op-amp: the fixtures run the stand-in the live view gives the
vendor model (the catalog's fit of the same macromodel text), not the datasheet numbers. Three stand-ins against National's
LM358 macromodel, non-inverting gain 11, -3 dB point 74.05 kHz: the datasheet numbers (GBW 1 MHz, one pole) 90.16 kHz
(+21.7 %); the fit with GBW = the measured unity-gain crossing and one pole 57.61 kHz (-22.2 %); the fit since V4, GBW =
the -20 dB/decade product a decade below the crossing (784 kHz) and the second pole that puts the crossing where the
macromodel has it (638 kHz, phase margin 44 degrees: `pm` 51.9) 73.34 kHz (-0.96 %). The TL072's step at gain 10 is
bandwidth-limited, not slew-limited: 5.53 V/us with the datasheet's GBW 3 MHz, 6.22 V/us with the fit's second pole, the
macromodel 6.50 V/us (4.3 %). Comparator: the open-drain output used to cross a 5 kOhm pull-up's middle 35.9 ns after
the input whatever `tpd` was (1.3 us set), because its conductance (1 - s) / rout reached the pull-up's 1 / 5 kOhm after
0.2 % of the edge; it now sinks toward a level that falls with the edge, so it crosses when the push-pull output would.
`tpd_od` was read at the step that located the crossing (a few mV of a 100 mV step), it is now read at the largest
overdrive since. With the LM393 datasheet's negative-transition response times as `tpd_od` (TI SLCS005AH figure 7-3:
0.79 / 0.52 / 0.35 us at 5 / 20 / 100 mV overdrive) the block's delay is 351 ns at 100 mV, the datasheet's 0.35 us; the
Bordodynov LM393 model it is compared with gives 240 ns, faster than its datasheet, hence the 47 %. Controllers: pwmctl:vmode (fsw, dmax; TL494 / TPS40200 examples within 0.04 % of their design Vout), pwmctl:cmode 0.42 % (UC3843 example), pwmctl:pfc_tm 7.1 % (on-time), pwmctl:llc 7.9 % (load amplitude vs ideal first harmonic), supervisor:reset 0.00 %, gatedrv:low 6.3 % (tpd plus the output edge).

## Reports

`bspice report f.bsc [--html out.html] [--fft "<probe label>"] [--svg schematic.svg]` and the desktop
command `report({ json, path?, out?, fftProbe?, schematicSvg? })` (src-tauri/src/report.rs) build one
self-contained HTML page (Barlow from Google Fonts is the only external link; prints to PDF with a light
print stylesheet): schematic (the editor's SVG when given, else the `bspice render` PNG), diagnostics,
part list with parameters, class and model source, operating point (node voltages, part currents and
power), every probe's waveform with min, max, mean, RMS, p-p, frequency, duty, rise / fall time and ripple,
the FFT of one probe (whole periods with a rectangular window when periodic, THD of harmonics 2-10),
AC Bode with gain at f start, peak gain, -3 dB band and gain / phase margins, engine and ngspice
versions, and the verification status of every device type used (from `verification/status.json`).
Analysis settings come from `sim.simulate` / `sim.ac` in the file, else from the circuit's
`.verify.json`.

## Against other simulators

`docs/ROBUSTNESS.md` runs the same decks through ngspice and LTspice as well and counts how many run to the end and how well they agree (tools/robustness).
