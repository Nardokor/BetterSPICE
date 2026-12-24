# Importing KiCad, EasyEDA Pro, LTspice, Altium and Multisim schematics and SPICE netlists

`crates/bs-import` turns a KiCad, EasyEDA Pro, LTspice, Altium Designer or Multisim schematic, or a SPICE netlist, into a BetterSPICE
`.bsc` circuit plus an import report. The drawing is kept, so the circuit renders on our canvas with live voltage and current overlays.
Every symbol is matched to a BetterSPICE device type with an explicit pin map, and the SPICE models the
project references are carried over.

| Source | File | Reader |
|---|---|---|
| KiCad 6, 7, 8, 9, 10 | `.kicad_sch` (root; sub-sheets are read from the same folder), `.kicad_pro`, or a `.zip` of the project folder | `kicad.rs` |
| EasyEDA Pro V2 | `.epro` (zip: `project.json`, `SHEET/*/*.esch`, `SYMBOL/*.esym`) | `easyeda.rs` |
| EasyEDA Pro local project | `.eprj`, `.eprj2` (V3) (SQLite; pages and symbols are base64+gzip JSON lines) | `easyeda.rs` + `sqlite.rs` (pure Rust, read-only) |
| EasyEDA / JLCEDA Pro V3 | `.epro2` (zip: `project2.json`, `.epru` append-only logs) | `easyeda_v3.rs` (replays the log, then shares the V2 reader) |
| LTspice IV, XVII, 24-26 | `.asc` (UTF-8, Latin-1 or UTF-16), or a `.zip` of the project folder | `ltspice.rs` |
| Altium Designer | `.SchDoc` (binary or ASCII), `.PrjPcb` with its sheets next to it, or a `.zip` of the project folder | `altium.rs` + `cfb.rs` (compound-document reader, pure Rust) |
| Multisim 11, 12, 13, 14 (NI Circuit Design Suite) | `.ms11` .. `.ms14` (compressed Electronics Workbench XML), or the same XML uncompressed | `multisim.rs` + `dcl.rs`, drawn by `layout.rs` |
| SPICE netlist (ngspice, Multisim's exported netlist, LTspice `.net`, PSpice-style decks) | `.cir`, `.net`, `.sp`, `.spi`, `.spice`, `.ckt`, `.cki` | `spice.rs`, drawn by `layout.rs` |

KiCad 5 `.sch` files are not read. Open them in KiCad 6 or newer and save once.

**A maker's model file is not a schematic.** An `.asy` symbol, a `.lib` / `.mod` / `.sub` / `.cir` model file and a zip of a model and its symbol are refused by `bspice import` with the one command that reads them: `{file} is an LTspice symbol, not a schematic ... Import it with the model file: bspice models import <model.lib> <symbol.asy>`, `{file} is a SPICE model file, not a schematic. Import it with bspice models import <file>`, or `{zip} holds a SPICE model and its symbol, not a schematic. Import it with bspice models import {zip}`. A zip that also holds a schematic, or a model that a netlist defines on its own card, imports as before. docs/MODELS.md, "Import a model file (one step)".

## SPICE netlists

A netlist has no drawing, so `spice.rs` maps every element to a part and `layout.rs` draws the schematic.

- **Reading**, as ngspice reads a deck: the first line is the title; `+` continues a line, also when a comment or a blank
  line sits between the card and its continuation line; `*` starts a comment line,
  `;`, ` $` and `//` an inline comment; names are case-insensitive; `0` and `gnd` are ground; nothing after the deck's
  own `.end` is read. Numbers take the SPICE scale letters (`1k`, `4.7u`, `1meg`, `10mil`; `M` is milli) and any unit
  after them (`5V`, `10kohm`). Digits right after a scale letter are decimals, as in ngspice: `4k7` is 4.7 k, `3m3` is
  3.3 m, `2R2` is 2.2 (checked against ngspice).
- `.param` values and `{expressions}` / `'expressions'` are evaluated (+ - * / ^ **, sqrt, exp, log, ln, log10, abs,
  sin, cos, tan, atan, sinh, cosh, tanh, floor, ceil, int, round, sgn, pow, min, max, pi).
- `.include`, `.inc` and `.lib file [section]` read files next to the netlist (or in the imported `.zip`: a `.zip` that holds a
  netlist, or a Multisim design, and its model files imports the netlist). A path that leaves the netlist's folder
  (absolute, a drive, `..`) is never read: only its file name is looked up next to the netlist, and the import report names the file.
- `.model` cards and `.subckt` definitions travel with the parts that use them (`p.modelText`).
- `.tran`, `.ac` (dec / oct / lin), `.dc` (the first source) and `.op` fill the circuit's analysis setup (`sim.simulate`;
  `sim.ac` with the source that has an `ac` value; `sim.dc`; `sim.op`; `sim.analysis` is the first one). `.control`
  blocks, `.ic`, `.nodeset`, `.options`, `.temp`, `.func`, `.meas` and output directives are not carried over; the
  report names each one.

