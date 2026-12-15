# Generated verification circuits

`python verification/tools/gen_suite.py --specs` turns the specs in this folder into `verification/circuits/gen/<id>.bsc`
and `<id>.verify.json` (plus `<id>.ref.cir` for a hand-written reference netlist). `--check` fails when a written file is
not what the specs give, `--list` prints one line per circuit. `bspice verify verification/circuits` runs them with the rest.

`pins.json` is the editor's own pin table (`node verification/tools/dump_pins.mjs`, `--check` in the quick tier), so every
part is drawn as its real symbol: each part in its own cell, a 2-unit stub out of every pin, a net label or a ground
symbol on the stub end. Catalog defaults are merged under the spec's parameters.

## Spec keys

A file holds one spec or a list. `forEach` (lists of equal length) makes one spec per position, with `{name}` replaced in
every string (a string that is exactly `{name}` takes the raw value).

| key | meaning |
|---|---|
| `id` | `gen_...`, the file name |
| `group`, `priority` (P0, P1, P2), `covers` | for the report: the part types, variants and keys the circuit covers, and the start mode of its transient: `start: ["dc"]` (the default: it starts from the DC operating point) or `start: ["uic"]` (a capacitor or inductor sets `ic`, so every node starts at 0 V with no operating point, as ngspice `.tran ... uic`). `--specs --list` prints that axis for every circuit and `--specs --check` refuses a `start` that disagrees with the parts |
| `note` | one line, shown in the report; for a closed form it states the formula |
| `bug` | known bug id (D07, W1-01): the circuit stays failing and every failing row names it |
| `parts` | `{id, type, variant, nets, p}`; `nets` in the device's pin order, `"0"` is ground, `""` an open pin. `noDefaults` skips the catalog defaults, `offs` gives pin offsets by hand. A type the editor has no symbol for (`bsrc`) needs `offs` and gets no catalog defaults A value `"=expr"` is evaluated. `{"each": {name: [values]}, "zip": true, "part": {...}}` repeats a part, `{k}` is its index |
| `flags` | power flags `{net, v}` (with `v` an ideal source from the net to ground) on the first label of the net |
| `analyses` | as in any sidecar: op, tran, dc, ac, noise (`output`, `source`, `fstart`, `fstop`, `ppd`) |
| `reference` | `ngspice` (default, the export), `expect` (closed forms only: parts with no export), `netlist` with `referenceNetlist` (a list of netlist lines) |
| `vars` | names for the expressions: numbers, or Python expressions evaluated in order (lambdas allowed) |
| `expect` | closed-form checks: `analysis`, `nth`, `signal`, `measure` (at, final, min, max, mean, rms, pp, cross, count, freq, period, duty; AC db, mag, phase; noise onoise, inoise, onoise_total), `at`, `from`, `to`, `level`, `edge`, `value` (an expression), `tol` (`"0.1%"` relative or an absolute number) or `min` / `max` (a datasheet window), `formula`, `bug`. `each` works as in `parts` with `item` |
| `tranTol`, `reltol`, `options`, `method`, `periodicFrom`, `knownDifferences`, `noiseTol`, `signals`, `sim`, `cols` | passed to the sidecar or the circuit as they are |
