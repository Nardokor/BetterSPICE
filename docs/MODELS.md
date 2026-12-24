# Vendor SPICE models in BetterSPICE

Code: `crates/bs-models`.

BetterSPICE uses the model catalog (`ui/public/catalog/models-*.json`, deduplicated models from KiCad-Spice-Library, `library/raw` (vendor downloads and community collections) and the local LTspice install, indexed by `tools/model-index`; see "Catalog sources and coverage") in three ways:

1. **Live view, SPICE-identical.** Discrete `.model` cards (D, NPN/PNP Gummel-Poon, NMOS/PMOS levels 1-3, VDMOS, NJF/PJF) map 1:1 onto our exact-class devices. They simulate live with ngspice's equations.
2. **Live view, behavioural.** Subcircuits (op-amps, comparators, regulators, references, and discretes modelled as subcircuits) get our macromodel parameters fitted from ngspice benches, with the fit error recorded.
3. **Simulate (accurate).** The real vendor model runs in ngspice (`prepare_accurate`, below).

## Finding a model by its plain part number (0.9.0)

`bspice models info`, `models show`, `models smoke` (flag `--mpn`, `--only` is accepted too) and the MCP `model_info` tool take a plain number such as `1N5819`, `AMS1117` or `TPS54331`, not only the catalog id or the exact `mpn`. One shared function does it (`bs_models::partname::find_part`, the same rules in `ui/src/panels/library/partname.ts` for the library search and the agent's `model_info`):

1. The name is reduced to a core: lower case, the prefixes `di_ d_ m_ x_ u_` (or `q` before a digit) and the suffixes `_trans -trans _ca _c _cordell -springer _npn _pnp _model _spice` removed.
2. Match levels: exact (id, `mpn` or the audited `part`), equal cores, then the query plus a short tail of known words or voltages (`3.3`, `5v`, `adj`). A glued digit or a long word means another part, and a query under 4 characters gets no fallback.
3. A validated model (works or converted) beats the rest, then the lowest level. When what is left differs only by voltage the answer is the list (`needsChoice`), otherwise the best pick with `alsoMatched` and a note saying which and why.

## Import a model file (one step)

A maker delivers a model file (`bc337-40_spice.lib`) and often its LTspice symbol (`bc337-40.asy`), loose or in one zip. `bspice models import` turns the pile into one ready part; the MCP tool `import_model` returns the same JSON. No catalog entry, no wizard, and the part carries its model text and symbol, so it runs on another computer.

```
bspice models import <file|folder|zip>... [--model NAME] [--name MPN] [--out FILE|DIR]
                     [--place CIRCUIT.bsc] [--at X,Y] [--id REF] [--save] [--replace] [--quiet]
```

1. **Sort the pile** (`bs_import::pile`): a zip is unpacked in memory (one level, entry names checked), a folder is walked to depth 2 for model, symbol and zip files. Each file is classed by its content first (a `.subckt`/`.model` card is a model; `Version 4` + `SymbolType` + `PIN` is a symbol; a schematic goes to `bspice import`), then by extension. Loose symbols, pictures (`.svg`, no pin data) and datasheets are named as such instead of becoming a part. Caps: 64 model files, 32 symbols, 200 files, 64 MB per file, 256 MB unpacked.
2. **Classify the model** (`bs_models::usermodel`): NPN/PNP, NMOS/PMOS levels 1-3, VDMOS (by `pchan`), NJF/PJF, D (zener / schottky / LED / rectifier), and a subcircuit that is exactly one such device plus its resistors, capacitors, inductors and body diode. The part type comes from the inner `.model`, never from the name; the pin map comes from the `.subckt` pin names and order (`E C B` is mapped). A subcircuit of more than one device becomes a `generic.subckt` box with the file's pin names (the live view draws the box, Simulate runs the vendor text).
3. **Read the card values** after substitution: the file's `.param` cards, the subcircuit's `params:` in header order, the body `.param` cards, then `map_model` with `{...}` expressions evaluated (including `pi`, integer division, unary minus). The result is `model.live.p` - the very parameters the live engine reads - so a BC337-40 card with `Bf={hfe}` and `Is={Ices/2}` shows hFE 630 and 1 nA instead of the engine defaults. A card that depends on circuit voltages is accurate-only: the part is model-only (Simulate runs it, the live view has no values) with `W_IMPORT_MODEL_LIVE_NONE`. AKO is expanded one level; an undefined parameter is a refusal naming it.
4. **Convert the symbol** when the pile has it: same fit rule as the library path (pin count, `SpiceOrder` 1..n), pins renumbered to the node order, id `ltspice-<stem>`, embedded in the part (docs/SYMBOL_FORMAT.md §10). Without it the part uses the built-in symbol of its device.
5. **Assemble the part** (`crates/bs-cli/src/model_import.rs`): a `.bspart` (1.2) with identity (MPN, maker from the header comments, description), one package pin per node, the template's required values from the card (hFE = BF; Vth / Rds(on) from VTO / KP; Vf at 10 mA from IS / N / RS; Vz = BV at IBV; Idss = BETA·VTO²), the card metadata the template has (`vceo`, `ic_max`, `ft`, `cob`, `cib`, ...), `model.live`, and `model.spice.text` with the definition and everything it uses (the closure; no `.include`, no machine path; 256 kB cap). The validator must accept it; a part that `bspice parts validate` would reject is an internal refusal.
6. **Write only where told**: `--out` (a `.bspart` or a folder), `--save` (the user parts library, `%APPDATA%/BetterSPICE/parts`), `--place` (adds the part, its symbol and its pin points to a `.bsc`; `--at`, `--id`). Without one of them nothing is written and the JSON is printed.

The JSON has `ok`, `summary` (MPN, maker, kind, type, model, modelType, dialect, pins, live class and params, symbol source, text hash, provenance, `files`: every file of the pile with its role `model` / `symbol` / `picture` / `ignored` and `encrypted`, and `mos`: a MOSFET subcircuit's `rdsOn` estimate at 10 V gate drive and `bodyDiode`), `part` (exactly the object `--out` writes), `written`, `placed` and `diags`. Exit codes: 0 part built (warnings allowed), 1 refusal, 2 usage. An encrypted file beside a readable model is left out with `W_IMPORT_MODEL_LEFT_OUT`; it is never the file read and never counts toward `W_IMPORT_MODEL_MULTI`.

Refusals name the file and the fix: no model card, a symbol alone, a picture or datasheet, a schematic or netlist (use `bspice import`), several definitions without `--model`, an encrypted file or body, an undefined parameter, a card type with no part (SW, R, ...), an unresolved AKO base, a missing model card, text over the cap, an existing output without `--replace`. `bspice import` on a model file, a model-only `.cir` or a model+symbol zip answers with the `bspice models import` hint instead of "not a schematic".

## Pipeline

```
file -> decode -> logical cards -> Library (models, subckts, globals, diags)
     -> closure(def)            self-contained deck: the definition + what it uses
     -> convert(deck)           ngspice-native deck + rule ids + W_CONVERT / E_MODEL diags
     -> benches (class)         ngspice raw (ngbehavior=ltpsa), then converted (native)
     -> status + measurements   works | converted | encrypted | broken
     -> map / fit               model-params: exact | approx | accurate-only
```

| Stage | Module | Notes |
|---|---|---|
| Decode | `text.rs` | BOM, UTF-16LE/BE **without BOM** (by NUL-byte ratio), UTF-8, Latin-1 fallback; CR / CRLF normalised. SPICE numbers with suffixes, unit tails (`10uF`), RKM (`4k7`, `4r7`), `µ`, HSPICE `X`; decimal scales are applied in the exponent so `10u` is exactly `1e-5`. |
| Parse | `parse.rs` | `+` continuations (also across comment lines); `*`, `;`, ` $ `, `//` comments; `.lib name` / `.endl` sections; `.include`, `.inc`, `.lib file [section]` resolved next to the file, then the LTspice `lib/sub` and `lib/cmp` folders (case-insensitive: an include written on Windows, `.INC BODY.INC` for `body.inc`, is also found on a case-sensitive file system, `parse::join_any_case`); `.lib <file> <section>` reads only that section of the file, as ngspice and HSPICE do (`Library::lib_selects`, `find_model_sec`); `.model` with or without parentheses, `AKO:`; `.subckt` pins, `PARAMS:`, LTspice bare `k=v`, SIMetrix `{k=v}`, PSpice `OPTIONAL:`; nested subcircuits; vendor damage: missing `.ends` (when a file has fewer `.ends` than `.subckt`, the next `.subckt` closes the open one), `.ENDS*////` and `.ENDS.SUBCKT X` glued cards, junk lines (`-`). Encrypted content: PSpice `$CDNENCSTART…$CDNENCFINISH`, LTspice "Encrypted File", HSPICE `.protect`. All problems are Diags with file, line, construct and model name. |
| Closure | `deck.rs` | The definition, the models and subcircuits it instantiates (transitively, local definitions first), AKO bases, binned models (`name.0`, `name.1`, ...), and only the global `.param` / `.func` cards it uses (fixpoint over identifiers). A broken neighbour in the same library cannot break the bench. Every line keeps its origin (file, line), so ngspice's `netlist line no. N` / `Error on line N` maps back to the vendor file. Missing references (`X` subckt or `D/Q/M/J` model defined nowhere) are reported before ngspice runs. |
| Resolve | `resolve.rs` | Dependencies a definition uses but its file does not define (see "Dependency resolution"). `closure_full` = closure + resolver; validation, `check` and Simulate all use it. |
| Convert | `convert.rs`, `expr.rs` | Output is ngspice-native (runs with `ngbehavior` unset), see the rule table. |
| Map | `map.rs` | `.model` -> engine part params, class exact / approx / accurate-only. |
| Benches | `bench.rs`, `ic.rs` | One description produces both the ngspice deck and the equivalent `.bsc` for our engine. |
| Harness | `validate.rs`, `pool.rs`, `cli.rs` | Worker processes (ngspice is one global simulator per process), kill-and-restart on hangs or ngspice's "cannot recover", resumable shards. |
| Accurate | `accurate.rs` | `prepare_accurate(circuit) -> netlist` for Simulate. |
| PSpice | `pspice.rs`, `pspice_proc.rs`, `pspice_validate.rs` | Cadence-encrypted models: the whole circuit in the user's own PSpice install (invisible batch runs), validation and live-view fits through PSpice benches (below). |

### Dependency resolution (`resolve.rs`)

Vendor and community files often use a model or subcircuit they do not define: eSim subcircuits put `.include PNP.lib` inside the `.subckt` body, KiCad `spice_complete` libraries use models of a neighbouring file, PSpice examples expect `Q2N2222` / `Dbreak` from the simulator's standard library, PDK cells (sky130) need the PDK's global parameters. `deck::closure_full` resolves each name the closure reports missing, in this order, and stops at the first file that defines it as the right card (`.subckt` for `X`, a `.model` of a fitting type for `D` / `Q` / `M` / `J`, a top-level `.param` for a parameter):

1. `.include` cards inside the subcircuit bodies (loaded as ordinary includes; in the deck they become `* .include ... (inlined by bspice)`);
2. LTspice's implicit standard libraries (`lib/cmp/standard.*`, as before);
3. the files of the definition's own folder (a file named after the model first), then of each parent folder up to the collection root (`library/raw/<collection>`, the KiCad `Models` folder, the LTspice `lib` folder; a file outside these: its own folder only);
4. the whole collection when it has at most 3,000 files (one author's library: `CMOS/2x4_decoder/2x4.lib` uses `not` from `CMOS/NOT/not.lib`);
5. the collection's standard libraries (`STANDARD_LIBS`: eSim `deviceModelLibrary` and `SubcircuitLibrary`);
6. for subcircuits, LTspice's `lib/sub`;
7. `crates/bs-models/data/generic.lib`: standard-library cards (PSpice eval / breakout: `Q2N2222`, `Q2N2907A`, `Q2N3904`, `D1N4148`, `J2N3819`, `Dbreak`, ...; LTspice `1N4148`; the sky130 Monte Carlo switches), each copied unchanged from the file it names;
8. `crates/bs-models/data/global-deps.tsv`: part numbers that vendor files use without shipping them (TI benches use `MBR340`, Zetex subcircuits use `BSS138/ZTX`, old LTspice `level.2`), each mapped to the catalog file of the entry of that part that validates (`tools/model-index/global_deps.py` generates it from the check report; reviewed: an `EXCLUDE` list removes vendor internals that only share a name). A row with `ti` in the 7th column is a TI PSpice helper block (`delay`, `osc`, `one_shot`, `srlatchrhp_basic_gen`, `d_d1`, the PLD gates `and2` / `xor`, ...) that only TI files borrow: the TI exports leave these blocks out of some downloads and keep them in others, always with the same pins; the manual rows live in `MANUAL` in `global_deps.py`.

Rules that keep it honest: a part-local placeholder name (`DR`, `DX`, `DF`, `DMOD`, `D1`, `QN`, `NMOS`, `DSUB`, ...: `resolve::placeholder`) is only taken from the definition's own folder, never from a parent folder or the collection (every Diodes Inc zener defines its own `DR`); a file that defines the name more than once at top level is ambiguous and skipped; a model nested in another subcircuit is never borrowed. The binding (name -> file) is stored in the `Library` (`dep_files`, `dep_binds`; plain name lookups skip resolver files), so a worker that reuses the library for the next entry, `check` and Simulate (`accurate.rs` adds a warning naming each borrowed definition and its file) resolve identically. `bspice models convert <file> <name>` prints `resolved: NAME from FILE (how)`.

PDK parameters: identifiers with `__` (`sky130_fd_pr__nfet_01v8__toxe_slope`) and `mc_*_switch` that nothing in the deck defines are resolved the same way to top-level `.param` cards (typical-corner files first: `tt`, `typical`, `invariant`, `nom`); the closure then takes only the parameter cards it uses from those files.

TI HSPICE netlists whose body is scrambled without a marker (`X9=pu$\/ %FdD\%8` card soup in `ti-pspice/SC*/*.inc`) used to look like instances of undefined subcircuits; they are reported as `encrypted` ("scrambled netlist").

### Converter rules (ids as they appear in `rules`)

| Construct | Rule |
|---|---|
| HSPICE `'expr'` | `'expr'->{expr}` |
| `{{x}}` | `{{}}->{()}` |
| PSpice `&` / `\|` | `&/\|->&&/\|\|` |
| `IF(c,a,b)` | `if->ternary` (`(c) ? (a) : (b)`) |
| `LIMIT`, `PWR`, `PWRS`, `STP` | `limit->min/max`, `pwr->pow(abs)`, `pwrs->sgn*pow`, `stp->ternary` |
| LTspice `uplim`, `dnlim`, `buf`, `inv`, `uramp`, `table()` / `tbl()` | expressions from ngspice's `ltspice_compat` (BSD-3); `table()->pwl()` of the input clamped to the table ends (LTspice holds the end values, ngspice's `pwl` extrapolates: pwl(5, 0,0, 1,1, 2,3) = 9); tables with non-literal points (ngspice: "only *literal* points") and tables inside `.param` (numparam has no pwl) become a chain of ternaries that interpolates the same way |
| E/G `VALUE=`, HSPICE `VOL=` / `CUR=` | `E/G VALUE->B` (B-source; `I(E1)` references elsewhere are rewritten to `I(BE1)`) |
| E/G `TABLE {x} = (x,y)...` | `TABLE->pwl`, with the input clamped to the table ends (PSpice holds the end values; ngspice's `pwl` extrapolates). Also the 4-node forms `G n+ n- nc+ nc- table(x y ...)`, `TABLE=(...)`, `TABLE={((-l),(l),0,0,...)}`, pairs written `(0, 0)(1,2m)`, and a stray word after the last pair (`+ VT`) |
| E/G `LAPLACE {in} = {H(s)}`, LTspice B `laplace=` | `LAPLACE->state-space`: H(s) is evaluated to a rational function (parameters resolved), frequency-scaled, and realised in controllable canonical form with B-sources and capacitors. It is exact in DC, AC and transient. XSPICE `s_xfer` was rejected because its DC operating point is 0. `K/sqrt(s)` (EPCOS SIMID skin effect) becomes a 52-pole ladder, two poles per decade from 2π·1 nHz to 2π·100 PHz (`LAPLACE K/sqrt(s)->pole ladder (approximate)`, within 0.04 % from 0.1 Hz to 1 THz). The LTspice 4-node form `E1 o 0 i 0 laplace(H)` takes V(i,0). Other non-rational forms (`exp(-s*T)`) and improper H(s) are E_MODEL. Coefficients that use the subcircuit's own parameters (TI's `S_XFER`, instantiated with `PARAMS: c2_den=.. c1_den=..`) stay expressions: the frequency scale and the normalised coefficients are `.param`s of the subcircuit, so every instance runs its own H(s) (`LAPLACE of subckt parameters->per-instance coefficients`). ngspice has no LAPLACE source in any form, so both rules are required: Simulate runs the conversion from the start. |
| E/G `FREQ`, `POLY` | left to ngspice; `POLY(n)` with a single coefficient gets a 0 appended (XSPICE poly needs two) |
| LTspice E/G `vto=` / `dir=` (one-sided transconductance) and `max=` / `min=` limits | B-source (`LTspice E/G max/min/vto->B-source`; vto/dir are undocumented: `(approximate)`) |
| `CHEBYSHEV` | E_MODEL |
| PSpice VSWITCH / ISWITCH | B-source with PSpice's switch law R = exp(Lm + Lr·(1.5u − 2u³)), u = (Vc − Vm)/Vd held to ±1/2 (RON/ROFF beyond the thresholds, continuous slope), written as the conductance exp(−ln R / 2)²: Simulate runs ngspice with `ngbehavior=ltpsa`, where a B source's exp(x) is linear above x = 14 (measured: exp(15) = 2.405e6, e^15 = 3.269e6), so exp(ln R) made a 1 TΩ ROFF 17.6 MΩ (an OPA2990 gain stage 1.7 mV off PSpice's 2.00035259 V through its output clamp switches). The former XSPICE `aswitch` keeps interpolating beyond the thresholds in ngspice 47 (measured: 1e-9 Ω at twice VON, 3e32 Ω below VOFF) |
| LTspice `SW` / `CSW` | native (ngspice implements hysteresis and the negative-VH smooth switch) |
| LTspice `Rser`, `Lser`, `Rpar`, `Cpar` on C/L/V/B | explicit elements |
| LTspice ideal diode (`Ron/Roff/Vfwd/...`) | XSPICE `sidiode`. A card with a negative `Vfwd` or `Vrev` becomes a B source: `sidiode` reads those as 0 |
| LTspice OTA A-device | `LTspice OTA->B-source (approximate)`. Pins in1- in1+ in2+ in2- nc rail iout gnd. The equations of LTwiki's "Undocumented LTspice" page (the LTspice help gives the same parameters and defaults): Vdiff = (Ref - V(1,2))·V(3,4) (the second pair only when its nodes differ), Iraw = G·Vdiff; Isrc (or Isource, default Iout) and Isink (negative, default -Iout) with Iout 10 µA by default; no flag: Io = Isat·tanh(Iraw/Isat) + Idc, Isat = (Isink - Isrc)/2, Idc = (Isink + Isrc)/2; `asym`: Isrc·tanh(Iraw/Isrc) for Vdiff > 0, else Isink·tanh(Iraw/Isink); `linear`: Iraw; then + Ioffset, times buf(PowerUp). Io flows into the output; the output is clamped to Vlow..Vhigh (default 0..2 V, against pin 8) through Rclamp (default 1 Ω); Rout/Cout to pin 8. Epsilon (a gradual clamp, shape not documented) is converted as the sharp clamp and the note names the approximation; noise sources and EAclk are dropped. Noise-only OTAs (output on pin 8, or no input, no offset and no Idc) are dropped. Simulate runs the converted text from the start (`NGSPICE_REQUIRED_RULES`): ngspice has no OTA model, the raw text of the UC3842 / UC3843 family stops on its `powerup=` parameter and the failed first run left the process unable to run the converted text (an access violation in about half of the runs). |
| LTspice digital A-devices DFLOP, SRFLOP, COUNTER, AND/OR/XOR/BUF/INV (`digital.rs`) | XSPICE `d_dff` / `d_srlatch` / `d_fdiv` / `d_and`... with Td as the delay; reset over set as LTspice (SRFLOP: R before S, DFLOP: CLR before PRE): the latch sees `set AND NOT reset`, so it never gives XSPICE's unknown state; `ic=` above Ref starts it high; inputs through `adc_bridge` at `Ref` (default 0.5 V, as LTspice) above the common pin, inputs tied to the common pin ignored, pin 6 = inverted output; outputs Vlow..Vhigh above the common pin through Rout (default 1 Ω), Trise/Tfall as the bridge edges, Tau/Cout as a capacitor. Gate-to-gate nodes stay digital (no bridges). |
| LTspice SCHMITT | ngspice hysteresis switch (approximate, `convert.rs`) |
| LTspice MODULATOR, SAMPLEHOLD, VARISTOR (`digital.rs`, pins from LTspice's symbols) | MODULATOR: f = space + V(FM)·(mark-space) integrated on a 1 F phase capacitor, SIN/COS = V(AM)·sin/cos; SAMPLEHOLD: V(in+,in-) on a 10 pF hold capacitor through a switch, closed while S/H > Ref or for 5 ns after each rising CLK edge; VARISTOR: clamps out-com at V(noninvin,invin) through rclamp. Approximate (LTspice documents pins and parameters, not equations). |
| LTspice PHASEDET | E_MODEL naming the device and type |
| PSpice U-devices (`digital.rs`) | XSPICE digital primitives in native mode. ngspice's own `ps` translation only finds timing models defined inside the same subcircuit (vendor libraries define them after `.ends`), ignores IO models and the digital supply (outputs 0-3.3 V, inputs at 1.65 V) and needs `ngbehavior=ps`. Converted: gates, arrays, AO/OA/AOI/OAI, tristate gates, DFF/JKFF (negative edge)/SRFF/DLTCH, PULLUP/PULLDN, DLYLINE, LOGICEXP (`~ & ^ \|`), PINDLY (CASE delays: the TRN_LH / TRN_HL branch, else the largest; TRISTATE enables), one-bit STIM (PWL + bridge; Z = released), CONSTRAINT / WDTHCK / SUHDCK dropped (timing checks only). Delays from ugate/utgate/ueff/ugff/udly (typical; MN/MX by PSpice's 0.4 / 1.6 scale; `MNTYMXDLY=1\|3` picks min/max). Analogue boundary from the IO model (`uio` DRVH/DRVL when in the deck, else the family's dig_io.lib values): input thresholds TTL 1.4 V, CMOS half supply, ECL VCC-1.29 V; outputs pull to DPWR / DGND through DRVH / DRVL (TTL high 1.4 V below the supply), `_OC` only sinks, tristate outputs switch off. `$G_DPWR`/`$G_DGND`/`$G_CD4000_VDD`... become local 5 V / 0 V sources (`$` starts a comment in native mode), `$D_HI`/`$D_LO`/`$D_NC` constants. X cards that connect a callee's OPTIONAL: pins explicitly drop those nodes (the converted header has only the regular pins). RAM/ROM, PLDs (JEDEC), ADC/DAC U-devices stay E_MODEL. |
| LTspice digital-library symbol parameters (74HC_v, CD4000_v: `vcc1={vcc}`) | header defaults naming an undefined `vcc*`/`vdd*`/`speed*`/`tripdt*` get the symbol's default (5 / 1 / 1n); `{x}` inside an unbraced expression -> one braced expression (vendor typo `(vdd1}` closed) |
| Bordodynov 74HC / 74HCT / CD4000 supply (`74hc.lib`, `74hct.lib`, `74Hc_Don`, `cd4000.lib`, `CD4000_Don`, `CD4001_NEU`, `74HC_NV`, `pll.lib` ...) | those cells took the output swing (`E out VGND ctl 0 {vcc3}`) and the input scaling (`gain=1/{vcc3}`) from the `vcc` parameter (default 5) and never used the `VCC` pin, so a gate on 3.3 V swung 5 V and on 2 V never switched. In a subcircuit that has a `VCC` / `VDD` pin and a `vccN` / `vddN` header parameter, an `E` source gained by the parameter (or by a parameter that is 1 / the parameter) becomes a `B` source scaled by `V(VCC,VGND)`, and `*{gain}` becomes `/max(V(VCC,VGND),1)` (the forms the author left as comments in the files; `74HC_v` / `CD4000_v` already had them in the input / output cells). **The pin sets output levels and input thresholds; the `vcc1=` parameter now only scales the delays, rise times and output resistance** (numbers fixed when the netlist is read: `vcc1=3.3` for 3.3 V timing). A pin and a parameter that disagree never fight: the pin wins for levels. Subcircuits without a supply pin keep the parameter. Both this rule and the symbol-default rule are in `NGSPICE_REQUIRED_RULES`: the raw text stops on `Undefined parameter [vcc]`, so Simulate runs the converted text straight away |
| LTspice `C Q=f(x)`, `L flux=f(x)` | exact charge / flux networks: a B voltage source Q(V) on a 1 F capacitor whose current a CCCS feeds back (flux: a 1 H inductor), so DC, AC and transient are right (B-source `ddt()` has no AC part in ngspice) |
| LTspice `I n+ n- tbl=(v i ...)` | B-source current as a table of the voltage across it (also run converted from the start: the raw `table={...}` form of the UC3525A stops ngspice) |
| `idt(x[, ic])`, `sdt(x[, ic])`, PSpice `SDT(x)` | XSPICE `int` (output ic at DC) fed by a B-source; reset arguments stay E_MODEL |
| `delay(x, td)`, `absdelay(x, td)` with constant td | matched lossless line driven by an ideal source (exact delay, AC exp(−s·td)); variable delays stay E_MODEL |
| Monte-Carlo functions `mc(v, tol)`, `gauss(σ)`, `agauss(nom, ...)`, `gauss(nom, ...)`, `unif`, `aunif`, `flat` | nominal value (ngspice would draw random numbers) |
| `.model` metadata (`mfg`, `Vds`, `Ron`, `Qg`, `Iave`, `Vpk`, `type`, `DEV/LOT`) | `metadata removed` |
| parameters ngspice's device does not have | `unknown params removed` + W_CONVERT listing them (ngspice native mode rejects them) |
| `AKO:` | expanded |
| `LPNP` | `PNP` |
| MOS `LEVEL` | levels ngspice 47 lacks (probed: it has 1-6, 8-10, 14, 49, 54-58, 68, 73, 100-103) go to the same family in every dialect: 7 -> 8, 53 -> 49, 47 -> 8, 13 -> 4, 39 -> 5; HSPICE 57 -> 10 |
| PSpice RES/CAP/IND models | folded into the instance value; `R a b .78 RMODE` (value first) -> `R a b RMODE .78`; a model named like its element is renamed |
| `TC=a,b` (R, C, L), `TC a b`, RKM values, `OPTIONAL:` pins, `R ... inf` | `TC1/TC2`, numbers, default nets, 1e30 |
| `TEMP` | `temper` in behavioural expressions, R/C/L values and `.model` parameters (ngspice re-evaluates those per temperature); V/I sources `{TEMP}` become B-sources; `.param` / `.func` / X parameters use 27 |
| `pi`, `boltz`, `echarge`, `planck`, `kelvin` in parameter expressions | their values |
| `white()`, `rand()`, reset integrators, variable delays | E_MODEL |
| subcircuit with parameters (header or body `.param`) whose name has `-`, `.`, `/` | renamed to an identifier; a parameterless wrapper keeps the vendor name (ngspice 47: "unknown subckt" in every compat mode; ~1,650 Würth / EPCOS / SIOV entries) |
| LTspice undeclared instance parameters (`X1 1 2 3 Triodo MU=60` into `.subckt Triodo 1 2 3`) | added to the header with the first numeric value seen |
| parameters named like numparam functions (`var`, `exp`, `ln`, `min`, ...) | renamed `<name>_p` in declarations and expressions (`.model` keys untouched) |
| PSpice `$G_x` / `$N_x` nodes | `dlr_x` (ngspice reads `$` as a comment), `$G_` nets get `.global` |
| nested `{}` in values, values made of several groups, `.param` values with spaces, `.PARAM name value`, numbers with a trailing point | one brace group, `name=value`, number (behavioural lines keep their `{p}` groups) |
| `{{P}*{S}}` (one group holding two inner groups) | `{(P)*(S)}` (the pair-by-pair `{{`->`{(` rewrite gave `{(P}*{S)}`) |
| subcircuit header parameters | unbraced expressions (`wo=2*pi*fo`, `d=small`) get braces; `pi`, `temper` and the physical constants become numbers; RKM values (`rpl=2k5`) numbers; a value ending in `))` keeps its parentheses (`parse_params` trimmed them); a SIMetrix group `{A=1 B=2}` is several parameters; `params: N 10 Ae 31e-6` (name, value) pairs; `{LEN=???}` (Micro-Cap "must be given") defaults to 1 (`required parameter ??? (no default)->1`); `FS={FS}` naming itself: dropped when a global `.param FS` exists, else 1 |
| `.PARAM MAXICC = maxICC` (TI SN74AHC / HCS logic: the template placeholder is never filled) | `MAXICC=0` when no header or global parameter has the name (the supply-current term of the model drops out, the logic function stays) |
| SIMetrix `table[x1, y1, ...](arg)` | `table(arg, x1, y1, ...)` (then the clamped `pwl()`); parameter names inside a converter-written `pwl()` expression get braces (a bare name there fails ngspice's parse-tree check) |
| SIMetrix / Micro-Cap `FREQ` in a B-source | `hertz`; a ternary chain without its last else gets `: 0` (Coilcraft skin-effect inductors) |
| LTspice `K L1 L2 L3 k` | one K per pair of inductors |
| `rg a b (.6*1077/aw)` (parenthesised value, no braces) | `{(.6*1077/aw)}` |
| `.func f(x) (expr}` | `.func f(x) {expr}` (Panjit TVS typo) |
| `.model` card with `lmin lmax wmin wmax` before `level=54` (SkyWater RF cells) | `level` and `version` first (ngspice reads the card in order; before that the card is level 1 and no bin matches) |
| BSIM MOSFET card of LEVEL 7, 8, 47 or 53 (`moslevel.rs`, also in the raw deck) | LEVEL=49 for BSIM3v3, 14 for BSIM4, by the card's VERSION, then its parameters, then the dialect (in ngspice's PSpice mode LEVEL=8 is BSIM4, and the parameters before LEVEL=7 or 8 are lost) |
| `.Model Diff d_dt` | `out_lower_limit=-1e30 out_upper_limit=1e30 limit_range=1e-6` added (no default in ngspice) |
| `T A1 A2 B1 B2 RG6/U len=1` on a `TRN(R L G C)` model | floating TXL line: VCVS / CCCS pairs lift both ports off ground, `.model ... txl(R L G C length)`. Without G an LTRA line, which also passes AC |
| LTspice `I ... load`, `R ... T=x` | flag removed, `tc1=x` |
| SkyWater leaf geometry pre-scale (x1e-6 / x1e-12) | applied only to micron numbers: `l={((l)>1e-3)?((l)*1e-6):(l)}` (the RF cells pass SI values, `l = 0.15u`) |
| gf180mcu / IHP SG13 global parameters (`fnoicor`, `sw_stat_global`, `nfet_03v3_tox`) | resolved from the `design.ngspice` next to the cell file, like the sky130 ones (`.ngspice` files are scanned by the resolver) |
| numeric `.model` names (`40236`) | `m_<name>` (`Converted::model_renames`; the benches instantiate the new name) |
| positional diode area (`D1 a k DN 1000`), signed / exponent BJT area (`+1.60e+02`) | `area=` / plain number (ngspice 47 diodes take an optional thermal node) |
| 3-terminal MOSFET on an NMOS/PMOS card, HSPICE `nrg`/`nrb`, duplicate element names, `.backanno`, unresolved `.lib`, `.IC V(n )`, empty `.model` key (`LEVEL= TNOM=27`), `A` element on a VSWITCH model, `PSW2{k=v}` glued to the name | bulk = source, dropped, `_dupN`, removed, removed, `V(n)`, dropped, switch, split |

## Status (`ui/public/catalog/model-status/<kind>[-n].json`)

`{ kind, generated, counts, models: { <catalog id>: record } }`. `index.json` lists the files per kind.

| `s` | Meaning |
|---|---|
| `works` | The extracted vendor definition runs unmodified in ngspice (`ngbehavior=ltpsa`) on the class benches. |
| `converted` | The raw text fails, and the converter's ngspice-native deck runs. `rules` lists what was rewritten (rules marked "approximate" are not SPICE-identical). |
| `encrypted` | PSpice `$CDNENCSTART`, LTspice encrypted file, or HSPICE `.protect`. `at` gives the place. Never decrypted. |
| `broken` | Neither runs. `reason` (ngspice's own text, deduplicated), `at` = `file:line` and `construct` = the offending card. Timeouts and ngspice crashes are named as such. |

Other fields: `m` = measurements, `xcheck` = largest relative difference between the raw and converted runs when both ran, `engine` = live-engine deviation on the same benches (direct-mapped models), `class`, `fit_err`, `ms`.

Benches (all in `bench.rs` / `ic.rs`):

| Class | Benches | Measurements |
|---|---|---|
| diode (D, 2-pin diode subckts) | forward: 0–5 V through 1 Ω; reverse: 0 to −(1.3·BV+5) V (or −100 V) through 100 Ω | `vf_1m`, `vf_10m`, `vf_100m`, `vf_1`, `ir_5v`, `vbr_1m`, `vr_1m` (below 1 V reverse) |
| BJT | Gummel (Vce = 2 V, Vbe 0.2–1 V); output (Ib = 100 µA, Vce 0–10 V) | `vbe_1m`, `hfe_1m`, `hfe_10m`, `ic_ib100u_5v`, `vaf_est` |
| MOSFET `.model` (level x, VDMOS) | transfer (Vds = 5 V, or 10 V for VDMOS); output (Vgs = 5 V or 10 V; VDMOS cards with `ksubthres` are driven below ngspice's exp() overflow, see below) | `vth_10u` / `vth_250u`, `id_max_vgs`, `rds_on` (at Vds = 0.1 V) |
| MOSFET subckt (power macros) | transfer: drain fed from 10 V through 10 Ω, Vgs 0–10 V; output: Vgs = 10 V, Vds 0–2 V; both polarities tried; thermal boundary pins (`Tcase`, `Tsolder_joint`, `Tamb`, ...) at 25 V = 25 °C, `Tj` on 1 MΩ | same |
| JFET | transfer (Vds = 10 V, Vgs −10–0 V); output (Vgs = 0) | `idss`, `vgs_off` (1 % of Idss) |
| op-amp | unity buffer DC sweep (rails + 0.5 V, 10 kΩ load), open loop (1 GH feedback, 1 kF to ground: DC closed, AC open), open-loop Zout, step (length from GBW and slew); supplies ±5, ±15, ±2.5 V, single 0–5 V, ±0.9 V, ±40 V, input at mid-supply | `vos`, `iq`, `vout_max/min` (from mid-supply), `headroom`, `a0_db`, `gbw`, `pm`, `zout`, `slew`, `vs`, `single_supply` |
| comparator | supplies 5 V, ±5 V, 12 V, 3.3 V, 1.8 V; In− at mid-supply (0 V split), 10 kΩ pull-up to V+ (open-drain outputs): threshold sweep ±0.5 V and a ±0.1 V step | `vth`, `vol`, `voh`, `iq`, `tpd`, `vp`, `vn` |
| regulator | line (0 to ±15 V, 500 Ω, LM317 240/720 Ω divider on an ADJ / FB pin); load (0–100 mA at Vout + 3 V); pins by name: EN / CE / SHDN to the input, active-low enables (`ON/OFF`-bar, `INH`, `EN_N`) to ground, `SENSE` to the output, power-good / flag pulled up 100 kΩ, SS / NR / BYP floating (1 GΩ), numbered copies (`VIN_0`, `GND2`) share the role | `vout`, `vdo`, `line_reg`, `iq`, `rout`, `vnom`, `negative` |
| reference | shunt (2.2 kΩ from a 0–15 V sweep, ref to cathode) or series (input sweep, 10 kΩ load); series parts named by 8-pin package pins use 2 = VIN, 4 = GND, 6 = VOUT (pin 3 SLEEP / TEMP floating or tied to VIN) | `vref`, `rout` / `line_reg` |
| logic (`dbench.rs`) | supplies tied by pin name (VCC/VDD/DPWR 5 V, GND/VSS/VEE/DGND 0 V); outputs = pins driven by the U / A devices (`digital::output_pins`), else pins that resist a 100 kΩ pull-down or pull-up in two `.op` runs, else by name; transient with the inputs driven through 1 kΩ by a binary count (input i toggles every 2^(i mod 6) µs, 64 states), outputs pulled up by 10 kΩ. Broken when the transient fails, the outputs sit between 1.5 and 2.4 V in more than half the samples, or a gate named by its part number (74x00/02/04/08/10/11/20/21/27/32/86..., CD4001/11/69/70/71/81...) misses its truth table | `n_in`, `n_out`, `levels_ok`, `toggles`, `tpd` (median, s), `tt` (truth table met), `edge` (flip-flops: share of output changes on a rising clock edge) |
| timer (`dbench.rs`) | 555 astable when the pins are named (RA 1 kΩ, RB 10 kΩ, 10 nF, RESET at VCC, CV 10 nF, 5 V, OUT 10 kΩ), `.tran 3m uic`; broken when OUT does not oscillate or f is off by more than 2x of 6.86 kHz; other timers: generic | `f`, `f_expected`, `duty` |
| other subckt | every pin to ground through 1 MΩ, `.op` | – |

Pin roles come from explicit designations in the comments above or right inside the `.subckt` (`* 5 --> - SUPPLY (VEE)`, Maxim `* 1 = IN+`), then the vendor comment ladder above the `.subckt` (`* non-inverting input / | inverting input / ...`), then from pin names, then from the conventional orders (Boyle `+in −in V+ V− out`, the same order with the inputs swapped, ...). For op-amps, comparators and regulators the first order and supply that behave win, so the bench also checks the pin order; a convergence failure of one order does not end the search (only a netlist error does, it does not depend on the pins). Unknown pins get 1 MΩ to ground.

### Sanity: a pass needs device behaviour

Running is not enough. An entry that runs in ngspice but does not behave like its class in any pin order and supply is `broken` with a reason that starts with `Runs (works|converted), but ...`:

| class | must show |
|---|---|
| MOSFET subckt | off at Vgs = 0 (< 1 % of the maximum), at least 1 mA at a 10 V gate drive, no unphysical current (> 100 kA), Id not falling by more than 5 % while the gate drive rises, Vth(250 µA) 0.05–12 V |
| BJT subckt | current gain above 1.5 (Gummel hFE, or Ic/Ib on the 100 µA output bench for pre-biased and Darlington parts that never reach 1 mA in the Gummel sweep) |
| JFET subckt | Idss 0.1 µA–1 kA |
| diode subckt | a forward drop of 0.05–5 V at 1–10 mA, or a reverse breakdown (numbered 2-pin macros are tried in both orientations) |
| op-amp | unity follower: Vout within 0.2 V of Vin at mid-supply and ±0.5 V (±0.25 V below 3 V supply), gain 0.9–1.1 |
| comparator | high output above 80 % of V+, swing above 60 % of V+, threshold within 100 mV of the reference |
| regulator | Vout 0.5–14 V, line regulation < 5 %/V, and within 10 % of the voltage in a fixed part's name (`LP5907_3P8` 3.8 V, `LT1963-1.5`, `LP2985-33` 3.3 V); switching regulators and controllers (SW / LX / BOOT / COMP pins) cannot regulate in a DC bench without their inductor and are named as such |
| reference | 0.5–12 V and holding it: shunt dynamic resistance < 100 Ω, series line regulation < 5 %/V |

**Pin and drive search before a verdict.** A bench only calls a part "not of this kind" after it has looked for the kind's behaviour where a vendor could have put it:

- *Op-amp / comparator pins* (`ic::role_search`): when the named and conventional pin orders do not buffer / switch at ±5 V, the pins are found electrically. Pins whose names say a role keep it (`VCC`, `-INA` / `+INA` / `OUTA`, `vout1` / `vout2`, `InPos` / `InNeg` / `GndPin`; `NC`, `NULL`, `MUTE` never take a core role; `vin11` / `vin12` are inputs of unknown polarity). The supply pair comes from the quiescent current of every pin pair (most plausible about 1 mA first), then every (output, inverting input, non-inverting input) assignment of the remaining pins runs through a three-point follower sweep (op-amp: ±5 V split, then 0-5 V; and an open-loop AC point that needs gain above 10, because a follower ties the inverting input and the output together and cannot tell them apart) or the threshold sweep (comparator). Pass 1 uses fast ngspice options (reltol 1e-3, itl 100/50) on the whole space, pass 2 the default options on the three best supply pairs; 60 s per model. A found order goes through the normal full benches at every supply. The reason of a failed part says how many probes ran and whether the search was stopped by the time limit; only a finished search is a verdict.
- *Swing sweep that does not converge past the rails*: the first guess (and a found order) is retried with a sweep that stays 0.3 V inside the rails, then ±1.5 V around mid-supply; the output-swing numbers (`vout_max/min`, `headroom`) are then dropped and `swing_narrow` is recorded.
- *MOSFET / BJT subcircuits* (`validate_discrete_subckt_inner`): polarity, then 20 V gate drive (SiC), the voltage a PDK cell is rated for (`bench::rated_drive`: `sky130_fd_pr__nfet_01v8` 1.8 V, `..._g5v0d10v5` gate 5 V / drain 10.5 V), depletion mode (Vgs -6..+4 V, threshold below zero allowed), then the first three pins in any order (Diotec `Q E B C` in a subcircuit with pins `E B C` is a transistor with its collector and emitter swapped). Names resolve `D1`/`D2` (first drain), `In`/`Out`/`Gnd` (bias-resistor transistors: base / collector / emitter). The reason of a part that passes through a variant names the variant (`Passes with 20 V gate drive`, `pins reordered`); one that fails lists the number of variants run.
- *References*: three-pin parts try all twelve role orders; `V+`/`V-` shunt pins, `EN`, `VREF` are recognised.

An op-amp, comparator, regulator or reference subcircuit whose pins give no roles for its bench (only an operating point could run, mostly building blocks filed under an IC kind) is broken the same way. `.model` cards (ngspice's own device equations) are not sanity-checked: a card with IC-scale W/L defaults is a valid card.

### Kind rules and `other`

The kind is a placement promise, so `index.py` (`classify_subckt` + `refine_kind`) lets the pins overrule a name or a transistor inside: a subcircuit with IC pins (`VDD`, `VOUT`, `GND`, `EN`, `VIN`, `GATEH`, ...) is no MOSFET (Rohm BD45xx1 / BU48xx voltage detectors, gate drivers, half-bridge power stages; `C G E` is an IGBT), an op-amp / comparator candidate with switching-converter pins (`SW`, `LX`, `BOOT`, `ISEN`, ...) is a regulator, with supervisor pins (`RESET_N`, `MR_N`, `WDI`) or clock pins is `other`, a fully differential amplifier (`OUT+` / `OUT-`) is `other`. Name patterns: TI `TLV70212` / `TLV74128P` LDOs (five digits) are regulators and only the four-digit `TLV7011` / `TLV3201` are comparators; `MCP6H01` / `MCP6V06` are op-amps; `LTC665x` references; `TLC55x` timers; `pfet` names are P-channel. `tools/model-index/test_kinds.py` has a case per fix.

Zeners, TVS, capacitor models and Infineon MOSFETs (catalog clean-up 2026-11-11): a zener subcircuit holds only plain `D` models, a tantalum RC ladder holds a leakage diode, and Infineon OptiMOS / CoolMOS / CoolSiC models call their level model with an X card, so contents alone filed them as diodes and `other`. `index.py` now files a two-pin subcircuit of plain diodes as `zener` when its name is a zener or TVS family (`ZENER_TVS_NAME`) or the comment block above it names a zener (`*SYM=HZEN`, `*SRC=...;Zener...`, zener / TVS), a two-pin subcircuit with three or more C elements, at most one diode and nothing active as `other` (`capacitor_body`), and a subcircuit whose pins are one MOSFET's (`drain gate source` or `d g s`, plus only Kelvin source, sense, bulk and thermal pins: `mosfet_pins`) as `nmos` / `pmos` (polarity from the transistor model it uses, else `mos_polarity_by_name`: CoolMOS / CoolSiC `<V>R<mOhm>` names are N-channel, Infineon `...SP` / `...P` small-signal parts P-channel, sky130 `nfet` / `pfet`). `tools/model-index/rekind_rules.py` applied the same rules to the catalog in place (overrides with `why` starting `rule:` in `kind-overrides.json`, live-view equivalents moved with them), then `bspice models reshard`, `validate --ids` and `rekind_rules.py --settle` (a move whose new bench says broken while the old one did not goes back). `tools/model-index/test_rekind_rules.py` tests it. The library splits the zener kind into Diodes > Zener, Protection > TVS and Protection > ESD by family (`ui/src/panels/library/kindsplit.ts`).

What no rule catches is decided by the benches: an entry that runs but whose kind's bench finished its search (above) without finding that kind's behaviour is something else (current-sense and instrumentation amplifiers, fixed-gain buffers, analog switches, detectors). `tools/model-index/rekind.py` (rebuild step `rekind`, after `validate`) files those under `other` in `tools/model-index/kind-overrides.json` (applied by `index.py`, so the next index run files them there from the start) and `rebuild.py` validates them again with the `other` bench (every pin to ground through 1 MΩ, `.op`). They stay only if they run there; nothing is passed under the old kind. Only finished verdicts move: a search that hit the time limit, a bench without a search, regulators (a switching regulator is a bench question) and encrypted entries are never moved. `tools/model-index/test_rekind.py` tests it.

### Convergence retries and hangs

Every bench runs on a ladder (`bench::relaxed`, `Worker::run_bench`); a convergence failure (not a netlist error, not a timeout) moves to the next level, and the level that made the entry pass is stored in the status record as `relax`:

| level | change |
|---|---|
| L0 | the bench as written (reltol 1e-4 for subcircuits, 1e-6 for discretes, itl1 500, itl2 200) |
| L1 | `method=gear`, gmin 1e-10, rshunt 1e12, reltol ≥ 1e-3, abstol 1e-10, vntol 1e-5, itl1 1000, itl2 500, itl4 50 |
| L2 | as L1 with gmin 1e-9 and rshunt 1e9; DC sweeps run from the other end (the plot is turned back), transients with a 10x smaller step |
| L4 | DC sweeps split at the swept source's own DC value (mid-supply, snapped to the sweep grid): the first half steps from the sweep's start to the split point, the second from the split point to the far end, with the L1 options. The second half's cold start must agree with the warm split point; both halves run cold from the split point only when the sweep's start itself cannot run |
| L3 | after a hang: as L1 with reltol 3e-3, 4x coarser DC sweep / 5x coarser time step, 1.5x the timeout |

Op-amp / comparator / regulator pin searches give the first guess the whole ladder and every other order and supply L0 + L1. A hung ngspice (the worker's per-bench timeout, 12 s for discretes, 20 s for subcircuits, 30 s for discrete subcircuits; or the pool's 150 s per job) kills the worker; the pool then reruns the job once in a fresh worker starting at L3 (`Job::relax`). A relaxed or split run cannot decide the exact-class tolerance: L3 sweeps 4x coarser and the L1 to L3 options run at reltol 1e-3 or 3e-3. The engine comparison therefore runs on the grid the ngspice plot was actually solved on (never by index against the level-0 bench), and the automatic run below gives a part whose relaxed or split params verdict misses its limit one clean run at L0 whose verdict counts.

### ngspice-intolerant vendor values (`repair.rs`)

Applied to the converter's ngspice-native deck (one-line hook at the end of `convert::convert`; the rules appear in `rules`):

| construct | repair |
|---|---|
| diode `BV=0` (Micro-Cap / PSpice "no breakdown") | dropped; ngspice took it literally and its breakdown-current fit never finished (Skyworks SMV varactors) |
| MOS `NSUB=0` ("not given") | dropped; ngspice stopped with "Nsub < Ni" |
| diode `N` below 0.05 (Maxim ideal clamps `D(n=0.1M)` = 1e-4) | raised to 0.05 (1.3 mV per e-fold, still an ideal clamp at bench currents); ngspice's junction limiting could not follow the knee and every operating point failed |
| division by a parameter that is exactly 0 (Infineon CoolMOS charge models: `cdsa3={0p*act}`, `... /cdsC3_0`) | divisor `(P+1e-30)`: PSpice's ABM division is finite, ngspice's NaN failed every operating point |
| RKM number in a `.model` card (`Lambda=1m2`, `Is=6f32`, `Cgs=71p2`: J2SK389BL) | LTspice reads 1.2m / 6.32f / 71.2p; ngspice and PSpice read the text as 1m / 6f / 71p. LTspice and generic files (no dialect evidence: KiCad / community collections, mostly LTspice-made) are written out as decimal numbers (rule `RKM number in a .model card (LTspice 1m2 = 1.2m)`, one of `NGSPICE_REQUIRED_RULES`: the raw text runs but means another value, so validation and the accurate path use the converted text and the entry is `converted`); PSpice and HSPICE files stay as written and the live view reads the number as ngspice does (`convert::model_number_text`). A stray suffix (`VTO=-5.00-5`, 2N3993 / 2N3994 / JN3993 family) is not RKM: both ngspice and the converter read the leading number (-5.00) instead of the expression -10 |

ngspice limitation found on the way: the VDMOS subthreshold model overflows exp() when (Vgs − Vto) / `ksubthres` passes about 709 and then never finishes (AOS cards with ksubthres = 0.01 hang at Vgs = 10 V, run at 9 V). The converter raises a VDMOS `ksubthres` below 0.04 to 0.04 (rule `VDMOS ksubthres raised (ngspice exp() overflow)`, `convert::VDMOS_KSUBTHRES_MIN`): the exp() argument then stays below 709 up to Vgs − Vto = 28 V, the current above threshold is unchanged and the knee at threshold is rounded over about 0.1 V. 27 of AOS's 79 VDMOS cards in LTspice's standard.mos (88 catalog entries with their mirrors) give 0.01, 0.001, 0.0001 or 0; 20 of them failed in ngspice at a 10 V gate (AO4614B_N and AOD4185 at any Vgs above Vto + 0.07 V) and all 27 run converted, with Rds(on) at their datasheet labels. The live engine gets the same value (`map.rs`), and the benches drive a card up to Vto + 690·ksubthres of the value the converter writes.

## Live-view parameters (`ui/public/catalog/model-params/<kind>[-n].json`)

Sharded like `model-status` once a kind passes 7.5 MB (`npn-1.json`, `npn-2.json`, ...; each shard has `part` / `parts`). `{ kind, generated, classes, part, parts, models: { <catalog id>: { type, variant?, params, class, note?, dev?, pinmap?, fit_err? } } }`. The values are numeric parameters only, never model text.

| `class` | Meaning |
|---|---|
| `exact` | Direct map onto an exact-class device. Every parameter that changes the result is implemented with ngspice's equations. Diode, BJT, MOS level 1-3 and VDMOS cards pass through whole under their canonical ngspice names (aliases folded, last assignment wins; TNOM in °C, no pre-scaling: the engine does the ngspice temperature update itself). PSpice model-card L/W become the instance `l`/`w`; MOS `m`, RG/RB/RDS/N are never passed (not level 1-3 parameters). Keys ngspice does not know are listed in `note` and ignored, as ngspice ignores them. `dev` is the measured engine deviation on the benches: `pass` means within the verification tolerances (V: 1 µV or 1e-6 relative, I: 1 nA or 1e-6 relative), compared with ngspice at reltol 1e-6, or 1e-10 when the first comparison is off by tolerance-sized amounts. |
| `approx` | Mapped (the note lists what the live device lacks: diode LEVEL 3 geometry, RSW, VP, RTH0, PSpice IBVL/NBVL; BJT PTF, Kull quasi-saturation RCO/VO/GAMMA/QCO, RTH0; VDMOS self-heating RTHJC/CTHJ, body-diode VP; JFET RD/RS/ISR/caps; a fitted `.model` card keeps that list after `Direct map:`) or fitted (subcircuits: `pinmap[k]` = subckt pin for our pin k, `fit_err` = relative error per measurement of our engine against ngspice on the same benches). |
| `accurate-only` | Not representable live (MOSFET levels other than 1 to 3 and BSIM3v3, BJT LEVEL ≠ 1, LTspice ideal diode, expression-valued parameters); Simulate runs it in ngspice. |

Fits use `bs-parts quick_model` (the same code as the Quick tab): op-amp (gbw, slew, avol, vos, rail headroom, iq, rout), comparator (tpd), diode (vf at 10/100 mA, vbr), MOSFET (vth at 250 µA, Rds(on) at Vgs = 10 V), BJT (hFE, Vbe at 1 mA, Early voltage), JFET (Idss, Vgs(off)). Regulators and references set `reg` / `vref` params directly.

The UI applies these records (`ui/src/panels/library/fits.ts`): placing a catalog model from the library or the command palette, and Assign model, merge `params` (and `pinmap`; the record's `type` / `variant` when placing) into the part next to `model`, `lib`, `libSource` and `modelId`, so the live view runs the vendor model's behaviour rather than the generic defaults. Values from a `.bspart` win over the record; `accurate-only` records add nothing. The fit file of a kind loads lazily (prefetched when the library lists that kind; placement waits for it otherwise). The agent's `add_part` with `p.modelId` gets the same values (given values win), and the KiCad / EasyEDA import gives typed parts that name a project model (`p.model` + `p.lib`) the record of the best-ranked catalog model of that name for the live view (an `I_MODEL_FIT` note in the import report; Simulate keeps using the project's file).

## Key figures (`ui/public/catalog/model-figures/<kind>.json`, `ui/src/panels/library/key-figures.json`)

The Inspector, the model dialog, the library card and `bspice models info` / the `model_info` tool show the figures that matter for a model's kind (op-amp GBW and slew rate, MOSFET Rds(on), regulator dropout...), each marked `bench`, `measured`, `fit`, `card` or `datasheet`. Parts of it:

| File | What |
|---|---|
| `ui/src/panels/library/key-figures.json` | the table: per kind, the rows (label, unit, scale, bench key `m`, model parameter `p`, calculation `calc`, datasheet key `ds`, test condition) and what the bench does not measure. Read by `keyfigures.ts` (UI) and `crates/bs-models/src/info.rs` (CLI, MCP). `ui/tests/keyfigures.test.mjs` writes golden lines from the TypeScript reader, `info::tests` checks the Rust reader writes the same ones |
| `ui/public/catalog/model-figures/<kind>.json` | `{kind, total, models: {id: {bench results}}}`, written by `python tools/model-index/figures.py` from `model-status` (the `m` of each record, 6 digits, `_sim` when the simulator was PSpice). 0.02 to 1.5 MB per kind, where the status shards are up to 70 MB. Generated with the catalog and not committed. Without it the section shows what it can (datasheet rows) and says there is no stored result |
| `ui/src/panels/library/datasheet-figures.json`, `tools/model-index/datasheet-figures.json` | the maker's figures for about 350 well-known parts, built by `python tools/model-index/datasheet_figures.py` from the audit tables (op-amp GBW and slew, MOSFET Vth and Rds(on), JFET Idss and Vgs(off), comparator output type) and a hand table. `read`: `fetched` (read from the maker PDF), `audit` (re-read in the model audit), `remembered` (typical value from memory of the datasheet, not re-read) |

What the stored figures mean (they are the bench results of `bspice models validate`):

| Kind | Figures and how they are measured |
|---|---|
| op-amp | supply +-5 V (or the first supply that works), 10 kOhm load. GBW and phase margin at the open-loop gain crossing 0 dB, slew from a unity-gain step (20 % to 80 %), Vos in the follower at mid-supply, Iq at mid-supply minus the load current, swing to each rail from a DC sweep (`vout_max` / `vout_min` relative to mid-supply), Zout open loop at 100 Hz. `input_bias` is the input level the follower was held at when it does not work at mid-supply, not a current |
| comparator | 5 V, reference at 2.5 V, 10 kOhm pull-up. Threshold from a DC sweep, delay from a 100 mV step |
| regulator | input swept, 500 Ohm load: `vout` (median of the top tenth of the sweep), `vdo` (input minus output where the output is 98 % of nominal, at Vout/500), `iq` (input current minus Vout/500 at Vout + 3 V), `line_reg` (V/V at the top of the sweep), `rout` (0 to 100 mA). Adjustable parts use a 240 Ohm / 720 Ohm divider: its 5 mA is in `iq`, so the section leaves `iq` out for them |
| reference | shunt: 2.2 kOhm from a swept supply, `rout` over the top third; series: 10 kOhm load, `line_reg`, `vin_min` |
| MOSFET | `vth_250u` (Id = 250 uA, VDMOS cards and subcircuits) or `vth_10u`, `rds_on` at Vgs = 10 V, Vds = 0.1 V (the drive of the rated-voltage cells differs) |
| BJT | hFE at Ic = 1 mA, 10 mA, 1 A (Vce = 2 V), Vbe at 1 mA, `vaf_est` from Ic at Vce = 5 V and 10 V with Ib = 100 uA, `vce_sat_1a` for power transistors |
| diode, Zener, Schottky, LED | Vf at 1 mA, 10 mA, 100 mA, 1 A, `ir_5v`, `vbr_1m` (reverse voltage at 1 mA, `vr_1m` when it is below 1 V). A Zener below 5.5 V has no leakage row: the current at 5 V is its breakdown current |
| JFET | `idss` at Vgs = 0, Vds = 10 V; `vgs_off` where Id is 1 % of Idss |
| timer, logic | astable frequency and duty; delay, output levels, truth table |

Share of the catalog with stored figures (2026-11-08): op-amp 98.1 % (6 238 of 6 357), comparator 97.3 %, reference 97.4 %, N-MOSFET 99.3 %, P-MOSFET 98.8 %, NPN 99.8 %, PNP 99.7 %, JFET 99.2 %, Zener 94.1 %, LED 95.6 %, Schottky 88.6 %, diode 80.9 %, logic 36.5 %, regulator 30.2 %, timer 13.2 %. The `other` kind (about 97 000 passives and unclassified models) has none. The regulators, timers and gates without a result are mostly switching regulators, controllers and gate-level blocks: the bench has nothing to read on them, so measuring them on demand finds nothing either.

`bspice models info <id|part number> [--kind K] [--lines]` prints the figures from the catalog. `bspice models measure <id> [--timeout 60] [--cache DIR]` runs the bench on one model in a worker process (the same code as `validate`; about 0.1 s for a MOSFET, 1.5 s for an op-amp) and keeps the result in `--cache`. The desktop app's `model_measure` command is that, with the cache in the app's data folder.

## Live-view equivalents of vendor subcircuits (`ui/public/catalog/model-equiv/<kind>[-n].json`)

The four UC3843 vendor-chip examples run live on stand-ins fitted to the vendor model: the `uc384x` engine part (UVLO, VREF, the error amplifier, the RT/CT oscillator, the reset-dominant PWM latch, current sense and output stage, with the vendor model's numbers), TL431_G as a `vref` shunt and SFH615A_4 as an `opto`. The live suite (LV-VS1) holds them to Simulate of the vendor models: boost output within 0.05 %, SEPIC within 0.01 %, the switching frequency within 1.4 %. A TI averaged model has no stand-in, and its `E_MODEL` says the live view has none.

A vendor `.subckt` with no model-params fit used to be a generic IC box whose pins the live view left open. The engine's `subckt` part can run **one engine part in its place**: `p.equiv = {type, variant?, p, pins?}` (`pins[k]` = the subcircuit pin that feeds pin k of the engine part; `crates/bs-engine/src/devices/subckt.rs`, `equiv_part`). `bspice models equiv` fits that part for every **two-terminal** subcircuit that runs in ngspice and has no fit (about 74 000 entries: Murata / TDK / Wurth / Kemet / Vishay / Coilcraft capacitors, inductors, ferrite beads, varistors, plus diode macros), `crates/bs-models/src/equiv.rs`:

| Family | Measurement | Engine part | Error |
|---|---|---|---|
| capacitor | 1 A AC sweep, 10 Hz to 3 GHz, 10 points per decade: Z(f) | `cap` `c`, `esr`, `esl` (series R-L-C) | RMS of \|ln(Zmodel / Zvendor)\| (complex log ratio: magnitude and phase together) over 100 Hz to twice the self-resonance |
| inductor, ferrite bead | the same | `ind` `l`, `dcr`, `cp`, `rp`: Z = (DCR + sL) \|\| 1/(s Cp) \|\| Rp (a bead is this with a lossy Rp) | the same, 100 Hz to twice the first reactance zero |
| resistor-like (links, thermistors at 25 °C) | the same | `res` `r` | the same, 100 Hz to 1 MHz |
| varistor, bidirectional TVS | the same I-V sweep when both branches pass 1 mA at alike voltages (at least 1.5 V), plus the zero-bias capacitance | `mov` `v1ma`, `alpha` (2 to 100), `c` | worst relative voltage error at 0.1 / 0.3 / 1 / 3 / 10 / 30 / 50 mA (a steep part is judged by where it clamps) |
| diode-like (diode macros, Zener, TVS, Schottky, LED) | DC sweep of both branches, 0 to 6 V / 60 V / 600 V / 1500 V in segments until 50 mA flows, plus the zero-bias capacitance at 1 MHz | `diode` `is`, `n`, `rs`, `bv`, `cj0`, anode on the pin that conducts (`pins: [1, 0]` when it is the second) | worst relative current error between 1 mA and 100 mA |

A DC probe at +-1 V sorts the part first (through 1 mOhm when an ideal inductor or link makes the plain probe singular): current proportional to voltage goes to the AC fit; below 1 uA a look to +-1500 V follows (a model that hangs there, the Siemens SIOV varistors, has no equivalent), and a part that only leaks in proportion to the voltage is a capacitor; anything else goes to the I-V fit, except a part whose low-frequency capacitance is 20 nF or more, which stays a capacitor (polarised tantalum / niobium-oxide models conduct one way at 1 V; their leakage is not modelled). Each AC family is fitted by Levenberg-Marquardt on the complex log ratio from several starting points built from the data (C from the capacitive low end, ESL from the self-resonance, L and DCR from the inductive low end, Cp from the impedance peak), then simplified (ESR / ESL, Rp / Cp / DCR that change the error by less than 3 % are dropped) and refitted without them. The simplest part that is nearly as good wins (`res` over `cap` / `ind` within 0.02; a capacitive low end prefers `cap`, an inductive one `ind`). A fit is **kept** at RMS error up to 0.30 and worst point up to 1.5 (impedance), 0.40 current error (diode) or 0.15 voltage error (`mov`); beyond that, and for sources, tubes, models that do not converge or hang in ngspice and anything that does not run there, the entry has no equivalent and stays a box with open pins. The raw vendor text runs first (`ngbehavior=ltpsa`), the converted deck when that fails.

Result of the first full run (2026-11-01, 73 845 two-terminal subcircuits that run and had no fit): 70 749 equivalents (95.8 %): 46 656 `cap`, 19 579 `ind`, 2 461 `res`, 1 333 `mov`, 720 `diode`; median error 0.8 % (`cap`), 0 % (`ind`: most vendor inductor models are exactly the fitted network), 1.5 % (`res`), 2.4 % (`mov`), 0.3 % (`diode`). Details and what is left: `project notes`.

Record: `{equiv: {type, p, pins?}, err, max, band, how}`; `how` is the short sentence the live view shows ("capacitor 100 nF, ESR 30 mOhm, ESL 500 pH, impedance fit within 3 % (100 Hz to 6 MHz)"), at most 240 characters. A datasheet-built record also carries `detail`: the full text (rows, limits, residuals, pin maps), which the live view does not show; `HowText` in `equiv_multi.rs` builds the short `how` from source, key figures, assumed figures and what is not modelled. Files are sharded like model-params, `index.json` lists the kinds, `_rejected.json` (id, reason class and sentence, best error) and `_stats.json` (counts and error percentiles per family, rejection classes, mean time) stay next to them. The run is resumable (`--out` keeps the results; `--force` redoes them).

`cap` gained `esl`, `ind` gained `cp` and `rp` for this (`devices/passive.rs`; the ngspice export writes the extra elements). The UI (`panels/library/equivs.ts`) attaches the record as `p.equiv` (`approx: true`, `err`, `how` added) when a model is placed or assigned (`ModelDialog.tsx` `placementOf`) and, for a circuit opened or a part an agent adds with a `modelId` and no `equiv`, in the background without an undo step (`watchEquivs.ts`). The engine reports it as `W_LIVE_GENERIC` ("... runs in the live view as an approximation: <how>. Simulate runs the vendor model."). **Simulate ignores `equiv`**: the accurate path keys on `p.model` / `p.lib` / `p.modelId` and instantiates the vendor subcircuit.

### Multi-pin parts (`bspice models equiv --family multi`, `crates/bs-models/src/equiv_multi.rs`)

The same record format covers subcircuits of three or more pins that the engine's pin-name families (`auto_equiv`: gate drivers, optocouplers, thyristors, fixed regulators, TI current-sense amplifiers) do not already map. The families below are tried in this order, each falling back to the N-port:

| Family | Recognised by | Measurement | Engine part | Error |
|---|---|---|---|---|
| vendor network (`network.rs`) | a subcircuit that is a network of diodes, resistors (also on a TC-only `R` model), capacitors, inductors, DC voltage and current sources, current-controlled sources (`F` / `H`, linear or `POLY(1)`, the sensed source becoming their sense branch) and voltage-controlled sources whose output is a polynomial of one control voltage (`E` / `G` linear, `POLY(1)`, a `value=` expression such as Nexperia's leakage `G`, a `B` source `I=` / `V=`), nested `X` cards expanded, the circuit ground inside the model allowed: dual diodes (BAT54C / S / A), bridges, ESD / TVS steering arrays, diode arrays, zener pairs, with series R / package L / C | none to fit: the vendor's elements are translated one for one (each `D` on its own `.model` card through `map_model`, the mapping the two-pin `.model D` parts use, with the instance area, perimeter, multiplier and temperature, and PSpice's `T_ABS` / `T_MEASURED` on the card as the instance temperature / TNOM); the translated network is then run beside the vendor model in ngspice: the DC I-V of every connected pin pair (at most 60) from -vmax to +vmax through 10 ohm (vmax = 1.2 x the sum of the breakdown voltages + 3 V, 5 to 1500 V, plus +-3 V in 10 mV steps) with the other pins open (1 GOhm, the live engine's open pin; on a mismatch once more with 1 MOhm, as a node held only by junctions of IS 1e-20 A floats on 1 GOhm and ngspice's two copies stop 1e-7 A apart), and the zero-bias AC current from 1 kHz to 100 MHz | `{type: "multi", nodes: k, units: [{type: diode / res / cap / ind / vdc / vccs / vcvs, p, pins}, ...]}`: a unit pin `n + j` of an `n`-pin box is internal node j of the package (series resistors, package inductance), `n + k` the circuit ground | worst DC current deviation (floor 1 nA + 1e-6 of the largest current) within 1 %, AC within 2 %, else the part goes on to the other families; `err` / `max` are the DC / AC deviation. Since V4 (28 Nov) also: any other `B` / `E` / `G` `VALUE` expression, `TABLE` (PSpice's held ends), `POLY(n)` of several voltages or currents, `I(G1)` of a current source (its own expression), `.func` of the deck and the subcircuits (written out), constant `{}` groups, become a `bsrc` (bs-engine's behavioural source: ngspice's B-source grammar and numbers, see DEVICES.md); `PULSE` / `SIN` / `EXP` / `PWL` V sources a `vpulse` / `vsin` / `vpwl` (the DC value ngspice's .op takes kept as `dc`); `Q` / `J` on their `.model` cards through `map_model`; `S` with an `SW` model without hysteresis a `bsrc`, with a PSpice `VSWITCH` model the engine's `vswitch` (the same log-cubic resistance); a lossless `T` line a `tline`; a negative resistance a `bsrc`; LTspice's ideal diode (Ron / Roff / Vfwd / Vrev / Rrev without Epsilon) its three straight sections as a `bsrc` (forward from V >= Vfwd, as XSPICE's sidiode). A network with a time function is also compared in a 5 V transient (every pin voltage and the pin current). In 1.3.0 also: the digital cells of a logic model (XSPICE `A` gates, latches, flip-flops, tri-state and open outputs, bridges, Schmitt inputs) become one `dnet`, compared with the vendor model on random input pulses that also move every input alone against all high and all low; switches with hysteresis (`SW` with VH, PSpice `VSWITCH`, the current switch `CSW`) the engine's `vswitch` with `hold`; MOSFETs of the levels the engine has; ideal diodes with a current limit; `K` cards; a resistance that follows the circuit a `bsrc`; an XSPICE `zener` a diode with a leak; a 0 H inductor a short. Not translated: `LAPLACE` / `FREQ`, `ddt` / `sdt` / `delay`, `d_state` counters, a pin that is a tri-state output and an input (ngspice's own bridge never drives it), MOSFET levels the engine lacks, ideal diodes with Epsilon, lines given by F / NL (the N-port's `how` says which element stopped it). A part whose vendor model has no operating point with its ground pin open is compared from every pin against that ground pin, named in `detail` |
| power MOSFET | pins drain / gate / source (+ Kelvin source, sense, bulk, thermal pins Tj / Tcase held at 25) | Id(Vgs) at Vds 0.1 V, Id(Vds) at three gate voltages, Ciss / Crss / Coss at 0.4 BV (5 to 100 V) at 1 MHz, the body diode from the reverse I-V, the breakdown | `nmos` / `pmos` variant `power`: `vto`, `kp`, `lambda`, `rd`, `cgs`, `cgd`, `cbd` and the bulk junction `is` as the body diode (`bodyDiode` 0) | RMS of (Imodel - Ivendor) / (Ivendor + 3 % of the curve maximum) over the three curves, kept at 35 % or less, and on-resistance within 35 % |
| logic gate | a 54/74 function code in the part name (00 NAND, 02 NOR, 04 / 14 inverter, 07 buffer, 08 AND, 32 OR, 86 XOR) or a generic name (AND2 ...), and A / B / Y pins plus supply | the vendor truth table at the family's supply (5 V, 3.3 V for LV), the delay of the A edge at 1 pF | `not`, `and` (a buffer is an `and` with both inputs on one pin), `or`, `nand`, `nor`, `xor` with `vdd`, `tpd` | all rows of the truth table must agree, else the part falls to the N-port |
| gate with 3 to 8 inputs | pins A B C (D ...) / IN1 IN2 IN3 / 1A 1B 1C / I0 I1 I2 + one output Y / OUT / Q / F + supply and ground | the measured truth table (every combination up to 5 inputs, a structured subset above) must be exactly AND, NAND, OR or NOR at the family's supply (the part name gives the family: HC, HCT, AC / AHC, LV, LS / TTL, CD4000); delay of input 1 at 1 pF | engine `gate` `and3` / `and4` / `and8` ... `nor8` (5 to 7 inputs use the 8-input block with copies of input 1), `_p` variant (supply from the VCC / GND pins) when the part has both, else the internal `vcc`; `family`, `tpd` | an AND-OR-INVERT or any other table falls to the N-port |
| D flip-flop | pins D, CLK (CP, CK, C), Q and QN (QBAR), optional set / reset / clear / enable pins, supply | transient: 8 rising edges with the data inverted 30 ns after each edge; both half periods must show the captured bit and QN the complement; the set / reset pins are held at the level (guessed from the name, else tried) that makes it work; clock-to-Q delay | `dff` (`vdd`, `tpd`), pins D CLK Q QN | the live block has no asynchronous inputs: the record says which pins do nothing. A latch, falling-edge, JK or Q-only part falls to the N-port |
| 4-bit binary counter | pins CLK + QA..QD / Q0..Q3, optional clear / load / enable / parallel data / carry out | transient: 20 clock periods, after every rising edge the count must be the previous plus one (mod 16) and stay put at the falling edge; clear pulsed at the start when there is one; controls held idle (guessed from the name, else tried) | `counter4` (`vdd`, `tpd`), pins CLK Q0..Q3 | clear / load / enable / carry pins do nothing in the live block (named in the record). Decade, up / down, falling-edge counters fall to the N-port |
| JK flip-flop, D latch, multi-unit register (`seq`) | JK: pins J, K (JBAR / KBAR), CLK / CP / C, Q and QN (QBAR); latch: D + C / G / E / EN / LE / LAT; register: D1..Dn or 1D..nD (D0..), Q1..Qn, optional QBAR per bit; set / reset (PRE, CLR, MR, SD, RD ... with BAR / N), output enable (OC, OE), clock enable (CE, G); a package of several units shares the clock and the controls | transient: 16 periods of pseudo-random data on every unit (JK: all four J K combinations with the output low and high); the edge (rising / falling) or the latch phase is found by judging both; each set and reset pin is then pulsed alone with the clock idle and must force the outputs (and a flip-flop keeps them after the release); the control pins are tried at the levels the names suggest, then the other combinations | `gate` variants `ff_jk`, `ff_d`, `latch_d` with `_s _r _oe _nq _p` (see DEVICES_EXT.md); one unit = a `gate` record, several = `{type: "multi", units: [{type: "gate", variant, p, pins}, ...]}`, each unit with its own pin map | a set / reset pin that does not force the outputs in the bench is left out (the record names it); the output-enable pin releases the live outputs (the vendor model's released state is not measured); clock-enable pins do nothing in the live block; a single JK flip-flop with several J / K inputs (J1 J2 J3, JBAR) maps to `ff_jk2` / `ff_jk3` with `jmask` / `kmask`; the 8-bit packages with supply pins are N-ports |
| Counter, shift register (`reg.rs`) | counters: CLK (CPU / CPD, UP / DOWN for two clocks), 2 to 16 outputs QA.. / Q0.. / Q1.., optional U/D, enables (ENP, ENT, CE ...), clear, load + data, carry pins (left open); shift registers: SER (A / B, DSA / DSB, DS ...), DSL, S0 / S1, clear, load + data, stage outputs or QH + complement | transient: 70 slots of 2 us with pseudo-random controls and data, outputs sampled before and after the clock pulse of each slot; the same events are replayed on the engine's own step function for every reading (edge, modulus 2^N or 10, synchronous or asynchronous clear / load, polarity of each control) and one reading must reproduce every sample; the controls' idle levels are tried as the names suggest, then flipped | `gate` variants `cnt<N>[_dn][_ud][_en][_en2][_clr][_ld][_p]` and `sr<N>[_ser2][_sl][_m2][_en][_clr][_ld][_last][_p]` (see DEVICES_EXT.md) | carry / borrow / terminal-count pins stay open; two-unit packages (393, 4520, 4518), outputs with gaps (4020), decoded outputs (4017), 595 / 299 shift registers with output latches or bidirectional pins, and counters whose model does not run in ngspice stay N-ports |
| load switch / e-fuse / power mux (`switch.rs`) | a single-channel pass switch: VIN / IN / VS -> VOUT / OUT with an enable (EN, ON, SHDN ...) or a gate input (GATE, G), supply and ground (one supply, or a gate threshold above VIN for a half-bridge power stage) | on-resistance at two supplies (geometric mean, the second supply is the holdout), enable threshold and hysteresis from DC sweeps and step benches (active-low enable detected), 10-90 % rise time fitted on the engine's own rise, current limit from a V_S / R_S sweep (`ilim`, or `k_ilim / R_ILIM` on an e-fuse with an ILIM pin); a gate-input half-bridge stage: gate threshold above VIN (`von_ref`), on-resistance and rise time from a 1 us gate edge, low-side on-resistance measured and named | `loadsw` (also `ilim`, `von_hys`, `en_low`, `von_ref`) or `efuse`; two-supply power muxes and multi-channel switches stay open | the fitted figures must sit inside the part-class ranges (Ron 1 mOhm..1 Ohm, enable threshold 0.3..2.5 V, hysteresis <= 1 V, rise 5 ns..10 ms, current limit 0.03..10 A); a figure that moves between the two supplies is `over_limit`; a part with no pass path (AUIR3240) stays open |
| hot-swap / ideal-diode controller (`hsctl.rs`) | a controller that drives the gate of an external N-FET. Hot-swap / in-rush controllers: GATE, SENSE, VIN, OUT, TIMER, an enable (EN / UVLO), optional OVLO / OVP, PGD / nPGD, FB and PWR (current-limit form: a shunt VIN to SENSE, 10 mOhm on the bench; VDS-comparator form: a resistor VIN to SENSE and a SENSE bias, LM5060). Ideal-diode / ORing controllers: GATE, IN, OUT, VS, OFF and optional nFGD (LM5050) | hot-swap: 12 V supply, 10 Ohm load, 100 uF output, an external level-1 NFET, 1 nF gate capacitor, 47 nF timer, EN / UVLO ramped 0 to 3.5 V over 0.2-0.5 ms: gate charge current from the gate ramp, gate clamp, current limit from the shunt plateau (or the VDS fault), enable threshold, power-good edge, timer charge and discharge currents, supply current. Ideal diode (raw PSpice text in ngspice's PSpice compatibility mode: 12 V, input ramp 0.05 ms, OFF pulse at 0.70-0.85 ms released at 1.05-1.20 ms, input collapse at 1.35 ms): forward drop, gate drive, reverse current, OFF threshold, gate-off and re-enable times, nFGD level, supply current | `hsctl` variant `hotswap` or `ideal_diode`, 11 pins VIN GND GATE SENSE OUT EN TIMER PGD FB OVLO PWR (an absent pin maps to the part's ground pin) | worst relative disagreement between the fitted block and the vendor transient: output, in-rush peak, current limit, gate drive, 90 % output time, enable threshold, power-good edge, supply and gate charge currents; ideal diode: forward drop, gate drive, reverse current, OFF threshold, gate-off and re-enable times; limit 5 %, a wrong power-good / nFGD end state is an error of 1. The current-limit loop gain, forward-drop loop gain, OFF / reverse / nFGD hysteresis, supply POR, over-voltage threshold, fault-timer trip and gate pull-down currents are template values taken from the vendor model (named in `detail`) |
| voltage detector / supervisor (`detector.rs`) | VDD supply and an output (OUT, RESET, RST ...), push-pull or open-drain, optional delay pin (CD, CT, DELAY ...) and hysteresis | VDD swept up and down (0.8-5.6 V, 10 mV steps): detection and release thresholds, hysteresis, release delay from a step, output low level and sink resistance | `supervisor` variant `reset` (`vth`, `hys`, `delay`, `rout`, `open_drain`, `active_high`) | detection must equal the part-number code (BD45xxx / BD46xxx: last three digits / 100 V + 5 mV) within 5 mV; the detect delay is measured but not modelled; parts with no released state in the sweep stay open |
| generic N-port | everything else | `.op` at 5 V (3.3 V) with inputs at half supply: supply current; a `.dc` of +-0.1 V on each signal pin: input conductance | `equiv.type` `nport`: conductances `g<a>_<b>` between pins (supply to ground, input to ground) on the box's own pins | none: it loads the pins and does not compute the part's function |

Result of the network family (MD1, 2026-11-21) on the multi-pin diode, Schottky and zener parts that were N-ports (2,113; 2,007 still in the catalog after the non-part clean-up): 1,680 run as their vendor network (569 bridge rectifiers, 545 common-cathode and 145 common-anode duals and arrays, 117 independent, 92 series pairs (BAT54S, steering pairs), 95 single diodes with extras (photodiodes, resistor-diodes), 82 networks with internal nodes (EMI filters, RC-diode networks), 29 back-to-back zener / TVS pairs, 9 parallel dies), worst DC deviation from the vendor model in ngspice 0.40 %, AC 0.13 %; 11 are IGBT fits; 316 stay N-ports, 234 of them for behavioural sources that are not a polynomial of one voltage (vacuum tubes, photodiodes with tables, thyristors and converters filed as diodes), 32 for time-varying sources inside the model, 16 for `.func`, 11 for transistors or switches, 9 whose check hung in ngspice (Central's CBRLD1 bridges with BV = 0.1 V, three Würth RGB LEDs), 3 for FC >= 1 and 3 for LTspice's ideal diode. Two Diotec cards (BAW56, BAS35) name pins their diodes never touch (`K1 K2 A` against `K A1 A2`): their network is translated as it is and conducts in neither ngspice nor the live view. The proof on 127 parts (every BAT54 and at least five per structure) against Simulate, the native engine, WASM and the JS fallback is in `.claude/agent-reports/md1-multidiode.md`.

V4 (28 Nov) took the 306 that were still N-ports for a network reason through the extended translator: 271 now run as the
vendor's network (232 with behavioural sources: Koren / Child-law vacuum tubes, photodiodes and lasers with tables,
UJTs and thyristors, NME / NML DC-DC modules with their PULSE ripple source, Infineon BFP4xx RF transistors in their package,
an SCR with a VSWITCH; 378 `bsrc`, 32 `vpulse`, 4 `npn`, 2 `vswitch` units beside 408 diodes), each within 1 % DC and 2 % AC
of its vendor model in ngspice (and in a 5 V transient where it has a time function). 35 stay N-ports: 11 whose network
check does not converge in ngspice (8 tubes whose grid current divides by a plate voltage, 3 LMZ1050x averaged regulators),
6 Hamamatsu QW laser diodes and 3 Sony laser diodes off the vendor model (the laser rate equations; the TABLE of the Sony
ones is exact in the translation where ngspice rounds its corners), 3 NUP2105L whose LTspice ideal diodes match at DC but
not in AC, 4 with model parameters that do not evaluate (`IKF=1+`), 2 vendor models singular on the bench, 3 that never
reached the network family, the TC4422 driver (exp overflow in ngspice), one XSPICE `A` device, one singular in the live
engine. The three FC >= 1 cards (BAS40-07, BAS40-07V, PSSI3120) run with FC = 0.95, Berkeley SPICE 3f5's limit: ngspice-47
keeps FC = 1, its depletion capacitance is infinite from VJ on and its transient stops when the junction reaches VJ;
PSpice 23.1 gave no listing for the AC run. In networks read in ngspice's LTspice / PSpice mode (Simulate's), exp() runs as
`expl`, ngspice's exp(14) (1 + x - 14) above 14, so the live view equals Simulate (Koren's softplus `LOG(1+EXP(KP*...))`
reaches 1000 there). An element scan of the other kinds finds 3,604 more placeholders (`nport`, 18,402 outside the diode
kinds) whose subcircuit is only of elements this translator handles with at least one behavioural, time-varying or `.func`
element (opamp 216, regulator 336, nmos 106, logic 54, reference 40, other 2,836), and 6,447 of plain elements; the network
family ran on the diode kinds only then; it now runs on every kind. Proof and the list per part of that run:
`.claude/agent-reports/v4-model-limits.md`.

A pin sweep with every other pin open never turns a part on, so the network family tests two kinds of part in use as well.
**Powered check** (`supply.rs`, `data/supply-pins.tsv` by catalogue id, else the pin names): the supplies on, each driven
input low, high and alternating. **Driven check** (`drive.rs`, `data/drive-pins.tsv`): transistors, tubes, thyristors,
optocouplers, photodiodes, light sources, gates and flip-flops, the main pin through a load, the control pins from off to on
in 11 steps. Clocked logic gets 12 pulses with its inputs low, then high. A thyristor must stay on without its gate drive,
and a triac runs in both polarities. Pin voltages and control currents have the 2 % limit. When the vendor model does not
answer (no pin or current moves by 10 %), or its supply pins are not known, the part is over the limit and the record says why.

The N-port keeps pins from being left open and the supply rail from being unloaded; an output pin (a source in the model, more than 100 uS) is left open on purpose, since a resistor on it would load the circuit. All three report `W_LIVE_GENERIC` ("runs in the live view as an approximation ... Simulate runs the vendor model"). The N-port's short `how` says what loads the pins and that the function is not modelled ("Measured on the vendor model at 5 V. Supply current 27 uA, 5 inputs loaded, 3 pins left open. Not modelled: the part's function."); the measured bias, supply pins and the families' last reason are in `detail`. The logic blocks have no supply pin: their output swings between 0 and the record's `vdd`.

## One automatic run (`bspice models generic`)

`bspice models generic --all [--out DIR] [--jobs N] [--resume] [--kind K|all] [--limit N] [--ids FILE] [--mpn NAME]
[--catalog DIR] [--timeout SECS] [--job-timeout SECS] [--min-free-gb N] [--progress FILE] [--force]` puts every
catalog model through the live-view templates in order and writes one record per model:

1. **params**: the device-class benches (`validate::Worker`: `.model` cards through `map.rs` and the discrete curves,
   subcircuits through the op-amp / comparator / regulator / reference / generic benches and the behavioural fit).
   A mapped card's error is the engine-vs-ngspice deviation in tolerance units against limit 1.0 (`dev.worst`,
   `dev.pass`); a fit stores `fit_err`, `norm`, `limit: 1.0` and `over_limit`. A verdict that came from a relaxed or split run and misses
   its limit (or leaves no params record) is not final: the worker runs the benches once more at L0 and that
   verdict counts, with the relaxed try kept in `attempts`. A `logic`, `timer` or `other` subcircuit skips this stage: no
   params bench can fit it (a gate, flip-flop, counter, timer or other multi-pin part is the multi-pin families'
   job, and a two-terminal `other` part is an equivalent's), so a slow model does not spend a bench timeout here
   before the families run.
2. **equivalents** (`equiv.rs`): the two-terminal families cap / ind / res / mov / diode, with their limits.
3. **multi-pin families** (`equiv_multi::families()`): the vendor network, power MOSFET, logic gate, wide gate, D
   flip-flop, sequential, counter, register, tri-state buffer, IGBT and measured truth table (and the families
   registered by the other families), then the generic N-port as the fallback.
4. **model families** (`Family::serves_models`): `.model` cards and accurate-only results (BSIM / other-level
   devices) fitted onto MOS level 3, VDMOS or BJT from measured curves; this stage runs before the equivalents for a
   card and after the params stage for an accurate-only model.
5. **datasheet stand-ins** (`DatasheetFamily`): a Cadence-encrypted vendor file is never opened or run. A datasheet
   family may build a live record for an encrypted entry from datasheet values already on the machine; a built
   stand-in counts as live, with its own class (`approx`, `equivalent` or `functional`), its `family`
   (`datasheet-<family>`) and `built_from_datasheet: true`. Its short `how` follows the user-text rule: at most 240
   characters, no "md", "block", "residual", "facts", "usable typical" or engine parameter name, no brackets and no
   semicolon chains; it reads source ("Built from the datasheet, p. 1 and 5."), up to five key figures a user knows
   ("Threshold 1.8 V, hysteresis 50 mV, delay 17 ns."), the assumed figures ("Assumed: quiescent current 50 uA."),
   a minimum or maximum used as the value ("Enable threshold 2 V, the datasheet maximum.") and what is not modelled
   ("Not modelled: current limit 1 A."). The long text (rows, limits, residuals, pin maps) is the record's `detail`
   and is not shown in the live view. `HowText` in `equiv_multi.rs` builds it for every family, and
   `how_problems` checks a text against the rule. A nominal part built by rule from the maker's part-number code
   (Murata inductors) is not a datasheet record: `family: "partnum-<kind>"`, its own class (`class: "functional"`),
   `built_from_datasheet: false`. An encrypted entry without a stand-in is `encrypted`.
6. **non-parts**: an id listed in the catalog's `non-parts.json` (helper blocks, fragments, thermal networks) is
   never measured and never live: its record is `class: "non-part"`, `family: "non-part"` with the listed reason.
   A catalog without `non-parts.json` has none.

Per model the run measures the vendor model, fits, measures the error, and tries the next template when the fit is
over its limit. When no template is within its limit the best candidate (lowest `err / limit`) is kept and flagged
`over_limit`; the record's `class` says what the live view would run: the family's class (`exact`, `approx`,
`equivalent`, `functional`) when a template is within its limit, `placeholder` when only the N-port ran, `none` when
nothing ran, `encrypted` when the vendor file is encrypted and no stand-in was built, `accurate-only` when no model
family fitted, or `non-part` for an id in `non-parts.json`. A record carries `class`, `family`, `err`, `limit`,
`over_limit`, `max`, `equiv` (the engine record), `params` (the model-params record for a params fit), `nport` (the
loading record when it ran), `built_from_datasheet`, `how` (the short sentence the live view shows, at most 240
characters), `detail` (the full text of a datasheet record: rows, limits, residuals, pin maps), `reason`, `attempts`
(every template tried: stage, family, err, limit, over_limit, why), `retries`, `ms`, `cpu_s` (processor time of all attempts, Windows only), `hash` and `version`. Encrypted entries are hashed from the
catalog entry alone (their file is not read). `_stats.json` carries the counts per class, family and kind, `live`,
`non_part`, `built_from_datasheet`, `over_limit`, `retried_records` and `no_verdict`.

A params fit stores `norm` (each measurement's error divided by its limit, 1.0 at the limit), `limit: 1.0` and
`over_limit` in its model-params record. The automatic run treats it as over its limit when `over_limit` is true and then
tries the families and the vendor's own network, while the coverage report judges it by `norm` / `over_limit`. Op-amps and
comparators have a limit per figure (`ic/opamp_fit.rs`). Every figure of the other kinds has 10 %
(`ic::FIGURE_LIMIT`), with a floor for a figure near zero: the limit never gets smaller than 10 mV of threshold or output
voltage, 5 mV of forward drop, of reverse voltage at 1 mA or of dropout, 50 mV of breakdown, 0.1 mA of reverse current at 5 V, 0.1 uA of supply current or 1 mOhm of output resistance. A
figure the vendor model has and the fit never reaches counts as read at zero. When a figure was missed, a family that fits the
same kind of device is judged on the same figures (`ic::discrete::Figures`), whatever its own limit says.

A MOSFET bench that reads an IGBT gives no fit: at full gate drive a MOSFET carries at least half its 1 V current at 0.5 V, an
IGBT next to nothing (`half_share`, limit 0.2). Such a part goes to the network and the IGBT family. A depletion MOSFET keeps the
sign of its threshold and is judged on its current at 0 V gate as well (`id_0`).

A crash, a hang or a job no worker took is retried (three attempts): attempt 1 runs the converted text only
(`native_only` / `raw_failed`) with twice the per-bench time limit; attempt 2 runs the generic N-port for a multi-pin
subcircuit, the coarse convergence options (`relax: 3`) for a model card, or the converted text again with four times
the limit. A worker that does not answer within the job watchdog (`--job-timeout`, default six times the bench limit
plus 30 s) is killed; a worker that died is replaced. A model that ends with `no_verdict` (no worker ever took it)
keeps its earlier record and `--resume` runs it again.

The run streams one line per model to stdout and appends the record to `<out>/records.jsonl` as it finishes; the
final `<out>/records.json` holds all records by id and `<out>/_stats.json` the counts per class, family and kind,
the over-limit count and the retried and no-verdict counts. `--resume` loads the records already in `<out>` and runs
only new or changed ids: every record carries the content hash of the model file's bytes and the catalog entry (id,
part number, kind, type, source, file, line, pins) with the generator version, so a catalog rebuild reruns only the
models whose file or entry changed. Without `--resume` the folder is rewritten from the selected models; `--force`
with `--resume` reruns even unchanged records. `--all` selects every catalog entry; without it only entries with no
live record yet are run. New jobs are not started while the machine has less than 6 GB free RAM (`--min-free-gb`):
the run prints a waiting line and resumes when memory is free again.

## What runs in the live view

Simulate runs the vendor model. The live view runs the first of these that is within its limit, and the app shows a tag
with the stored error (`ui/src/panels/library/generic.ts`).

| Kind of part | What runs live | Compared with the vendor model |
|---|---|---|
| Diodes, transistors, MOSFETs, JFETs | The vendor's parameters. A card only ngspice reads: a fit on MOS level 3, VDMOS or BJT | The curves at the working points |
| Capacitors, inductors, ferrites, varistors | `cap`, `ind`, `res` or `mov`. A varistor is measured from a current drive | Impedance over frequency, or voltage against current |
| Transformers, coupled inductors | The vendor's network with its full inductance matrix (`ind_matrix`) | DC and AC at every pin |
| Coax and transmission lines | `tline`, with SPICE's DC rule where the model uses it (`ltra_dc`) | DC and AC at every pin |
| Op-amps, comparators | `opamp`, `comparator` | Each figure against its own limit |
| Linear regulators, references | The vendor's network when it converts, else `ldo`, `reg` or `vref` | Dropout, current limit, line and load regulation, PSRR, enable |
| Switching regulators | A cycle-by-cycle controller | Start-up, line and load steps, frequency, ripple |
| Load switches, eFuses | `loadsw`, `efuse` | On resistance, threshold, hysteresis, rise time, current limit |
| Voltage detectors, supervisors | `supervisor` | Thresholds and delay |
| TI current-sense amplifiers | `csa`, gain from the part number | The gain |
| Logic, registers, counters, timers | A gate, a sequential block, `timer555` or a measured truth table | Every row, the delay and the edges |
| Encrypted models | A model built from the datasheet. The encrypted file is never opened | The datasheet figures |
| Anything else | A load on every pin (`nport`), tag **Loads pins only** | Resistance and supply current |

An op-amp, comparator or gain stage fit is refused when it leaves a pin open that the part needs: a second amplifier, a feedback, reference, sense or gain resistor pin, a ground of its own (`equiv_multi/openpins.rs`). The vendor's network, which has every pin, is next. A trim, compensation or shut-down pin may stay open, and the record names it.

The browser version runs these models in Simulate too, because it holds no vendor model files.

## Live-view cover (`bspice models live-cover`)

`bspice models live-cover [--json FILE] [--kind K|all] [--catalog DIR]` classifies every catalog model by what the
live view runs, from the catalog flag and the stored `model-status`, `model-params` and `model-equiv` records plus
the catalog's `non-parts.json`. It prints the counts per class and per kind, the stored error against the vendor
model and how many models are over their limit, an `auto_equiv` column and an `encrypted live` column.
`--json FILE` writes the same report as compact JSON: totals and counts, one row per class and family, one row per
kind, and one record per catalog model (`class`, `live`, `family`, `error`, `error_max`, `unit`, `limit`,
`limit_max`, `judged`, `over_limit`, `auto_equiv`, `auto_equiv_caught`, `encrypted_live`, `status`, `note`).

| class | what the live view runs | priority |
|---|---|---|
| `exact` | the direct-mapped engine device (`model-params` class `exact`) | 2 |
| `approx` | the fitted or direct-mapped engine device (`model-params` class `approx`) | 2 |
| `equivalent` | a structural / electrical equivalent: two-terminal `cap` / `ind` / `res` / `mov` / `diode`, power `nmos` / `pmos`, `igbt`, or a translated vendor network (`multi` whose units are not all functional) | 3 |
| `functional` | a truth-table, sequential or timer block: `gate`, `not` / `and` / `or` / `nand` / `nor` / `xor`, `dff`, `counter4`, `tri`, `timer`, or a `multi` package of those units | 3 |
| `placeholder` | an N-port loading model (`equiv.type` `nport`: pins load only, no function); never live | 3 |
| `accurate-only` | nothing live: `model-params` class `accurate-only` with no model-equiv record | 4 |
| `none` | no model-params and no model-equiv record | 5 |
| `encrypted` | nothing live: an encrypted catalog entry WITHOUT a live stand-in | 1 (before the classes above) |
| `non-part` | nothing live: an id listed in the catalog's `non-parts.json` (helper or fragment subcircuit, or a MOSFET thermal network) | 0 (wins over every other class) |

- `non-part` wins over every other class: subcircuits with no or one pin, helper and fragment subcircuits, and the
  thermal networks of power MOSFETs (pins `50 40 100`) are counted non-part and never live. The entries stay in the
  catalog. The list is `non-parts.json` in the catalog folder (`{non_parts: {<id>: reason}}`). A real part whose pins
  only have generated net names (`net-_u1-pad1_`) is not a non-part: its pins keep the order of the subcircuit.
- A built stand-in counts as live. An encrypted entry with a live record (a model-params `exact` / `approx` fit or
  a non-N-port model-equiv) is classified by that stand-in and counted in the `encrypted live` column,
  with the number built from a datasheet (the others were fitted to PSpice runs of the vendor model);
  `encrypted` means an encrypted entry without a live stand-in (an N-port loading record or an accurate-only
  params record is not a stand-in). `encrypted` + `encrypted live` = the catalog's encrypted entries.
- A model-equiv record may state its class in `class` (a nominal capacitor or inductor built from the maker's
  part-number code is `functional`, not `equivalent`; a datasheet-built stand-in states its class too): a live
  class on any record is read, whatever built it. A record with `built_from_datasheet: true` is a datasheet-built
  stand-in and may state its family in `family` (`datasheet-<subfamily>`); its `limit` / `over_limit` are used. A
  built N-port is functional, not a placeholder.
- A model-params `exact` / `approx` record wins over a model-equiv record. A model-params `accurate-only` record with an N-port record is counted
  `placeholder`, not `accurate-only`.
- An N-port record with a table or function payload (`table`, `function`, `outputs`, `func`) is a functional
  N-port, not a placeholder.
- `model-equiv` shards are read across every kind and matched by catalog id: a record can sit under the kind an entry
  had before a rekind (`models reshard` moves `model-status` and `model-params`
  only), while `model-status` and `model-params` are read per kind.
- `auto_equiv` (crates/bs-engine/src/devices/subckt.rs) maps a subcircuit with no `equiv` from its pin names and,
  for fixed regulators and current-sense amplifiers, its part number. `equiv_multi::engine_covers(mpn, pins)` is the
  same predicate. `mapped` = models it maps; `caught at run time` = mapped with no stored fit or equivalent record
  taking precedence; `overridden` = mapped but a stored record wins. Non-part entries are not counted in it.
- Stored error and limit: exact and direct-mapped approx store `dev.worst` in verification-tolerance units
  (limit 1.0; `dev.pass` is the verdict); fitted approx store the largest `fit_err` (relative) and are judged only
  when the record stores `limit`, while a fit record with a normalised map `norm` (error / its own limit per
  measurement, 1.0 = at the limit) is judged by the worst ratio (limit 1.0, `over_limit` trusted); equivalents are
  judged against the limits the fitters keep (impedance 0.30 RMS and 1.5 worst point, diode 0.40, varistor 0.15,
  power MOSFET 0.35, IGBT 0.50, network 0.01 DC and 0.02 AC, functional blocks exact) unless the record stores
  `limit` / `over_limit` (the family interface). A placeholder, accurate-only, `none`, encrypted or non-part model
  has no live error and is never judged; a placeholder's stored `err` 0 is a loading-model deviation, not a fit
  error.

## Capacitances of the fitted MOSFETs (`bspice models caps`)

A subcircuit MOSFET fitted for DC (`class` `approx`: `vto`, `kp`, `lambda`) has no capacitance in its record.
`bspice models caps --ids FILE --out DIR` measures the vendor model in ngspice and adds `cgs`, the gate-drain curve
(`cgdmin`, `cgdmax`, `a`), the drain junction (`cbd`, `pb`, `mj`) and `rg` to the level 1 part. The DC parameters and
`fit_err` stay. Bench: Ciss, Coss and Crss at Vgs = 0 at a tenth, half and all of the bench voltage (half the breakdown
voltage, at most 400 V, or 30 V for a model without a breakdown), and the gate charge to 10 V, or 5 V for a threshold
below 2 V, with a resistive load.

| Group | Rule |
|---|---|
| `within` | Ciss 15 %, Coss 35 %, Crss 40 % at the three voltages and gate charge 15 %: added |
| `better` | over a limit, no figure worse than with the values a placed part gets today, one better: added, `caps.over` names the figures |
| `kept` | otherwise: the record keeps its parameters, `caps.why` gives the reason |

`--merge DIR --catalog COPY` writes `caps` (the bench voltages `at`, the relative errors, `added`) and the parameters into
`model-params` of the copy. `--undo --catalog COPY` restores the files byte for byte.

## Adopting the generic records (`tools/model-index/adopt_generic.py`)

`bspice models generic` writes its verdict per catalog model to `<out>/records.jsonl` (default
`<catalog>/model-generic/`): `class`, `family`, `err`, `limit`, `over_limit`, `max`, `equiv` (the bare engine
equivalent), `params` (a model-params record) and the reason. The live view and `live-cover` read `model-params`
and `model-equiv`, not that store, so a run makes nothing live until its records are adopted:

    python -I tools/model-index/adopt_generic.py --from OUT                       # dry run: report only
    python -I tools/model-index/adopt_generic.py --from OUT --apply --report R.json
    python -I tools/model-index/adopt_generic.py --from OUT --wrong IDS --apply  # stored fits known to be wrong: replaced, or taken out
    node tools/model-index/needed_pins.mjs measure --catalog DIR --exe bspice --results R.jsonl   # then `write --apply`: pins a symbol must not leave out

- `params` (class `exact` / `approx`) goes to `model-params/<kind>.json`; `equiv` (class `equivalent` /
  `functional`) goes to `model-equiv/<kind>.json` wrapped as
  `{equiv, err, max, how[, limit, over_limit, built_from_datasheet, class, family]}` (the generic record keeps the
  engine object bare). A stale N-port `model-equiv` record of an id that now gets a `params` fit is removed.
  Shards follow `pool::write_shards` (ids sorted, 7.5 MB per file, `<kind>.json` or `<kind>-1..n.json`); headers
  `count` / `classes` / `generated` and `model-equiv/index.json` are refreshed; `_stats.json` / `_rejected.json`
  belong to `bspice models equiv` and are not touched.
- Not adopted: non-part ids; ids that are already live (an `exact` / `approx` model-params record or a non-N-port
  model-equiv record) - a live record is never replaced, so nothing is lost; records that are not live or are
  `over_limit`; a record whose class would not be the class `live-cover` reads from its payload; ids in `--exclude FILE`.
- `--live-cover FILE` (a `bspice models live-cover` report) lets a stored record over its limit be replaced.
- Limits are carried so `live-cover` repeats the run's verdict: the vendor-network family stores a normalised
  `err` with `limit: 1.0` (the raw AC figure stays in `max`, judged against live-cover's 0.02 AC limit); a
  functional gate carries its delay tolerance (0.2, which wins over live-cover's exact-by-default 0.0);
  supervisor / loadsw / reg carry 1.0 (live-cover has no family rule for them); magnetics stores raw DC / AC
  figures with no `limit`, so live-cover's 0.01 / 0.02 network limits apply. `band` is not in the generic record
  (the UI's `partEquiv` does not read it).
- A full run over the not-live catalog needs `--all --ids <ids>`: without `--all`, `covered_ids` counts every
  `model-equiv` record, the N-port placeholders included, and skips those parts. Write the run with `--out`
  outside the shipped catalog (or move `records.json` / `records.jsonl` after adopting): the store is about
  140 MB for all 25,562 not-live entries (two copies of the records) and the app does not read it. Run
  `bspice models live-cover` before and after: only the adopted ids may change class. In a 500-part survey, 337 of
  the 339 generic live records were adoptable (2 non-part ids stay non-part); 337 records added 0.8 MB (about
  2.5 KB each, the largest 92 KB) and 337 live models, 0 lost.

## Accurate Simulate

`bs_models::accurate::prepare_accurate(&Circuit, base_dir) -> (netlist, warnings)`. It exports the circuit with `bs_engine::export::to_spice`. Every part with `p.model` + `p.lib` (path, absolute or relative to `base_dir`), or with `p.modelId` (catalog id), or with `p.modelText` (a model the part carries, any device kind: an imported model, an imported netlist's `X`/`B` block, an edited copy) is replaced:

- the definition: `p.modelLine` (the catalog line, set when placing from the library) picks it in files that define the name more than once (2,873 catalog entries), else the first definition of `p.model`;
- **subcircuit:** `X<id>` on the part's nets in subcircuit pin order (`p.pinmap`, as in model-params; default identity; unmapped subckt pins get 1 GΩ to ground plus a warning, and the case of a thermal model (`Tcase`, `Tc`, `Tamb`, `Ttop`, `Tbottom`, `Tsolder_joint`, `Tpad`, or `Tj` of a bare `d g s Tj` transistor) is held at 25 °C);
- **`.model` card:** the part's own element (`D`, `Q`, `M`, `J`) on the vendor card, with the size the part sets: `l`, `w`, `ad`, `as`, `pd`, `ps`, `nrd`, `nrs` and `mult` (or `m`) of a MOSFET, `area` and `mult` of a diode, BJT or JFET. The part's value wins over the card's. A VDMOS card gets only `mult`.

The vendor definitions are inlined as extracted closures rather than `.include`d whole files, so a broken neighbour cannot break the run. Missing, encrypted or unresolvable models are E_MODEL errors naming the part, model and file. `simulate_accurate(json, analysis, params, base_dir)` adds the analysis card and runs ngspice (`ngbehavior=ltpsa`).

**One pass over the parts.** The deck build resolves the vendor models in one pass per run, builds the circuit's SPICE net names once, as one vector indexed by net, parses each library file once, so its encryption marker is read once per file, caches the definition's dependency closure and its conversion per library, file and definition, and builds the `.save` list from the element ids the export wrote instead of exporting the circuit a second time. On the 2 000-stage vendor board it took the deck build from 5 298 ms to 127 ms and `bspice op` from 7 254 ms to 797-981 ms.

When the raw vendor text fails in ngspice, `simulate_accurate` runs the deck again with the converter's ngspice-native text of every vendor definition (`converted` status: about 36 k catalog entries, e.g. LTspice `Rser=` on inductors inside subcircuits, PSpice `TABLE`) and adds a warning for it; before, every `converted` model failed in Simulate. The warning is `W_CONVERT` and says what was converted: `Q1: Simulate converted BC337-40 from ltspice syntax to ngspice: unknown params removed, pi -> 3.141592653589793. The vendor text in the part is unchanged. The raw text stopped at Undefined parameter [pi].` - the rules the converter applied, `pi` named when the text uses it, and ngspice's own first failure instead of a truncated log. The same message is shown when the converter is known to be required before the run (an LTspice construct ngspice cannot read at all), so a model that needs conversion says it once. Unmapped subcircuit pins named `Tcase` / `Tc` / `Tamb` (Infineon power-MOSFET thermal nodes, volts = °C) are held at 25 V like the validation benches instead of floating on 1 GΩ (those models diverged to 1e10 V).

**DC operating point from ngspice's transient-op fallback** (`accurate::settled_op`, `dc_start`). When Newton iteration, gmin stepping and source stepping all fail, ngspice 47 returns the state 10 µs after power-up as the operating point (of `.op`, and as the start of `.tran`, `.dc` and `.ac`). TI's macromodels of the OPA2990 / TLV9061 architecture (an integrator clamped by a 10 mΩ / 1 TΩ switch over 10 mV) do this at some bias points; PSpice 23.1 with its default options fails some of the same circuits ("Convergence problem in bias point calculation": an OPA2990 follower at 2 V on 5 V with 10 kΩ, TLV170 and TLV6742 gain stages, a user circuit of two OPA2990 followers and a TLV9061), so no PSpice default (GMIN 1e-12 S, ITL1 150) is missing in ngspice. From a state near the answer Newton iteration converges, so Simulate starts it, with `.nodeset` of every node (the subcircuits' internal nodes too; the circuit's own nodes alone are not enough) and source stepping off, from in turn: ngspice's own 10 µs state, the end of a power-up transient with the circuit's sources ramped from 0 (1 ms ramp, 3 ms run, then 10 ms / 30 ms, Gear then trapezoidal; the 30 ms one is skipped when the 3 ms one switched, more than 5,000 points), and the power-up run on until it settles (0.1 s to 100 s, given up at 5,000 points: a switching circuit never settles). These helper runs keep every node; one over the memory limit is skipped, not the end of the run. The operating point is that Newton solution; a transient or a DC sweep (at its first value) starts Newton iteration there (`.nodeset`), or is held there (`.ic`, no uic) where that falls back again; an AC analysis is linearised there. `W_OP_SETTLED` names the node that moved most when it moved by more than 10 mV + 1 %. The same search runs when ngspice's operating point fails outright (its transient op stopped too), on the raw text and on the converted text. Circuits whose operating point ngspice finds never reach this code.

**Several vendor libraries in one deck** (`bs_models::namespace`, `crates/bs-models/src/namespace.rs`). Each vendor part's closure is a library of its own, and TI's macromodels reuse helper names with other bodies (OPA2990 and TLV9061 both define `VNSE_0`, `VOS_SRC_0`, `VCCS_LIM_ZO_0` and 12 more differently). ngspice keeps the first `.subckt` of a name, so the second part ran the first part's helpers and stopped (`Undefined parameter [flw]`). Now a top-level `.subckt`, `.model`, `.param` or `.func` name that an earlier library or the circuit defines differently is renamed through that library's own lines (headers, X cards, device model tokens, `ako` bases, `PARAMS` keys, expressions, the model of a device before an expression-valued area), a definition the same as an earlier one is written once, and `.param` and `.subckt` names share one name space as they do in ngspice. A deck without a clash comes back line for line. `bspice export-spice` writes the deck Simulate runs, also for a built-in part with a catalog `modelId`.

**Memory of a vendor run.** ngspice's vectors are copied out once, a vector of 1 MiB or more is freed in ngspice as soon as it is copied and the rest of the plot at the end (freeing every one-point vector of a big `.op` one by one made the copy loop quadratic), the trapezoidal result is not held while a Gear re-run (`W_TRAP_RINGING`) goes, and the `.save` list keeps each part's own current only, so the mains flyback example with every step kept needs 3.1 GB where it needed 11.6 GB. A 20 002-vector `.op` through the wrapper takes a median 258 ms, against 51 178 ms while every one-point vector was freed with its own `unlet`. From 3 % of a transient on, `bs_ngspice::progress()` projects the points, the result size and the memory need. `bspice tran` and MCP refuse or stop a run heading over the memory limit with `E_MEMORY`, and the desktop app warns while the run heads for a big result and stops it at the limit, with Keep less one click away.

Tauri: `simulate_accurate({ json, analysis, params?, baseDir? })` and `needs_accurate({ json })` (`src-tauri/src/models.rs`). The UI's Simulate should call `needs_accurate` first and use `simulate_accurate` when it returns true. The response is `{ engine: "ngspice", analysis, netlist, waves (NgWaves), diags }`.

## Cadence-encrypted models through PSpice (`pspice.rs`, `pspice_proc.rs`, `pspice_validate.rs`)

44,894 catalog entries are encrypted; 9,020 of their files are Cadence PSpice (`$CDNENCSTART`), most of them TI. BetterSPICE never decrypts them and never reads an encrypted block (the parser keeps one marker card per block). Instead, on the desktop, it hands them to the user's own **PSpice** installation, which decrypts its models internally as it is meant to.

**Finding PSpice.** `BSPICE_PSPICE` (pspice.exe or its install folder; `0` / `off` disables), then the registry's App Paths entry for pspice.exe, then `C:\Cadence\PSpiceTI\tools\bin\pspice.exe` (PSpice for TI) and `C:\Cadence\*\tools\bin\pspice.exe`.

**One engine per run.** When any part of a circuit has a Cadence-encrypted model (`pspice::needs_pspice`: the part's definition or anything it instantiates holds a `$CDNENC` block), Simulate (F5) and every analysis built on it (op, tran, ac, dc, and the UI's parameter step and FFT, which run the native transient) run the **whole** circuit in PSpice. Otherwise nothing changes (native engine, or ngspice for vendor models). One circuit is never split across two simulators. `accurate::simulate_accurate` makes the switch, so the desktop `simulate` command, MCP `simulate` and the AI bridge all follow; the result is the ngspice path's shape (`{engine: "pspice", analysis, netlist, waves, diags}`, waves as NgWaves with the same names: `V(NET)`, `I(R1)`), so plotting, probes, cross-probe, measurements and CSV export are unchanged. The UI treats `engine: "pspice"` like `"ngspice"` (accurate-mode run) and the progress bar says "Simulating in PSpice (encrypted vendor models)".

**PSpice deck** (`pspice::pspice_netlist`): our parts through the exact-class exporter (the cards are PSpice syntax; the built-in VDMOS has no PSpice equivalent and is an error naming the part), each vendor model through `.LIB "<original file>"` (plus the files of dependencies the resolver found) and an instance in the model's pin order. PSpice finds a name called from inside a library file in that file first, so helpers of the same name in two vendor files stay apart, but an instance of the netlist gets the first definition of its name: two parts named alike in two files (OPAMP3A is in four encrypted TI files) both ran the first. A part whose subcircuit name an earlier file already gave is called through a wrapper library (`%TEMP%\bspice-pspice\wrap\<hash>.lib`: `.SUBCKT <name>__2 pins`, `X1 pins <name>`, `.ENDS`, `.LIB "<its file>"`, CRLF line ends) (`p.pinmap`, unmapped pins on 1 GΩ, thermal pins at 25 V, as in the ngspice path). Analyses: `.TRAN step stop 0 step [SKIPBP]` (SKIPBP for "start from initial conditions"; the integration method is not passed, with a warning), `.AC DEC`, `.DC LIN`, and the operating point as a one-step `.DC` of a dummy source (PSpice prints `.OP` results with 4 digits; the CSDF file has 8). Output: `.OPTIONS NUMDGT=8 NOBIAS ADVCONV`, `.PROBE/CSDF` of the saved signals, node voltages written `V([node])` (a bare `V(out)` means "the voltage across device out" to PSpice).

**Batch mode** (found by experiment with PSpice 23.1, PSpice for TI; the manual only documents `pspice.exe /r <file.cir>`): `pspice.exe -r file.cir` simulates and writes `file.out` (listing, `ERROR(...)` / `WARNING(...)`) and `file.csd`. It never exits by itself (the GUI stays up), so a run is over when the listing shows "Total job time" of the last circuit; the process is then stopped. A file may hold many circuits, each with its own title line and `.END` (no blank line between: a blank line becomes the next title); PSpice runs them in turn, a netlist error in one does not stop the others, and each gets its own CSDF section (`TITLE=`). An analysis error (`ERROR -- Convergence problem ...`) makes batch PSpice wait for the user in its "PSpice Runtime Settings" dialog (pausing the simulation; there is no option to turn it off, and Cancel there cancels the whole job): BetterSPICE then stops the process and starts the remaining circuits in a new one. PSpice registers every run with its simulation manager (`simmgr`); after a stopped run the manager still lists it, so the helpers are restarted, and in a validation series the manager's "A simulation is currently running" prompt about that series' own run is answered with "Stop the simulation and run the new one" (never "use as default"). Simulate never answers it: when the user's own PSpice simulation runs, Simulate reports "PSpice is busy". Errors and warnings map to Diags naming our parts (`XU1`, `R1`, `XU1.X2...` -> `U1`).

**Invisible, contained processes** (`pspice_proc.rs`): pspice.exe is started on a private desktop (`CreateDesktopW` + `STARTUPINFO.lpDesktop`, `SW_HIDE`, `CREATE_NO_WINDOW`), so its windows and any dialog never appear on the user's screen (test: no visible top-level window of the process, `EnumWindows` + `IsWindowVisible`; its windows exist on the private desktop). It runs in a job object with `KILL_ON_JOB_CLOSE` and below-normal priority. PSpice solves through COM helper servers (`simmgr -Embedding`, `SimSrvr -Embedding`) that Windows' DCOM launcher starts outside the job: they are set to below-normal priority while the run lasts and, once no pspice.exe of that install runs any more, the ones of that install folder started since BetterSPICE's first run are stopped by PID. Nothing is killed by name. Cancel (`simulate_cancel`) kills the process; `simulate_progress` reports `engine: "pspice"` and a percentage from the last time / frequency point in the `.csd` against the analysis end.

**PSpice for TI limits.** With imported (non-PSpice-library) models, PSpice for TI saves at most 4 traces per run (ORPSIM-16583: "a minimum of 1 and a maximum of 4 traces"). BetterSPICE respects that limit and does not work around it: the probed signals are kept first, and a warning (`W_PSPICE_TRACES`) names what was kept; probe the signals you want to see. The full Cadence PSpice has no such limit (`BSPICE_PSPICE`; `BSPICE_PSPICE_TRACES` overrides the detected limit).

**Mixed circuits.** A circuit that needs PSpice (encrypted parts) and also a model only ngspice runs (a plain LTspice-syntax vendor model that the converter rewrites) is an error naming both groups of parts, with the way out: an unencrypted or replacement model for the encrypted part (then ngspice runs everything), or a PSpice model of the other part (PSpice runs PSpice syntax and digital U-devices natively, so raw vendor digital goes to PSpice as it is). Models encrypted for other simulators (LTspice, HSPICE `.protect`) are errors as before.

**Live view.** Neither the live engine nor ngspice can run an encrypted subcircuit. `bspice models validate` characterises each one as a black box in PSpice with the device-class benches above (op-amp swing / Vos / Iq / open loop / GBW / Zout / slew; comparator threshold, levels, delay; regulator Vout, dropout, line, load, Iq; reference Vref; MOSFET / BJT / diode curves; every pin to ground for other subcircuits) and passes the measurements to the same fitter (`ic::fit_*`), so the live view runs the fitted behavioural model, marked approximate. The model-params record has `sim: "pspice"` and the note "Live view: fitted from PSpice ...; Simulate runs the vendor model in PSpice"; the model dialog shows "Live view: fitted from PSpice (approximate); Simulate runs the vendor model in PSpice". This is characterisation from simulated terminal behaviour, not decryption.

**Validation** (`pspice_validate.rs`): entries whose stored status is `encrypted` (`--retry-encrypted`, or `--pspice-only` to skip the ngspice pool), and every entry the ngspice pool reports encrypted, run through PSpice when it is installed: many circuits per PSpice process (the benches of up to `--pspice-chunk` 40 entries in one file), `BSPICE_PSPICE_TIMEOUT` seconds per circuit (default 60; one entry's benches are skipped once one of them times out). PSpice runs **one simulation per Windows session**: a second pspice.exe hands its file to the one already running and exits (BetterSPICE reports "PSpice is busy" instead of an empty result), so `--pspice-jobs` stays at 1 and validation must not run while the user simulates in PSpice. Each circuit costs about 0.05 s; a convergence failure pauses batch PSpice in its Runtime Settings dialog (no option turns that off), which costs a restart of about 10 s for the rest of the batch. `--pspice-quick` runs only the operating-point bench (runs or not, no fit) for a fast first pass; `--pspice-upgrade` later reruns those entries with the class benches and fits. A class bench that fails (too slow, convergence, a topology the model rejects) falls back to the operating-point bench, with the class error kept in the reason. Entries of one file can be tried together in one operating-point circuit with `BSPICE_PSPICE_COMBINE=1` (worth it only when few fail). Results: `s: "works"` with `engine: "pspice"` and `sim: "pspice"` (Simulate runs them in PSpice), `broken` with PSpice's own error, or still `encrypted` with the reason when PSpice is not installed or the encryption is not Cadence's. `bake.py` turns works + `sim: pspice` into `st: "p"`; the library lists such an entry as usable ("Cadence-encrypted, verified in PSpice") instead of encrypted, and no replacement is substituted for it.

```
bspice models validate --kind opamp,regulator --pspice-only --retry-encrypted --pspice-jobs 2
```

**Numbers (PSpice for TI 23.1, `--pspice-quick`).** Of the 44,894 encrypted catalog entries (`library/encrypted/index.csv`), 5,181 went through PSpice in about 2.5 hours of one PSpice process: **4,388 now work** (`s: works`, `engine: "pspice"`), 785 fail in PSpice, 39,713 (almost all `other`) were not reached yet and stay `encrypted`. By kind: regulator 1,710 works / 399 fail of 2,110; comparator 656 / 4 of 660; nmos 352 / 3; pmos 60 / 1; reference 63 / 3; opamp 116 / 100 of 216; logic 4 / 25; zener 8 / 4; timer 8 / 2; other 1,411 / 244 of 41,375. PSpice's own reasons for the failures: circuits that did not finish in 15 s (and the other entries of their file, skipped), convergence stops, "Less than 2 connections" (fixed afterwards by a 1 TΩ second element per bench node; those entries need a rerun), undefined vendor parameters (`STEADY_STATE` of TI WEBENCH models), and 314 runs lost to two harness problems found on the way (parallel PSpice processes hand their files over; a `.csd` lost to a forced stop), which are fixed and rerun with `--retry-encrypted`. The class benches with live-view fits ran on 12 op-amp entries (3 fits); the rest got the operating-point bench only, so `--pspice-upgrade` is the next step for fits. Throughput: 1-12 entries/s depending on how many models of a batch stop PSpice; the rest of `other` needs about 6-8 more hours (`bspice models validate --kind other --pspice-only --retry-encrypted --pspice-quick`, resumable).

**Licence.** PSpice for TI is TI's free distribution of Cadence PSpice, used under the licence the user accepted when installing it (TI account; terms on ti.com, not shipped in the install folder). This integration is for local use on the user's computer only: BetterSPICE does not ship, copy or redistribute PSpice, its libraries or any encrypted model, does not decrypt anything and never reads an encrypted block. It starts the user's installed pspice.exe with a netlist that points at the vendor's original model file and reads back the simulated waveforms (and, for the live view, numbers measured from them). The limits PSpice for TI enforces (the 4-trace limit above) are respected, not worked around. A copy of BetterSPICE without PSpice keeps those entries encrypted, with that reason.

## Catalog sources and coverage

`python -I tools/model-index/index.py` rebuilds `ui/public/catalog/{categories.json, models-<kind>[-n].json}` in about three minutes (scanning uses a process pool, `--jobs N`). Sources: the KiCad-Spice-Library clone, the local LTspice `lib`, and **every folder under `library/raw`** (new folders are picked up automatically; `library/raw` is git-ignored, each folder carries a `SOURCE.md` with URLs and dates). Any file that is not an image, document or archive is read (extension-less and unknown extensions included; UTF-16 with or without BOM, Latin-1, `standard.bjt/.dio/.mos/.jft`, PSpice `.lib`/`.mod`/`.sub`, Micro-Cap `.lib`/`.mdl`).

- **Deduplication.** Definitions with the same name, type and normalised text (comments, blank lines and spacing ignored) are listed once; the best-ranked copy wins: vendor downloads and the LTspice install first, then KiCad and Micro-Cap, then curated community mirrors (`bordodynov`, `kraus-spice-model-cd`, `ltspice-yahoo-group`, ...), then `gh-*` / `gl-*` clones. The kept entry carries `copies` (how many identical definitions exist). Ids (`sha1(source/file#name@line)`) of kept entries do not change, so `model-status` / `model-params` records stay valid.
- **Encrypted models.** `encrypted: true` when the definition itself contains `$CDNENCSTART`, `.protect` (also a top-level `.protect` region around whole definitions) or a hex payload, when it instantiates an encrypted subcircuit of the same file, or when the file is an LTspice "Encrypted File". Plain models that share a file with encrypted ones are not flagged.
- **Fragments.** Building-block subcircuits of a macromodel that only work inside their parent (TI `AOL_1_TMCS1133x4A`, `TPS74701_S1`, `LOGIC_INPUT_HC_1i_NAND_PP_ST_SN74HCS04`, Infineon `S4_34_m_var`, Wolfspeed `CAK_E6D40065G`, Vishay optocoupler `VO2223B_tr`) are not parts a user places. `index.py` (`is_fragment`) leaves them out of the shards and lists them in `fragments.json` (`id, mpn, kind, source, file, line, pins, parents`); the resolver still finds them by name in their files. A subcircuit is a fragment when another subcircuit of the same file instantiates it, unless every such parent is a test bench / demo, or it is a device kind with a plain part number (`OP15B` wrapped by a pin-out variant stays); without a parent, TI shared blocks (`*_BASIC_GEN`) and OrCAD Capture hierarchical blocks of ICs (`<block>_S12`, `_U4_S16`, `_F3`, `_H1`, `_HT1`: one or two digits, so onsemi `FDB9406_F085` stays; in encrypted libraries the parent's `X` cards are hidden, so the name is the only sign) are fragments. An identical copy that stands alone in another file keeps the entry.
- **Replacements.** `tools/model-index/replace.py` maps every broken or encrypted entry (or one with a check issue) to a working entry of the same part, written to `tools/model-index/replacements.json` and baked into the shards as `replacedBy: {id, mpn, kind, origin, reason}`. Same part: the normalised part number (case, spaces, `-_.` ignored; a vendor tag after `/`, the Diodes Inc `DI_` prefix and TI's `_TRANS` dropped), the same device class (diode kinds stand in for each other), compatible pins (a subcircuit for a subcircuit with the same pin count and, when both name them, the same names; a 2-pin diode or 3-pin transistor subcircuit may be replaced by a `.model` card of its class), and only part-number-like names (no macromodel internals such as `OPAMP3A`, `LDCR`, `SCHEMATIC1_S66`). The replacement must validate (works / converted, not encrypted, no issue); works before converted, the same maker, vendor downloads before LTspice / KiCad / Micro-Cap before community mirrors before GitHub copies. The library row shows "replaced by X from <source>", and placing or assigning the entry (`placementTarget` in `ModelDialog.tsx`) uses X, with a toast that names X.
- **Kinds** must fit the pin count (`KIND_PINS` in `index.py`: op-amp 5-12 pins, comparator 4-10, diode 2-4, ...); anything else is `other` and placed with its own pins.
- **Roots** in `categories.json` are portable: `library/raw`, `sources/models/...` (relative to a model base) and `${LOCALAPPDATA}/LTspice/lib`. `catalog::resolve_root` looks under `BSPICE_MODELS` (`;`-separated), the repository, `%APPDATA%BetterSPICEmodels` and the working directory, so an installed copy or another machine finds the files once they are there (absolute roots of older catalogs are retried by their tail, and a root written on another system, a drive path on Linux and macOS or a POSIX path on Windows, counts as absolute).
- **Shards** stay below 7.5 MB (`models-nmos-1/2`, `models-other-1..n`); the UI loads them lazily per kind from the `files` map in `categories.json`.
- **Manufacturer** comes from the `mfg=` parameter, the folder (`PATH_VENDORS` in `index.py`), the path or the file header, normalised by `norm_vendor` (one spelling per maker; the library's TI / ADI chips match these names).

### Jelly-bean coverage

`tools/model-index/jellybeans.json` lists the commonly used parts per category (`core`: iconic parts, the first `headline_n[category]` of each category form the `headline` tier; `extended`: full families and second sources). `python -I tools/model-index/coverage.py` matches them against the catalog by name (exact, package/grade/vendor-prefix variant, or same family) and writes a report (`--out`) with a per-category table and the list of parts with no model anywhere. A part without a model that is also not a KiCad symbol name is reported as *unverified* instead of as a gap.

Run it after every catalog rebuild; add folders to `library/raw`, re-index, re-validate (`bspice models validate` is resumable and only runs ids without a stored result).

### Not fetched (needs a login, a form, or was unreachable)

- Christophe Basso's PWM-switch and SMPS models: https://pages.perso.orange.fr/cbasso/Spice.htm (host unreachable during the run; `gh-kanedahiroshi-LTspiceControlLibrary` carries the Control library).
- Vendor sites that gate model downloads behind an account, a licence form or an interactive selector (ST ecad models and symbols, onsemi / Fairchild model search, Cadence PSpice model library): files must be saved by hand into `library/raw/<vendor>/` (folder name = vendor, add a `SOURCE.md`), then `python -I tools/model-index/index.py` picks them up. The parts still without any model are listed in the report of `coverage.py`, the ones with no vendor model at all (AMS1117, HER10x, TDA20xx, ...) are candidates for behavioural `.bspart` models.

## How to run

```
powershell -ExecutionPolicy Bypass -File scripts/fetch-ngspice.ps1
cargo build --release -p bs-cli
target/release/bspice models validate --kind diode,npn,opamp --jobs 4       # resumable (workers below normal priority); --force, --retry-broken, --limit N, --mpn X
target/release/bspice models validate --kind npn,pnp --force --models-only --progress run.txt   # re-map .model cards only; rerun the same line to resume
target/release/bspice models stats
target/release/bspice models show 1N4148
target/release/bspice models import bc337-40.zip --out bc337-40.bspart    # a maker's model file as one part
target/release/bspice models import model.lib symbol.asy --place ce.bsc --at 20,10
target/release/bspice models parse <file.lib>
target/release/bspice models convert <file.lib> <name>     # ngspice-native deck, rules, diags
target/release/bspice models convstat --ids ids.txt         # convert listed entries (no ngspice): id, kind, rules, first E_MODEL
target/release/bspice models ngrun deck.cir [ltpsa]         # run one deck (e.g. a BSPICE_MODELS_DEBUG dump) to bisect a failure
BSPICE_MODELS_DEBUG=<dir> bspice models validate ...        # keep every failing bench deck with ngspice's message
```

`cargo run --release -p bs-models --example scan` checks parser coverage: every catalog entry must be found at its file:line.

### Rebuilding the catalog (order matters)

One command does all of it: `python -I tools/model-index/rebuild.py --jobs 6` runs restore (retired entries back
into the shards), index, reshard, validate (`--kind all --retry-broken`: new / changed ids and every broken one), rekind (entries that run but show no behaviour of their kind move to `other`, below),
check, global_deps, replace (with `docs/replacements/*.json`), bake and coverage; `--retire` adds the retire step
(`retire.py`, project rule "whatever we can't run is removed from the app, encrypted or not": an entry stays only if
it is works / converted in ngspice, passes in PSpice (`engine: "pspice"` in its status) or has a
`replacedBy` that runs; everything else moves to `ui/public/catalog/broken/<kind>.json` with id, part, maker,
file:line, status, reason and what was tried, one row per entry in `library/broken/index.csv`, a summary in
`library/broken/README.md`, and a copy of its model file in `library/broken/files/<source>/<path>` (git-ignored); the
originals stay; `categories.json` counts follow the shards; the next rebuild restores everything first, so a fixed
entry comes back and stale copies are removed). `--skip-index`, `--from STEP`, `--only a,b`, `--bspice PATH`.
`python -I tools/model-index/test_retire.py` tests retire / restore. The steps by hand:

```
python -I tools/model-index/index.py --jobs 12                    # catalog shards (also bakes status + issues)
target/release/bspice models reshard                              # status/params follow each entry's kind, stale ids dropped, fits sanitised
target/release/bspice models validate --kind all --jobs 16        # only ids without a result (new, or kind changed)
target/release/bspice models check --out tools/model-index/check-report.json
python -I tools/model-index/global_deps.py                        # resolver index of generic parts (review the diff), then
                                                                  # rebuild bspice and re-validate --ids of closure_incomplete entries
python -I tools/model-index/replace.py                            # replacements.json (working copy of each broken / encrypted part)
python -I tools/model-index/bake.py                               # st + issue + replacedBy into the shards
python -I tools/model-index/coverage.py
target/release/bspice models smoke --n 120 --jobs 14              # accurate-path smoke over every kind
```

## Catalog integrity (`bspice models check`)

Scans every catalog entry (350 k entries in 69 k files, 17-40 s on 16 threads, one `Library` per file) and files each entry under its most severe problem:

| class | meaning |
|---|---|
| `file_missing` / `no_source` | file or source root gone |
| `def_missing` | no `.model` / `.subckt` of that name in the file or its includes |
| `type_mismatch` | the file defines a different card (subckt vs model, another model type) |
| `encrypted_unflagged` / `encrypted_false` | the `encrypted` flag disagrees with the definition and everything it instantiates |
| `closure_incomplete` | a model or subcircuit it uses is defined nowhere (vendor file without its include) |
| `pins_mismatch` | the catalog pin list differs from the parsed `.subckt` header |
| `kind_suspect` | the kind does not fit the card (pin count out of `KIND_PINS`, model type) |
| `line_moved` | found, but not at the catalog line |

Output: a table per class with examples, counts per vendor/dialect bucket (TI, ADI, LTspice, PSpice, HSPICE, SPICE generic, KiCad, LTspice install) and per source folder; `--out` writes every finding (JSON). `tools/model-index/check-report.json` is the current report; `bake.py` copies the user-facing classes into the shards as `issue`, and the library shows them (red dot, reason in the row, excluded from "Verified only").


## Status in the catalog (`bake.py`)

`st` (`w` works, `c` converted, `e` encrypted, `b` broken) and `issue` sit on each catalog entry, so the library shows the real validation result without loading the 114 MB of `model-status`. The row dot is green (works), blue (converted), amber (encrypted: PSpice/LTspice only, Simulate refuses it) or red (broken or `issue`); "Verified only" keeps works + converted without an issue.

## Plain part numbers find vendor models (`partname.rs`, `ui/src/panels/library/partname.ts`)

The catalog lists models under the names their vendors gave them (`DI_1N5819HW`, `M_1N5819`, `AMS1117-3.3`, `LM1117_N_3P3_TRANS`, `TPS54331_TRANS`, `Q2N3904X`, `2N3904-springer`). When a by-name lookup has no exact match (id, definition name, or the audited `part` number) it falls back to `partname::find_part`: `bspice models info|show|smoke --only|--mpn`, the MCP `model_info` tool, the app agent's `model_info`, and the library search ranking use it (the UI copy of the rules is checked against `tests/fixtures/part-names.json`, as is the Rust one).

1. `part_core` strips a vendor prefix (`di_`, `d_`, `m_`, `x_`, `u_`, or `q` before a digit with the `x` after it) and vendor suffixes (`_trans`, `_c`, `_ca`, `_cordell`, `-springer`, `_npn`, `_pnp`, `_model`, `_spice`).
2. Level 1: the cores are equal (`M_1N5819`, `TPS54331_TRANS`, `2N3904_C`). Level 2: the entry is the query plus a variant tail: at most two letters glued on (`1N5819HW`), then `_`/`-` tokens that are known words (`n`, `adj`, `x`) or output voltages (`3.3`, `3p3`, `5v`). A glued digit (`1N58190`) or a long word (`2n3904_avalanche`) is another part. Queries under four characters have no fallback.
3. Validated models (`works`, `converted`) beat the rest, then the lower level. If what is left differs only by output voltage (`AMS1117-*`, `LM1117_N_*`) the answer is the list (`needsChoice`, `candidates`, `message`), never a guess. Otherwise the best entry (maker known, shortest name) is used and the answer names it (`matchedBy`) with the others (`alsoMatched`).

## Placement from the library

`placementOf` (`ui/src/panels/model/ModelDialog.tsx`): a fitted record gives the device type, variant and pin map. A subcircuit without a fit is mapped onto the device by pin names (`ui/src/panels/library/pinroles.ts`: in+/in−/out/v+/v−, D/G/S, C/B/E, A/K, IN/OUT/GND, the 555 pins) or, when the names do not give a one-to-one match, drawn as an IC box (`subckt`, `p.pinout` from the subcircuit's own pins: supplies on top, grounds at the bottom, outputs right) with identity pin order; a fit that drops a supply / input pin (series references' VIN) also gives the IC box; a 2-pin shunt reference fitted onto the 3-pin TL431 symbol uses the 2-pin symbol. A toast says when a part has no live view (Simulate only), is encrypted, broken or incomplete. `.bspart` values and package pin maps apply to that `.bspart` only, never to a catalog model of the same name. `tools/qa/library-place.mjs` places a seeded sample of every kind plus named parts and checks type, pin count, pin map, model reference and page errors (213 placements, 0 problems).

## Fit sanity

`pool::sanitize_fit` (applied when a fit is written and by `reshard` to stored records) keeps fitted parameters physical: op-amp slew above 1e11 V/s capped (HA5004 measured 3e242 V/s: the macromodel has no slew limit), slew below 100 V/s, GBW outside 10 Hz-100 GHz, |Vos| above 50 mV and Iq outside 0-1 A dropped (engine default), and an "op-amp" with an open-loop gain below 100 (INA122: 5, a fixed-gain amplifier) loses its fit (`accurate-only`, placed with its own pins). `note` lists what was changed.

## Accurate-path smoke (`bspice models smoke`)

Places sampled validated models (works / converted) of every kind the way the library does (fit type + pin map, else IC box) and runs each in a small working circuit through `simulate_accurate` (`.op`, one process per model, 60 s timeout): diode forward bias, BJT / MOSFET / JFET switch, op-amp unity buffer at ±5 V, comparator with pull-up, LDO into 1 kΩ, shunt reference from 2.2 kΩ, IC box with every pin on 1 MΩ. The operating point must be finite and inside a per-kind window. Each model's process gets the parent's catalog, so `BSPICE_MODELS` resolves the model files there too, and a run with nothing to sample says why and exits 1.

## Known gaps (measured) and requests

- **Remaining exact-class deviations** (92 of 45,642 exact cards, measured 2026-10-18): engine Newton failures in the diode reverse bench close to BV (RFUH25*, PMBD6050, DI_GBU402), a singular internal anode node with tiny-RS schottkys (PMEG2010EA), 1e-6-class breakdown-knee differences (zener 1N5259B, D23223, SBR1U150SA), BJT KSC2690A (≈3e-4 in Vbe at high Ic), VDMOS BSS129 (ngspice 0 A in the transfer bench, ours 1.15 A) and FDS6930A (KP=0 rejected by the engine; ngspice accepts it). Each one's `engine.at` names the bench point.
- **approx diodes/BJTs/VDMOS** need: PSpice IBVL/NBVL (1,742 zener/LED cards; ngspice ignores them too, so they match ngspice on the benches), BJT PTF (968 cards; the DC benches cannot see it), Kull quasi-saturation (756 cards, these really differ from ngspice in the output bench), diode VP (80), diode LEVEL 3 (3).
- **JFET**: still the level-1 subset (RD/RS, ISR, gate caps missing): ≈ 5.9 k JFET cards stay `approx` until the engine JFET is full ngspice.
- LTspice PHASEDET and PSpice RAM/ROM and PLD (JEDEC fuse file) U-devices are still E_MODEL in the converter; PSpice ADC(n) converts continuously (no CNVRT sampling, STAT low). PSpice OPTIONAL supply pins connected explicitly on an X card are dropped, so a hierarchical CD4000 part runs at the default 5 V supply.
- LTspice's SCHMITT equations are undocumented, and so are the OTA's Epsilon shape and noise; those conversions are approximations and are marked as such in `rules` (the OTA's current limits and clamp follow LTwiki's equations). The digital A-devices follow the documented pins and parameters (Td, Vhigh, Vlow, Ref, Rout, Trise, Tfall, Tau, Cout).

## Numbers

The shipped catalog lists 160,784 vendor models (1.0.0, 28 November 2026; `bspice models stats` prints the total), each one run before it was listed. A model that cannot run in any engine is not in the app: the retired ones and the reason for each are in `library/broken`. `bspice models validate`, `check` and `smoke` print the current counts for the catalog on your machine.