| Element | BetterSPICE part |
|---|---|
| `R`, `C`, `L` (value, `{expr}`, `m=`, `tc1` / `tc2` / `tc=`, `ic=`) | `res`, `cap`, `ind` |
| `K` coupling exactly two inductors | `xfmr` (`lp` = L1, `ratio` = sqrt(L2 / L1), `k`) |
| `V`, `I` (a current source drives from n+ to n-, so the current leaves n-: the pins are swapped to ours): `dc`, `ac mag phase`, `sin`, `pulse`, `pwl` (`r=`, `td=`, inside the parentheses or after), `exp`, `sffm`, `am` | `vdc` / `idc`, `vsin` / `isin` (`wave` exp / sffm / am), `vpulse`, `vpwl`, with `ac_mag` / `ac_phase`. A pulse current source becomes a square-wave current generator (approximated) |
| `D`, `Q`, `M`, `J` with a `.model` | `diode` (`led` for an LED model, the `zener` variant when BV < 100 V), `npn` / `pnp`, `nmos` / `pmos` (`4pin` when the bulk is not the source, `power` for VDMOS), `njf` / `pjf`, with `p.model`, `p.modelText` and the card's numbers for the live view; `area`, MOS `l` / `w`. A BSIM-level MOSFET is approximated (the live view runs level 1) |
| `E`, `G` (a gain or POLY(1..4)) | `vcvs`, `vccs` (`poly`, variants `poly2` .. `poly4`) |
| `F`, `H` | `cccs`, `ccvs`. A 0 V source used only as their ammeter becomes the sense port; any other source keeps its place and gets the sense port in series with it |
| `S` | `vswitch` (approximated: BetterSPICE's switch turns on smoothly between `voff` and `von`) |
| `T` (lossless) | `tline` (`z0`, `td`, or `f` and `nl`) |
| `X` | a `subckt` box with the definition in `p.modelText`; instance `params:` make a copy of the definition with those defaults. A name defined nowhere stays `p.model` (Simulate searches the model libraries) |
| `B`, `E` / `G` with `VALUE` / `TABLE` / `LAPLACE`, `W` (with its control source), `A` (XSPICE), lossy lines, three or more coupled inductors, R / C / L whose value uses V(), I() or time | a `subckt` block holding the lines as written: Simulate runs them exactly; the report lists them as approximated because the live view does not |

Every element is in the report: matched, approximated (with what was approximated), placed as a box, or not imported
with the reason.

### Drawing (`layout.rs`)

- Parts get BetterSPICE's own symbols, two-pin parts 4 units long. Sources stand with + up, a part with a pin on ground
  stands with that pin down, a part on a supply rail with that pin up, PNP and P-channel parts with the emitter or
  source up.
- Netlists: sources go in the first column and every other part one column right of the parts that feed it; rows by
  barycentre; then a deterministic annealing on wire length, wire crossings, lying series parts, supplies up and
  grounds down. Multisim: each part where its symbol was, scaled to our grid, turned to match the source pins, pulled
  apart where our symbols would overlap.
- Wires come from a maze router on the grid: a wire leaves a pin along the pin's direction, never enters a part body
  (with one unit of clearance), never runs along or bends on another net's wire, never touches another net's pin,
  and crosses other wires only straight through. Each grounded pin gets its own ground symbol, as close below it as
  there is room. A net that finds no path gets a pair of net labels, and a warning names the nets still without a wire.
  A netlist deck is routed once; a Multisim design whose symbols still overlap after the pull-apart is drawn again on
  a wider sheet. The router keeps its search state in dense arrays, 12 bytes a state up to 12 M states (144 MB), and
  falls back to hash maps above that. Both searches pop the same states and find the same wires. The dense state
  arrays made four of the medium netlists in `tools/netlist-golden` import 2.34x to 2.63x faster, and the raised
  state cap with the single attempt took the four heaviest decks from 78-251 s to 33-50 s: counters-and-registers
  119.2 s to 49.8 s, gate-level-logic 78.3 s to 32.9 s, filters 171.3 s to 35.4 s, discrete-data-converters 251.2 s
  to 40.9 s.
- Nets with a name in the source (not a bare node number) get a label.

## Multisim

- **Container.** The file starts with `MSMCompressedElectronicsWorkbenchXML` (or `CompressedElectronicsWorkbenchXML`),
  then a little-endian u64 total size, then blocks of { u32 size, u32 compressed size, PKWARE DCL implode data } of at
  most 900,000 bytes. `dcl.rs` is a port of the explode algorithm of Mark Adler's `blast.c` (zlib licence). The payload
  is XML with attributes only; strings are `&ASC<text>` or `&UNI<text>` with `_uc<n><n x 4 hex digits>` escapes.
- **Circuit.** Read from Multisim's own circuit model (`CiComponent`, `CiPort`, `CiNode`), so the nets are Multisim's.
  Each component's SPICE template (`r%p %t1 %t2 #1`, `q%p %tC %tB %tE %m`) is expanded the way Multisim netlists it
  (`%p` reference, `%t<port>` node, `#k` parameter, `<expr>`, `%v<k>?a%v:b%v;`, `%S<k>`, `%m` model) and read by the
  SPICE reader, so values, models and pin order are Multisim's. Models (`.MODEL`, `.SUBCKT`) come from the file.
- **Drawing.** Each part sits where its Multisim symbol was, turned to match the source pins, and is wired by
  `layout.rs`.
- **Probes and readings.** Every Multisim measurement probe becomes a voltage probe on its net, and the reading
  Multisim saved with the file (`V`, `V(dc)`, `I` ...) goes into the report as `sourceReadings`.

| Multisim | BetterSPICE |
|---|---|
| Virtual and real R, C, L; manufacturer resistors; rated R / C / L | `res`, `cap`, `ind` |
| DC, AC, pulse and PWL sources; VCC / VDD / VEE supply symbols (one source per supply net) | `vdc`, `vsin` (AC_POWER: the RMS value × √2), `vpulse`, `vpwl` |
| Diodes, BJTs, JFETs, MOSFETs with `.MODEL` cards | `diode`, `npn` / `pnp`, `njf` / `pjf`, `nmos` / `pmos` with the card |
| Op-amps (741, OP37, ...), and FETs, diodes and LEDs with `.SUBCKT` models | `opamp` (5 pin), `njf`, `nmos`, `diode`, `led` with the subcircuit in `p.modelText` and `p.pinmap`: Simulate runs Multisim's model; the live view runs the generic part (op-amp gain, GBW, slew rate and output resistance from the model's header) |
| 3-terminal virtual op-amp, transformers, ideal diodes, 555 and other subcircuit parts | a `subckt` with Multisim's model (the instance's parameters applied) |
| Controlled sources (VCVS, VCCS, CCCS, CCVS) | `vcvs`, `vccs`, `cccs`, `ccvs` |
| Potentiometer, variable R / C / L, interactive DC voltage / current | `pot`, `res` / `cap` / `ind`, `vdc` / `idc` at the setting saved in the file |
| Switches (SPST, SPDT, push buttons) | `sw` in the default position (Multisim does not save the key position) |
| LEDs | `led` with Multisim's diode model and colour |
| Lamp `12V_10W` | `lamp` rated 12 V 10 W (approximated: our filament warms up) |
| Ammeter; multimeter on A | `vdc` 0 V (an ideal ammeter) |
| Voltmeter | `res` 10 MΩ and a voltage probe (approximated) |
| Function generator | `vsin`, `vsquare` or a triangle `vfunc` with its frequency, amplitude (peak), offset and duty; an open common terminal is ground |
| Oscilloscope, multimeter on V | voltage probes on the inputs; the oscilloscope's time base sets the transient stop time (10 divisions) |
| Bode plotter | the AC analysis setup (its frequency range and the source on its input) and a probe on its output |
| Ideal gates AND2, OR2, NAND2, NOR2, XOR2, NOT | `and`, `or`, `nand`, `nor`, `xor`, `not` (approximated: 5 V logic) |
| Other digital parts (74xx, flip-flops: XSPICE models that rely on Multisim's own analog-digital bridges) | a box, not simulated |
| Other instruments, NI ELVIS / myDAQ panels | not imported, listed with the reason |

Not read: Multisim 10 and older (`.ms10`, `.ms9`, `.msm` keep the circuit in a binary MFC archive: open the file in
Multisim 11 or newer and save, or export a SPICE netlist); Multisim Live downloads (`.msjs`: no sample file was
available to build a reader from; Live's Export > NI Multisim 14 gives a `.ms14`, which is read); hierarchical blocks
and subcircuits on other sheets.

**Checked:** 237 Multisim files (11.0 to 14.3, from MIT-licensed course and example collections) all unpack and import
with no import-check error. The operating point of the imported circuits matches the probe readings Multisim saved
in the files (see the agent report for the table); two of them are in `tests/fixtures/multisim` (MIT, NOTICE there) and
`cargo test -p bs-import --test netlist_multisim` compares them on every run.

## Altium Designer

- **Files.** A `.SchDoc` on its own (sheets that its sheet symbols open are read from the same folder), a `.PrjPcb`
  (every `.SchDoc` the project lists, from the folder of the project file or its sub-folders), or a `.zip` of the
  project folder (the `.PrjPcb` in it, else every `.SchDoc`). Binary `.SchDoc` files are OLE compound documents; their
  `FileHeader` stream holds the records. The ASCII form (`|RECORD=...` lines) is read too.
- **Records read.** Components (1) with their pins (2), designator (34), parameters (41) and models (44 / 45 / 46 /
  47 / 48); power ports (17), ports (18), net labels (25), wires (27), buses (26) and bus entries (37), junctions (29),
  no-ERC marks (22), sheet symbols (15) with their entries (16), name (32) and file (33). Page drawing: lines, polylines,
  polygons, rectangles, arcs, ellipses, text and text frames (4, 6, 7, 8, 10 to 14, 28, 209), and the page frame from the
  sheet size (31). Parts' own drawings are not copied: our symbols are placed on the source pins.
- **Geometry.** One Altium unit is 10 mil; 5 units make one grid unit (50 mil). Coordinates are y-up and are flipped
  against the page height. The `_FRAC` parts (1/100000 unit) are kept, so off-grid points pick a finer grid as KiCad's
  do. A pin's connection point is its free end: `LOCATION` (where it meets the body) plus `PINLENGTH` in the direction of
  the pin's orientation (`PINCONGLOMERATE` bits 0-1: right, up, left, down). The `.SchDoc` stores pins already rotated
  and mirrored, so the part's own orientation only picks the side of the body.
- **Parts with several parts (units).** Each placed part is its own record with `CURRENTPARTID`; only its pins are
  placed (and pins of part 0, shared by all). Pins of another display mode (`OWNERPARTDISPLAYMODE`) are skipped.
- **Nets.**
  - Wire ends, pins, junctions, net labels, power ports and port ends on the same point connect, and so does any of
    them on the inside of a wire (Altium adds the junction). Wires that only cross do not.
  - Power ports join by name everywhere (strict hierarchical: per sheet). Hidden pins with a hidden net name join that
    net, as Altium's hidden pins are global. Hidden pins without one are left out.
  - The project's net identifier scope (`HierarchyMode` in the `.PrjPcb`: 0 automatic, 1 flat, 2 hierarchical,
    3 global, 4 strict hierarchical) decides the rest. Automatic picks hierarchical when a top sheet has sheet
    entries, else flat when there are ports, else global, as Altium does. Hierarchical: ports join the sheet entry of
    the same name on the parent sheet and the net labels of their own sheet; net labels stay on their sheet. Flat:
    ports join everywhere, net labels stay on their sheet. Global: both join everywhere. Codes 0 and 2 were seen in
    real projects; 1, 3 and 4 follow the order of Altium's options dialog and were not seen in a sample.
  - A port connects at whichever end touches the circuit; the label is placed there.
  - A project with several top sheets (a flat project) gets an overview page with one box per sheet; each sheet keeps
    its own nets.
  - A sheet used by more than one sheet symbol is imported once per use, and its parts take the sheet symbol's name
    (`R1_BB1`), like Altium's default channel designators.
- **Values and part data.** The value is the `Value` parameter, else `Comment`, with `=Name` references resolved. A
  parameter whose text is its own name (`Value` = "Value") is an empty placeholder and is dropped. Every parameter is
  kept in `src` (manufacturer, part numbers, supplier fields). The footprint is the current PCB model. A vault part,
  whose library reference is a hash, is named by its manufacturer part number.
- **Simulation models.** A part's current `SIM` model becomes the fields the matcher reads: the SPICE prefix, the model
  name (not for Altium's generic `RESISTOR`, `CAP`, `NMOS`...), and the pin map: schematic pin (record 47 `DESINTF`) to
  model pin (`DESIMP0`), put in SPICE node order by the model's netlist template (`@DESIGNATOR %1 %2 %3 %3 @MODEL`).
  A model made of several elements (the potentiometer's two resistors) is left to the part rules.
- **Matching.** Altium parts go through the same matcher as KiCad and EasyEDA parts (rules by library name, value,
  part number, reference prefix and pin names, and the package tables). Resistors, capacitors, inductors, diodes, LEDs,
  transistors, MOSFETs, op-amps, comparators, regulators, logic gates, connectors and switches are recognised. Two-pin
  parts numbered 0 and 1 (some Altium libraries) are read as pins 1 and 2. ICs without a model (MCUs, PHYs, hubs)
  are boxes with every pin kept, as on the KiCad path. Net ties (`COMPONENTKIND` 3 / 4) become net ties; mechanical and
  graphical parts without pins are skipped.
- **Not imported yet:**
  - Signal harnesses (Altium 14+ `Additional` stream records 215-218) are drawn as lines; the nets they carry between
    sheets are not joined (a warning names them).
  - Repeated sheet symbols (`Repeat(...)`, multi-channel) are imported once, with a warning.
  - `.SchLib` / `.IntLib` libraries and the project's annotation file (physical designators) are not read.
- **Checked against the boards.** `altium_oracle` and `cargo test -p bs-import --test altium` compare every pin's net
  with the pad nets of the `.PcbDoc` the schematic was laid out on (read with `altium::pcbdoc_pad_nets`, an independent
  reference). 13 open-hardware projects (MIT and Apache licensed, 1 to 13 sheets, up to 215 parts) agree on all
  2,528 pins they share with their boards, with no import-check error. Three more projects differ for reasons outside
  the importer: one board is out of step with its schematic (the schematic ties a regulator's enable to its input, the
  board does not), one project holds two boards with the same designators, and one uses repeated channels and
  harnesses. The two committed fixtures (`tests/fixtures/altium`, a buck converter and a four-sheet debugger, MIT) run
  in every test pass. The biggest sample (a USB 3.2 hub, 7 sheets, 182 parts) imports in about 1 s in a debug build.

## LTspice

- **Symbols:** pin positions come from the `.asy` files next to the schematic first, then the installed LTspice
  library (`%LOCALAPPDATA%/LTspice/lib/sym`, `Documents/LTspiceXVII/lib/sym`, macOS
  `~/Library/Application Support/LTspice/lib/sym`, or `BSPICE_LTSPICE_LIB`; `BSPICE_LTSPICE_LIB=none` reads no
  library), then our own table of LTspice's 104 standard symbols (root folder, Misc, opamp, opamp2, UniversalOpAmp*:
  pin positions, SPICE order, prefix and default values, `src/ltspice_std_table.rs`, written by
  `tools/import/ltspice_std_table.py`), so an ordinary `.asc` imports in the web app and without LTspice. A part drawn
  from the table gets a plain box. A symbol found nowhere (a vendor or custom symbol) is reported and left out.
- **Orientation:** R0, R90, R180 and R270 rotate clockwise; M0, M90, M180 and M270 rotate first and then mirror
  left to right.
- **Nets:** `FLAG name` joins every flag of that name, and `0` is ground. A `Misc\jumper` joins its two pins.
- **Hierarchical blocks:** a symbol whose `.asy` is `SymbolType BLOCK` and whose `.asc` is next to the top sheet (or in
  the imported `.zip`) becomes a sub-sheet. Its `IOPIN` ports join the block's pins by name, blocks inside it are read
  the same way, and its other flags stay local to the sheet (`0` and `$G_` names are global). The parts of a block are
  named `<ref>_<block path>` (`R1_X1`, `R1_X1_X5`). A block that uses its own sheet, directly or through another
  block, or whose sheet is missing, stays a box with a warning.
- **A `.zip` project:** the root is the `.asc` no other `.asc` places as a hierarchical block. The other `.asc` files
  are read as sheets, and `--schematic` imports one on its own by file name or stem. If several `.asc` files place no
  block, the one that places blocks (a top sheet) is imported and the others are listed in a warning.
- **Drawing:** the source wires are kept point for point.
  - Two-pin parts use BetterSPICE's symbols, which stretch to the source pin distance.
  - Multi-pin parts (transistors, op-amps, vendor ICs) take their LTspice drawing as a symbol of their own (`symbols` in
    the `.bsc`, `lt-<name>`), with the pins exactly on the source points. No connecting stubs or `~` labels are needed.
  - Every `FLAG 0` becomes a ground symbol at its own spot.
- **Terminals:** every primitive gets `Sim.Pins` in LTspice's SPICE order (C B E, D G S, A K), so no terminal is
  swapped. `ltspice_terminals_in_spice_order` checks 208 parts of the examples.
- **Models:** each part gets the simulation fields its SPICE prefix implies (R C L D Q M J V I E G S X).
  - A `.model` written on the schematic travels in the part as `p.modelText`. A card split with `+` continuation lines
    is read whole, also when a comment or a blank line text sits between the card and its continuation line.
  - A model in an `.include` / `.lib` next to the schematic keeps that file as `p.lib`.
  - Otherwise `p.lib` is the file LTspice itself reads: `cmp/standard.dio`, `.bjt`, `.mos` or `.jft`, or the
    symbol's `ModelFile` / `SpiceModel` under `sub/`, such as `sub/LTC.lib` for an LT1001. Simulate finds it in
    the installed LTspice library or the BetterSPICE model library.
  - Value-only defaults (`D`, `NPN`) run on the device defaults.
  - For D, Q, M, J, S and Z parts the Value is a model name, never a number: `6.3V` is the model of a diode when the
    schematic defines it. `N  10` is the model `N` with area 10; the area goes on as `p.area`.
    The size of a MOSFET (`l=2u w=200u` in Value2 or a SPICE line) goes on as `p.l`, `p.w` and so on, `m` as `p.mult`.
  - A transistor takes LTspice's saturation current 1e-16 A when its card does not set `IS` (the live engine's own
    default is 1e-14 A).
  - A value of three digits on R, C or L is the number it says (`200` is 200, not the EIA code 20).
  - An `X` part, also on a transistor or diode symbol (`X§Q1 ... MRF901`, `Pulse1_12V`), is a `subckt` part with
    `p.model`, `p.lib` (the symbol's `ModelFile`, or the `SpiceModel` file, under `sub/`) and the pin map in SPICE
    order. This holds for LT1001 and the UniversalOpAmp levels (`level1` .. `level5`, file `UniversalOpAmpN.lib`).
    Instance parameters (`Avol=1Meg`) are not passed on; the subcircuit's own defaults apply.
  - The report names a model file that is encrypted (`<Binary File>`), missing, or lacks the subcircuit, and a model
    that uses LTspice's OTA device (Simulate converts it, approximately).
  - LTspice's built-in IGBT (`Z`, model `NIGBT`) keeps its model name and card as a `subckt` part. ngspice has no such
    device, so the report says it cannot be simulated outside LTspice.
  - Only the model-less `opamp` / `opamp2` symbols become the built-in op-amp.
- **Not imported yet:**
  - LTspice's digital A-devices (gates, flip-flops) are placed as boxes.
- **Checked against a reference:** LTspice's own netlist of `astable.asc`, run in ngspice with the same 2N3904 card,
  and the imported circuit exported and run the same way give the same 907.1 Hz / 886.1 Hz and 4.903 V peak to peak.
- **Checked, models:** `ltspice_models_match_ltspice_netlists` compares the model of every D, Q, M, J, S, Z and X
  element in LTspice's own netlists of the 61 examples (224 elements) with the imported part's `p.model`: all the same.
  LM78XX, BandGaps and Howland run with `bspice tran` and match LTspice's netlist run in ngspice (LM78XX output within
  4e-5 V, BandGaps within 1e-13 V, Howland load current within 4e-8 A).
- **Checked:** all 61 schematics of LTspice's `examples/Educational` give the same pin-to-net membership as
  LTspice's own netlist (`cargo test -p bs-import --test ltspice`, with the netlists in
  `D:/BetterSPICE-temp/ltimport/ex` or `BSPICE_LTSPICE_NETS`).
- **Checked, hierarchy:** the two-level fixture (`tests/fixtures/ltspice-hier`) gives the same pin-to-net membership as
  its reference netlist `hier.net` in LTspice's netlist format, from the folder and from a flat `.zip`. The `.zip`
  project fixture gives the same membership as LTspice 26.1's own netlist of `top.asc` (`top.net`).

## How to run it

| Where | Call |
|---|---|
| CLI | `bspice import <file.kicad_sch\|.kicad_pro\|.asc\|.SchDoc\|.PrjPcb\|.zip\|.epro\|.epro2\|.eprj\|.eprj2\|.ms11 to .ms14\|.cir\|.net\|.sp> [--out x.bsc] [--report r.json] [--no-supplies] [--flat] [--schematic <name>]` (`--schematic` picks one schematic of an EasyEDA project that holds several, by name or id) prints the summary, unmatched parts and errors, then writes the `.bsc`. Exit code is 1 when the import check found an error. |
| Desktop app | Tauri command `import_file({ path })` or `import_file({ name, bytes })`, with optional `options: { flat, addSupplies }`. It resolves to `{ doc, report, diags }` (`src-tauri/src/import.rs`). |
| Browser / WASM | `importFile(bytes, name, optionsJson?)` from `crates/bs-wasm`. It returns `{ doc, report, diags }` and throws `ImportError` with `.diags`. For multi-sheet KiCad projects, pass a `.zip` of the folder. |
| UI | `ui/src/import/index.ts`: `importFile(file \| {name, bytes, path?}, options?)` returns `{ doc, name, report, diags }`. It calls the Tauri command in the desktop app and WASM in a plain browser. File > Import (AG3) calls it. |
| Rust | `bs_import::import(name, bytes, &files, &Options)`. `files` is a `DirFiles { root }` or a `MemFiles` and is used to find sub-sheets. |

## Pipeline

```
reader (KiCad S-expressions | EasyEDA JSON lines | V3 log replay)
  -> neutral schematic (ir.rs: sheets, placed symbol units with transformed pins, wires, labels, buses, graphics)
  -> geometric netlist (netlist.rs, union-find)
  -> matching (matcher.rs + pinouts.rs: device type, variant, parameters, pin map, confidence, rule)
  -> emission (emit.rs: .bsc with the source geometry, our symbols placed on the source pins, stubs)
  -> check (check.rs: flatten like the editor and compare every device pin's net with the source netlist)
  -> report (report.rs: JSON + text summary)
```

### Geometry and the grid

- KiCad units are mm. One BetterSPICE grid unit is 1.27 mm (50 mil), so KiCad's default grid lands on ours 1:1.
  If any connection point is off that grid, the importer picks the coarsest exact grid from 1.27 / 0.635 /
  0.254 / 0.127 mm, so no two points ever merge by rounding. The choice is recorded in `import.gridMm`.
- EasyEDA units are 10 mil, so 5 EasyEDA units make one grid unit. V2 coordinates are y-up and are flipped.
  V3 coordinates are y-down.
- KiCad pin transform: library coordinates are y-up. A pin at library (x, y) on a symbol at (X, Y), rotated
  r degrees counter-clockwise and mirrored, lands at `(X, Y) + flipY(mirror(rotate_r(x, y)))`. Rotation comes
  first, then the mirror (`x` flips vertically, `y` horizontally). This was verified against `kicad-cli`.
- EasyEDA pin transform: rotate counter-clockwise by the component rotation, then mirror horizontally.
  This was verified against the PCB pad nets.
- Each sheet instance becomes its own document, in its own coordinates.
  - KiCad hierarchy becomes `sheets` with the child embedded as `doc`, the sheet pins kept on the box, and
    hierarchical labels emitted as `ports` (plus a local label of the same name, because KiCad joins them).
  - EasyEDA pages sit side by side in one document, because EasyEDA net names join across all pages of a
    schematic.
- Drawing is kept in `graphics`: text, polylines, rectangles, circles, arcs, buses and bus entries, the page
  frame and the title block (KiCad), and page captions (EasyEDA).

### Connectivity rules (KiCad semantics, checked against `kicad-cli`)

- Wire endpoints, pins, labels and junctions on the same point connect.
- A wire endpoint, junction, pin or label that lies inside another wire also connects to it (T-connections).
- Local labels join on their sheet instance. Global labels and power symbols join everywhere.
- Hierarchical labels join both the matching sheet pin on the parent and the local labels of the same name on
  their own sheet.
- A hierarchical label on the root sheet behaves as a global label.
- Power symbols name their net:
  - files older than KiCad 8 (file version < 20231120) use the hidden power-input pin name;
  - KiCad 8 and later use the Value field.
  - `PWR_FLAG` and other power symbols without a power-input pin are ERC markers, not nets.
- Hidden power-input pins on ordinary symbols join the global net named after the pin.
- Buses:
  - `D[0..7]`, `NAME{A B C[0..3]}` and bus aliases (in the file or in `.kicad_pro`) expand to member nets.
  - Every bus-named label, sheet pin and hierarchical label on one bus (by bus geometry) is matched member by
    member, by index, against the bus's driver. The driver is a local or global label, else a hierarchical
    label, else a sheet pin; ties go to the alphabetically first name.
  - On a bus driven only by sheet pins, the members are private to that bus; they join same-named local labels
    on that sheet when such labels exist.
  - A bus label or pin that is not on any bus wire joins by name.
- KiCad names such as `{slash}` are unescaped.
- EasyEDA: every wire carries its net name in a `NET` attribute. Names are case-insensitive. Net ports
  (symbol type 19) and power ports (type 18) are global by name. "Short" symbols (type 22) join their two nets.
  A visible `NET` attribute becomes a label on the nearest point of the wire.

## Matching (symbol to device)

Components are grouped by reference across all placed units (and sheets). Rules are tried in order:

1. **Simulation fields from the project.**
   - KiCad `Sim.Device`, `Sim.Type`, `Sim.Pins`, `Sim.Params`, `Sim.Library`, `Sim.Name`.
   - Legacy `Spice_Primitive`, `Spice_Model`, `Spice_Node_Sequence`, `Spice_Lib_File`.
   - Sources become `vdc` / `vsin` / `vpulse` / `vpwl` / `idc` / `isin` with their parameters, for example
     `dc=5`, `ampl=1 f=1k`, `pulse(0 5 0 1n 1n 5u 10u)` or `dc 12`.
   - `R`, `C` and `L` take their values. D, NPN/PNP, NMOS/PMOS/VDMOS and JFETs map with `Sim.Pins`
     (symbol pin = model pin).
   - `SUBCKT` / `SPICE` parts become `subckt` with `p.model`, `p.lib` and `p.pinmap` (entry k is the
     subcircuit node of our pin k). KiCad `Sim.Pins` names the model pin by its name on the `.subckt` line, else by its
     position, so the library is read, only from the project folder. LTspice gives the position (`SpiceOrder`). When
     the library cannot be read, a map of numbers alone is taken by position. A map that cannot be resolved connects no
     pin. Both give `W_IMPORT_PIN`. A library model on a primitive (for example a diode) is kept in `p.model` / `p.lib`.
2. **Package tables** from `ui/public/catalog/pinouts.json` (AG7; docs/PINOUTS.md).
   - Rows match by symbol, value / MPN / LCSC name, footprint and unit count, and give pin number to our pin.
   - Per-unit roles (`A:out`) are supported for dual and quad parts. `$k` takes the k-th letter of the symbol
     name (`Device:Q_NPN_BCE`). `pin k = <type> pin k` maps package order to our order.
   - Rows marked `verify` are used only when the pin names do not decide. A row is rejected when a pin's name
     contradicts it: names win.
3. **Library / name / part-number rules**, for example:
   - Passives: `Device:R/C/L`, ferrite beads, fuses / PPTC, potentiometers, resistor arrays, polarized
     capacitors, crystals (2- and 4-pin), oscillators, batteries, jumpers, net ties.
   - Diodes: rectifier, signal, Schottky, zener (with Vz from the name), TVS and bidirectional TVS, LEDs with
     colour, RGB LEDs, WS2812, dual diodes (BAV99, BAT54S/A/C, ...), ESD / TVS arrays.
   - Transistors: BJTs (PNP and Darlington detection, pre-biased), MOSFETs (N/P from the description or part
     family, small-signal vs power), dual MOSFETs with G1/D1/S1 pins, JFETs, IGBTs.
   - Analog: op-amps and comparators per unit or per channel tag (`1IN+`, `IN2-`, `OUTA`), with shared supply
     pins; 555; TL431-class shunt references; LDOs (fixed3 / adj3 / en5 / en_pg / ams1117, with `vset` from the
     part number).
   - Power and interface: load switches, buck / boost ICs, half-bridge gate drivers, optocouplers, solid-state
     relays, relays by pin names (A1/A2/COM/NO/NC).
   - Logic: 74xx / 4000 / 74xGxx gates per unit, with the supply pins and tri-state buffers.
   - Connectors and other: level translators (1T45), CAN and RS-485 transceivers, current-sense amplifiers,
     switches (push, SPDT, tactile with paired pins, DIP), connectors (1xN / 2xN by pin number, USB-C,
     micro-USB, otherwise a pass-through box), test points, mounting holes.
4. **Reference prefix + value**, used when the library is unknown (EasyEDA uses U for everything).
   - A two-pin part whose value ends in H, F or Ω becomes an inductor, capacitor or resistor.
   - R / C / L / D / Q / SW / J / F / Y / BT / FB / TP / JP prefixes select the family.
   - Values: `4k7`, `0.1uF,16V_0402`, `100V 100uF` (ratings skipped), EIA codes (`104`), and values encoded in
     the part number (Samsung CL, Murata GRM, Yageo CC / RC, Uniroyal, Kemet).
5. **Pin-name heuristics**: A / K, B / C / E, G / D / S on otherwise unknown two- and three-pin parts.

**Pin mapping**:
- Names are tried first. Numbers are used only through a package table or an explicit convention, and never
  when the names contradict them.
- Several source pins with one function (SO-8 MOSFET S pins, USB-C GND / VBUS) map to one of our pins. If they
  are on different nets in the source, the importer warns.
- NC / mounting pins are left open.
- Unused source pins are listed in the report.

**Confidence**:

| Confidence | Source of the match |
|---|---|
| 1.0 | Sim.Pins |
| 0.95 | Pin names |
| 0.9 | Package table, high confidence |
| 0.8 | Number convention |
| 0.7 | Package table, verify |
| ≤ 0.6 | Heuristics |

Parts below 0.75 get a `W_IMPORT_APPROX` warning that names the rule.

**Not recognised** parts become a `subckt` box with every pin kept:
- Pins are ordered by side, then by position, as drawn in the source.
- Multi-unit parts get one box per unit.
- The importer warns: `"U7 'XYZ123' (Lib:XYZ123) not recognised: placed as a box with its N pins. Assign a model."`
- Connectors with named pins become pass-through `chip` boxes.

## Output

- Every `.bsc` part carries `src`: reference, symbol, value, footprint, LCSC / MPN / manufacturer / datasheet,
  the pin map (`our pin → source pin numbers`), the confidence and the rule.
- Placement: our symbol is placed at the orientation and origin where the most of our pins land exactly on the
  source pins, and no pin may land on another net. Two-pin parts stretch onto both source pins. The remaining
  pins get an L-shaped stub wire from the source pin, routed through free points only. When no route is free,
  the importer uses a pair of local labels `~<part>.<pin>` instead. A part from a BetterSPICE export
  (`BS.Device`) whose type has no symbol layout at its pin count keeps the pin points it was drawn with.
- Power symbols:
  - GND, GROUND and 0 become `gnd` parts on the main ground;
  - other ground names (AGND, SGND, GND2, Earth, ...) become isolated ground domains of that name (SYMBOLS.md
    rule 3a), or the main ground when the drawing has no GND;
  - other power symbols become `power` flags;
  - global labels become `globals`; local labels become `labels`.
- `--flat` writes one document with instance prefixes (`S1/R3`), labels only, like `ui/src/editor/flatten.ts`.
- `import`: `{ source, format, gridMm, summary }`. KiCad `.tran` text directives become `sim.simulate` (a directive
  continued on a `+` line is one card).
- **Supplies**: a rail named like a voltage (`+5V`, `3V3`, `VCC_12V`) or `VBUS` that nothing drives gets a
  `vdc` source next to the drawing, with a warning. Nothing drives it means no source, no regulator output and
  no switcher output behind its inductor. Use `--no-supplies` to turn this off.

## The import check

`check.rs` flattens the emitted document the way the editor does:
- local labels per sheet instance;
- globals and power flags by name, each in its own namespace;
- ports joined to the parent sheet pins;
- `gnd` on node 0;
- wires joining only at their endpoints.

It then compares the net of every device pin with the source netlist.
- A source net that came apart (bus members, cross-sheet units of one part, root hierarchical labels used as
  globals) is joined again with global labels `~<net>`, or a `gnd` part for ground. The report counts these in
  `nets.rejoined`.
- Two source nets that became one are `E_IMPORT_CHECK` errors that name the nets and pins. Net ties are
  excluded: they join their nets in the simulation on purpose.

## Report

| Key | Contents |
|---|---|
| `summary` | One line: components, matched %, boxes, skipped, parts, nets, warnings, errors, rejoined connections |
| `matched` | `{ref, symbol, value, sheet, type, variant, confidence, pinmap, rule, model?, lib?, unusedPins?, notes?}` |
| `unmatched` | `{ref, symbol, value, sheet, reason, pins}` |
| `skipped` | Parts not drawn: mechanical, graphic, fiducial |
| `warnings` | Diags: `severity`, `code`, `message`, `fix`, `parts`, `at` |
| `nets` | `{source, bsc, pinsChecked, rejoined, merged}` |
| Counts | `matchedPercent`, `unmatchedPassives`, `addedSupplies`, `gridMm` |

Diag codes:

| Code | Meaning |
|---|---|
| `E_IMPORT_FORMAT` | Not a supported file |
| `E_IMPORT_PARSE` | Syntax error, with file, line and column |
| `E_IMPORT_MISSING` | Sub-sheet file or embedded symbol missing |
| `W_IMPORT_UNMATCHED` | Part placed as a box |
| `W_IMPORT_APPROX` | Low-confidence match |
| `W_IMPORT_PIN` | Pins joined or left open, or a subcircuit's pins that could not be matched |
| `W_IMPORT_NET` | Grounds, rails, schematic choice |
| `E_IMPORT_CHECK` | Output connectivity differs from the source |

## Verification (on the user's own projects, October 2026)

| Corpus | Result |
|---|---|
| 33 KiCad projects (Hpmicro boards, HSLink, ch32x035, the ngspice ECL-OR example), plus the committed fixture | Netlists **identical to `kicad-cli sch export netlist`** on every pin of every project. 96.6 % of components matched; the rest are MCUs, PHYs, memories and other ICs, imported as boxes. No unmatched passives. 0 import-check errors. |
| 53 EasyEDA Pro projects (newest recovery copy of each) + 8 local `.eprj` | 52 of 53 schematic netlists **equal the PCB pad nets**; the remaining one has a PCB out of sync with its schematic. 93.4 % of 6077 components matched; 0 import-check errors. |
| 16 Altium projects from public open-hardware repositories (MIT, Apache 2.0), November 2026 | 13 projects: every pin shared with the board (2,528 pins) on the same net as the `.PcbDoc` pad nets; 0 import-check errors. The other 3 differ where the board itself differs from the schematic, or through repeated channels and harnesses (see Altium above). |
| Simulation | The ECL-OR example imports and solves its operating point directly (VEE −5.2 V, outputs at ECL levels). Real boards load in the engine; types the engine does not model yet are listed in the AG8 report. |

Tests:
- `cargo test -p bs-import`: unit tests, 25 matcher tests, the fixtures, and V2 / V3 round trip.
- `crates/bs-import/tests/real_projects.rs` runs on the user's folders and is skipped when they are absent.
  Set `BS_IMPORT_FULL=1` for the full sweep.
- Developer tools in `crates/bs-import/examples/`: `kicad_oracle`, `easyeda_oracle`, `import_all`,
  `match_stats`, `geo_stats`, `net_of`, `kicad_dump`, `altium_dump` (streams and records of a `.SchDoc` or
  `.PcbDoc`) and `altium_oracle` (an Altium import against the pad nets of its `.PcbDoc`).
- `crates/bs-import/data/symbols.json` holds our symbol pin tables. Regenerate it with
  `node crates/bs-import/tools/gen-symbols.mjs` after the editor's pin tables change.

## Limitations

- KiCad 5 `.sch`, EasyEDA Standard (`.json`), Altium libraries on their own (`.SchLib`, `.IntLib`), OrCAD, Multisim 10 and older and Multisim Live `.msjs` are not read yet.
- EasyEDA Pro hierarchy (sheet symbols, type 20) is not imported; nets through it rely on matching names.
  When a project has several schematics, the one with the most components is imported, with a warning that
  lists the others.
- V3 support follows the published format and KiCad's reader. No real `.epro2` file was available, so it is
  tested on a synthetic V3 project built from a V2 one.
- Our symbol drawings differ from the source symbols. Pins that do not coincide use stubs or `~` label pairs.
- Large ICs are boxes, ordered by the source's sides; they are not drawn like the source symbol.
- Bus wires are kept as graphics only. Connectivity through buses is resolved by the importer and written as
  member labels.
- KiCad differential-pair and net-class directives, text variables (`${...}`) and alternate pin functions are
  ignored.
- A "verify" package row is never trusted over pin names; when both are missing, the part becomes a box
  instead of a guess.
