//! Combinational parts of the multi-pin family (`bspice models equiv --family multi`): multiplexers, decoders, bus drivers, adders,
//! comparators, encoders, parity trees, display decoders ... any vendor subcircuit that is a pure function of up to 12 input pins.
//! They map onto the engine's truth-table unit (`gate` variant `lut<NI>x<NO>[_p]`, hex tables `tt` and `zt`,
//! `devices/ext/digital.rs`).
//!
//! Nothing here depends on pin names for the function: the table is measured.
//!
//! 1. **Roles.** One transient drives every signal pin through 50 Ohm with pseudo-random levels (a different period per pin). A
//!    pin whose voltage leaves its drive by more than a third of the supply is an output (the model fights the source); the pins
//!    whose names say output (Y, Q, 1Y3, QA, ZA ...) are outputs as well (a released tri-state output never fights). The rest
//!    are inputs. When nothing fights, a second pass drives through 47 kOhm (a weak CD4000 output does not move against 50 Ohm).
//! 2. **Table.** One transient steps the inputs through all 2^n patterns (pulse sources with periods 2^k steps), the outputs are
//!    sampled late in each step against 47 kOhm to ground and against 47 kOhm to the supply: both levels the same = driven, low
//!    with the pull-down and high with the pull-up = released (high impedance). The step is lengthened until the samples
//!    at 60 % and 90 % of every step agree.
//! 3. **Delay.** Every input is stepped once up and once down in a pattern where an output changes, and the 50 %-to-50 % delay
//!    of each changing output is measured: the driven-to-driven data edges of the part (10 kOhm load), or, for an open-drain
//!    output that has no data edge, the released <-> driven edges (1 kOhm load). The edge time `tr` of the truth-table unit is
//!    fitted to the measured 10-90 % transition times (many vendor models are ideal gates with a much faster edge than the
//!    family's), and the truth-table unit's own 50 % crossing lies at a fixed offset after the start of its edge that depends
//!    on the transition and on `tr` (the middle of the edge for a data edge, near the end for a release and near the start for
//!    a drive-on); those offsets are measured on the engine itself, and one `tpd` is fitted so that `tpd + offset` is as close
//!    as one delay allows to every measured crossing. A fit is within its limit when the worst relative error is within
//!    20 %, or the absolute error is under 2 ns or 5 % of the family's default delay (an ideal vendor model is met by the
//!    engine's shortest edge). Paths with different delays are fitted on the slowest path, because the truth-table unit
//!    takes one `tpd` for all outputs; a table whose delay is still over the limit is kept as the functional block,
//!    flagged `over_limit`, with the measured and the live delay in `how`. Released outputs of a part that also has data
//!    edges are not delayed separately: their crossing depends on the load and the vendor's output capacitance, not on a
//!    logic delay.
//! 4. **Checks.** The same table run backwards (a part with memory gives another table), and eight random patterns measured on
//!    their own in `.op`, must give the table again. An output that is released for every pattern, or a level that is not a logic level,
//!    refuses the part.

use crate::fit_error::FitError;
use super::*;

/// Most input pins whose 2^n patterns are measured.
pub const MAX_IN: usize = 12;
/// Most output pins.
pub const MAX_OUT: usize = 16;
/// Pull load of an output in the table and the delay benches.
const LOAD: f64 = 47e3;
/// Delay limit: the worst relative error of the fitted `tpd` against the measured edges.
pub const MAX_DELAY_ERR: f64 = 0.20;
/// Delay bench: the input step, its edge time and the run lengths tried. A data edge (driven to driven) is measured
/// with a 10 kOhm pull-down; a released <-> driven edge (an open-drain output) with a 1 kOhm pull, light enough that
/// the vendor's release is not dominated by its own output capacitance.
const DLY_T0: f64 = 60e-9;
const DLY_EDGE: f64 = 0.5e-9;
const DLY_LOAD: f64 = 10e3;
const DLY_LOAD_Z: f64 = 1e3;

/// Pin role from a name, with the decorations vendor pin lists carry: a leading `/` or `~` (FOSSEE `/vd`, `/gnd`) and a
/// trailing `BAR` (active low).
fn crole(name: &str) -> Role {
    let u = name.trim().to_ascii_uppercase();
    let mut s = u.as_str();
    while let Some(r) = s.strip_prefix(['/', '~', '!', '_']) {
        s = r;
    }
    let owned;
    if let Some(r) = s.strip_suffix("BAR") {
        owned = r.to_string();
    } else {
        owned = s.to_string();
    }
    role(&owned)
}

/// Pins of a combinational part.
#[derive(Clone, Debug, PartialEq)]
pub struct CombPins {
    pub inputs: Vec<usize>,
    pub outputs: Vec<usize>,
    pub vcc: Option<usize>,
    pub gnd: Option<usize>,
}

/// The transition kind of one measured output edge. It decides where along the live block's own output edge the
/// 50 % crossing lies: a driven edge crosses in the middle of the ramp (`tr`), a release near its end and a drive-on
/// near its start, and the load differs (a pull-up for a transition to or from released low, a pull-down otherwise).
/// `comb_record` measures the crossing offset of each kind on the engine itself, so the fitted `tpd` is the delay of
/// the 50 % crossing and not of the start of the edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    /// driven low to driven high, pull-down load
    Rise,
    /// driven high to driven low, pull-down load
    Fall,
    /// driven high to released, pull-down load
    HiRel,
    /// released to driven high, pull-down load
    HiDrive,
    /// driven low to released, pull-up load
    LoRel,
    /// released to driven low, pull-up load
    LoDrive,
}

impl EdgeKind {
    fn index(self) -> usize {
        match self {
            EdgeKind::Rise => 0,
            EdgeKind::Fall => 1,
            EdgeKind::HiRel => 2,
            EdgeKind::HiDrive => 3,
            EdgeKind::LoRel => 4,
            EdgeKind::LoDrive => 5,
        }
    }
    fn pull_up(self) -> bool {
        matches!(self, EdgeKind::LoRel | EdgeKind::LoDrive)
    }
    fn of(a: L3, b: L3) -> Option<EdgeKind> {
        match (a, b) {
            (L3::L, L3::H) => Some(EdgeKind::Rise),
            (L3::H, L3::L) => Some(EdgeKind::Fall),
            (L3::H, L3::Z) => Some(EdgeKind::HiRel),
            (L3::Z, L3::H) => Some(EdgeKind::HiDrive),
            (L3::L, L3::Z) => Some(EdgeKind::LoRel),
            (L3::Z, L3::L) => Some(EdgeKind::LoDrive),
            _ => None,
        }
    }
}

/// One measured output edge: its transition kind, its 50 %-to-50 % delay, and the edge time `tr` of the truth-table
/// unit that gives the same 10-90 % transition time as the vendor's edge (`smoothstep` over `tr` takes 0.608 tr from
/// 10 % to 90 %).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasuredEdge {
    pub kind: EdgeKind,
    pub d: f64,
    pub tr: f64,
}

/// A measured table: bit `e * outputs + o` of `tt` is output `o` at input pattern `e` (bit k of `e` = input k).
#[derive(Clone, Debug, PartialEq)]
pub struct CombTable {
    pub pins: CombPins,
    pub tt: Vec<bool>,
    pub zt: Vec<bool>,
    pub step: f64,
    /// outputs that are driven in some patterns and released in others
    pub tri: usize,
    /// the measured output edges of the table, in no particular order; `comb_record` fits the one `tpd` and the one
    /// edge time (`tr`) of the truth-table unit to them
    pub delays: Vec<MeasuredEdge>,
}

/// Whether a pin name says "output": Y, Q, O, Z, OUT ... with digits before or after (1Y3, Y0, Q7), QA .. QH, ZA / ZB
/// (two outputs of a multiplexer), QN, QBAR.
pub fn out_name(name: &str) -> bool {
    let u = name.trim().to_ascii_uppercase();
    let b = u.trim_start_matches(|c: char| c.is_ascii_digit()).trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    let b = b.trim_end_matches("BAR").trim_end_matches("_N").trim_end_matches('N').trim_end_matches('B').trim_end_matches('_');
    if ["Y", "Q", "O", "Z", "OUT", "OUTPUT", "SUM", "COUT", "CO", "YB"].contains(&b) || ["Y", "Q", "O", "OUT", "Z"].contains(&u.trim_end_matches(|c: char| c.is_ascii_digit())) {
        return true;
    }
    // QA .. QH, YA / YB, ZA / ZB
    u.len() == 2 && matches!(u.as_bytes()[0], b'Y' | b'Q' | b'Z') && u.as_bytes()[1].is_ascii_uppercase()
}

/// Names of clock inputs (CLK, CLOCK, CP, CK, CKI, LE, LATCH). `STROBE` is not one: 5425 has a data pin called
/// `strobe` (an AND with the four inputs); a real latch or register is caught by the memory checks anyway.
pub fn clock_name(n: &str) -> bool {
    let u = n.trim().to_ascii_uppercase();
    u.contains("CLK") || u.contains("CLOCK") || u.starts_with("LATCH") || {
        let b = u.trim_end_matches("BAR").trim_end_matches(|c: char| c.is_ascii_digit());
        matches!(b, "CP" | "CK" | "CKI" | "LE")
    }
}

fn drive_pins(names: &[String]) -> Vec<usize> {
    (0..names.len()).filter(|&k| !matches!(crole(&names[k]), Role::Ground | Role::Supply) && !is_nc_name(&names[k])).collect()
}

/// The one supply and the one ground pin of a part, by [`crole`] (None when there are none or several).
fn comb_supply_pins(names: &[String]) -> (Option<usize>, Option<usize>) {
    let sup: Vec<usize> = (0..names.len()).filter(|&k| crole(&names[k]) == Role::Supply).collect();
    let gnd: Vec<usize> = (0..names.len()).filter(|&k| crole(&names[k]) == Role::Ground).collect();
    (if sup.len() == 1 { Some(sup[0]) } else { None }, if gnd.len() == 1 { Some(gnd[0]) } else { None })
}

/// `n` first primes-ish half periods for the random drive of the role run.
const HALF: [u32; 24] = [1, 2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83];

fn pulse(vdd: f64, half: u32, t: f64, inv: bool) -> String {
    let (a, b) = if inv { (vdd, 0.0) } else { (0.0, vdd) };
    let h = half as f64 * t;
    format!("PULSE({a} {b} {h:e} 1n 1n {:e} {:e})", h - 1e-9, 2.0 * h)
}

fn bitn(e: u32, half: u32) -> bool {
    (e / half) % 2 == 1
}

/// The role run: every signal pin driven through `r_drive`; the pins that do not follow are outputs. `t` is the
/// time per step: 50 ns with 50 Ohm (a normal output fights), longer with 47 kOhm (a weak output fights and a
/// high-impedance gate input still follows).
fn find_outputs(rig: &mut PinRig, names: &[String], vdd: f64, t: f64, r_drive: f64) -> Result<Vec<usize>, NgFail> {
    let drv = drive_pins(names);
    if drv.len() > HALF.len() {
        return Ok(vec![]);
    }
    let steps = 240u32;
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    for (j, _) in drv.iter().enumerate() {
        src.push(format!("VD{j} d{j} 0 {}", pulse(vdd, HALF[j], t, false)));
        src.push(format!("RD{j} d{j} n{j} {r_drive:e}"));
    }
    // ground and supply pins by name; every other pin (outputs, signals) on its drive node
    rig.nodes = (0..names.len()).map(|k| format!("nc{k}")).collect();
    for k in 0..names.len() {
        rig.nodes[k] = match crole(&names[k]) {
            Role::Ground => "0".into(),
            Role::Supply => "vs".into(),
            _ => drv.iter().position(|&x| x == k).map_or_else(|| "0".into(), |j| format!("n{j}")),
        };
    }
    let p = rig.run("comb roles", &src, &format!(".tran {:e} {:e} 0 {:e}", t / 20.0, steps as f64 * t, t / 10.0))?;
    let mut outs = vec![];
    for (j, &k) in drv.iter().enumerate() {
        let Some(v) = p.get(&format!("v(n{j})")) else { continue };
        let mut worst = 0.0f64;
        for e in 0..steps {
            if let Some(x) = at(&p.x, v, (e as f64 + 0.9) * t) {
                let want = if bitn(e, HALF[j]) { vdd } else { 0.0 };
                worst = worst.max((x - want).abs());
            }
        }
        if worst > vdd / 3.0 {
            outs.push(k);
        }
    }
    Ok(outs)
}

/// The pins of a combinational reading: Some when there are 1..=MAX_IN inputs and 1..=MAX_OUT outputs.
pub fn comb_pins(names: &[String], found: &[usize]) -> Option<CombPins> {
    let drv = drive_pins(names);
    let outputs: Vec<usize> = drv.iter().copied().filter(|k| found.contains(k) || out_name(&names[*k])).collect();
    let inputs: Vec<usize> = drv.iter().copied().filter(|k| !outputs.contains(k)).collect();
    if inputs.is_empty() || inputs.len() > MAX_IN || outputs.is_empty() || outputs.len() > MAX_OUT {
        return None;
    }
    let (vcc, gnd) = comb_supply_pins(names);
    Some(CombPins { inputs, outputs, vcc, gnd })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum L3 {
    H,
    L,
    Z,
}

fn lvl3(v_dn: f64, v_up: f64, vdd: f64) -> Option<L3> {
    // A logic level lies between the rails (a diode drop beyond them at most). A gain-1000 amplifier output sits at
    // +-5000 V for a 5 V input step: above 0.6 vdd, or below 0.4 vdd, but not a logic level, and its 2-input table
    // (OUT = INP and not INN) made it a `gate` lut2x1 instead of an N-port (equiv_multi's end-to-end test, MYAMP).
    if !(-0.3 * vdd..=1.3 * vdd).contains(&v_dn) || !(-0.3 * vdd..=1.3 * vdd).contains(&v_up) {
        return None;
    }
    if v_dn > 0.6 * vdd && v_up > 0.6 * vdd {
        Some(L3::H)
    } else if v_dn < 0.4 * vdd && v_up < 0.4 * vdd {
        Some(L3::L)
    } else if v_dn < 0.4 * vdd && v_up > 0.6 * vdd {
        Some(L3::Z)
    } else {
        None
    }
}

/// Nodes of a table run: inputs `i<j>`, outputs `y<o>`, supply `vs`, ground `0` (a pin whose name says supply or
/// ground keeps that role even with a decoration such as `/vd`).
fn set_table_nodes(rig: &mut PinRig, names: &[String], c: &CombPins) {
    for (k, n) in names.iter().enumerate() {
        rig.nodes[k] = match crole(n) {
            Role::Ground => "0".into(),
            Role::Supply => "vs".into(),
            _ if is_nc_name(n) => "0".into(),
            _ => {
                if let Some(j) = c.inputs.iter().position(|&x| x == k) {
                    format!("i{j}")
                } else if let Some(o) = c.outputs.iter().position(|&x| x == k) {
                    format!("y{o}")
                } else {
                    "0".into()
                }
            }
        };
    }
}

/// One staircase run: samples[e][o] = (v at 90 % of step, v at 60 % of step) for the loaded outputs.
fn staircase(rig: &mut PinRig, c: &CombPins, vdd: f64, t: f64, up: bool, rev: bool) -> Result<(Vec<Vec<(f64, f64)>>, Vec<f64>), NgFail> {
    let ni = c.inputs.len();
    let n = 1u32 << ni;
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    for j in 0..ni {
        src.push(format!("VI{j} i{j} 0 {}", pulse(vdd, 1 << j, t, rev)));
    }
    for o in 0..c.outputs.len() {
        src.push(format!("RM{o} y{o} {} {LOAD:e}", if up { "vs" } else { "0" }));
    }
    let p = rig.run("comb table", &src, &format!(".tran {:e} {:e} 0 {:e}", t / 20.0, n as f64 * t, t / 8.0))?;
    let mut out = vec![];
    for e in 0..n {
        let mut row = vec![];
        for o in 0..c.outputs.len() {
            let v = p.get(&format!("v(y{o})")).ok_or_else(|| nofail("no output vector in the table run"))?;
            let a = at(&p.x, v, (e as f64 + 0.9) * t).ok_or_else(|| nofail("the table run stopped early"))?;
            let b = at(&p.x, v, (e as f64 + 0.6) * t).ok_or_else(|| nofail("the table run stopped early"))?;
            row.push((a, b));
        }
        out.push(row);
    }
    // the current each input source delivers: a pin that is really an output fights its source
    // (read late in each step: the edges themselves charge the pin capacitances with tens of mA)
    let imax = (0..ni)
        .map(|j| p.get(&format!("i(vi{j})")).map_or(0.0, |v| (0..n).filter_map(|e| at(&p.x, v, (e as f64 + 0.9) * t)).fold(0.0f64, |m, x| m.max(x.abs()))))
        .collect();
    Ok((out, imax))
}

/// One pattern on its own in `.op`.
fn op_pattern(rig: &mut PinRig, c: &CombPins, vdd: f64, e: u32, up: bool) -> Result<Vec<f64>, NgFail> {
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    for j in 0..c.inputs.len() {
        src.push(format!("VI{j} i{j} 0 DC {}", if e >> j & 1 == 1 { vdd } else { 0.0 }));
    }
    for o in 0..c.outputs.len() {
        src.push(format!("RM{o} y{o} {} {LOAD:e}", if up { "vs" } else { "0" }));
    }
    let p = rig.run("comb op", &src, ".op")?;
    (0..c.outputs.len()).map(|o| p.get(&format!("v(y{o})")).and_then(|v| v.first().copied()).ok_or_else(|| nofail("no output in .op"))).collect()
}

/// One delay edge: input `j` steps (`up`: low to high) from pattern `e` at `t0`, at `t0 + edge`; outputs change
/// as the table says. The load of each output is a pull-down, or a pull-up when the transition is to or from
/// released low (so that a released output crosses 50 % of the supply either way).
fn delay_run(rig: &mut PinRig, names: &[String], c: &CombPins, vdd: f64, e: u32, j: usize, up: bool, changes: &[(usize, EdgeKind)], load: f64, t0: f64, edge: f64, stop: f64, step: f64) -> Result<Plot, NgFail> {
    set_table_nodes(rig, names, c);
    let (lo, hi) = if up { (0.0, vdd) } else { (vdd, 0.0) };
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    for k in 0..c.inputs.len() {
        let lvl = if e >> k & 1 == 1 { vdd } else { 0.0 };
        if k == j {
            src.push(format!("VI{k} i{k} 0 PULSE({lo} {hi} {t0:e} {edge:e} {edge:e} 1e-3 2e-3)"));
        } else {
            src.push(format!("VI{k} i{k} 0 DC {lvl}"));
        }
    }
    for o in 0..c.outputs.len() {
        let pu = changes.iter().any(|&(x, k)| x == o && k.pull_up());
        src.push(format!("R{o} y{o} {} {load:e}", if pu { "vs" } else { "0" }));
    }
    rig.run("comb delay", &src, &format!(".tran {step:e} {stop:e} 0 {step:e}"))
}

/// The 50 %-to-50 % delay and transition kind of the output edges of the table: each input is stepped up and down in
/// the pattern with the fewest changing outputs (ties: the smallest pattern), and every changing output's crossing
/// after the input's crossing is read. A driven-to-driven edge (a data edge) is the clean case: these are the edges
/// fitted, and a part that has them is measured on them alone (its released <-> driven edges depend on the load and
/// on the vendor's output capacitance, so they are not a clean delay). A part with no data edge (an open-drain
/// output: every edge is released or driven from release) is measured on those edges at 1 kOhm, where a release is
/// fast; the load of each output is a pull-down, or a pull-up for a low or released level.
fn measure_delay(rig: &mut PinRig, names: &[String], c: &CombPins, lv: &[Vec<L3>], vdd: f64) -> Result<Vec<MeasuredEdge>, NgFail> {
    let ni = c.inputs.len();
    let n = 1usize << ni;
    let driven = |x: L3| matches!(x, L3::H | L3::L);
    if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
        eprintln!("comb delay start: {ni} inputs {} outputs, table {:?}", c.outputs.len(), lv.iter().take(4).collect::<Vec<_>>());
    }
    for allow_z in [false, true] {
        let load = if allow_z { DLY_LOAD_Z } else { DLY_LOAD };
        let mut delays: Vec<MeasuredEdge> = vec![];
        // a slow part (the table step grew to settle) gets a longer delay bench; the fast one 450 ns at 0.1 ns steps
        for &(stop, step, edge) in &[(450e-9, 0.1e-9, DLY_EDGE), (4e-6, 0.5e-9, 2e-9)] {
            delays.clear();
            let t0 = if stop > 1e-6 { 80e-9 } else { DLY_T0 };
            for j in 0..ni {
                for up in [true, false] {
                    // the pattern with the fewest changing outputs (ties: the smallest pattern)
                    let mut best: Option<(usize, usize, Vec<(usize, EdgeKind)>)> = None;
                    for e in 0..n {
                        if ((e >> j) & 1 == 1) == up {
                            continue;
                        }
                        let e2 = e ^ (1usize << j);
                        let mut ch: Vec<(usize, EdgeKind)> = vec![];
                        for o in 0..c.outputs.len() {
                            let (a, b) = (lv[e][o], lv[e2][o]);
                            if a == b || (!allow_z && !(driven(a) && driven(b))) {
                                continue;
                            }
                            let Some(k) = EdgeKind::of(a, b) else { continue };
                            ch.push((o, k));
                        }
                        if ch.is_empty() {
                            continue;
                        }
                        if best.as_ref().is_none_or(|(cnt, _, _)| ch.len() < *cnt) {
                            best = Some((ch.len(), e, ch));
                            if best.as_ref().is_some_and(|(cnt, _, _)| *cnt == 1) {
                                break;
                            }
                        }
                    }
                    let Some((_, e, ch)) = best else { continue };
                    let p = delay_run(rig, names, c, vdd, e as u32, j, up, &ch, load, t0, edge, stop, step)?;
                    let Some(tin) = p.get(&format!("v(i{j})")).and_then(|v| cross_after(&p.x, v, t0 - 20e-9, vdd)) else {
                        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                            eprintln!("comb delay edge: j {j} up {up} e {e}: no input crossing");
                        }
                        continue;
                    };
                    for &(o, k) in &ch {
                        let Some(vo) = p.get(&format!("v(y{o})")) else { continue };
                        let Some(tout) = cross_h(&p.x, vo, tin, 0.5 * vdd) else {
                            if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                                eprintln!("comb delay edge: j {j} up {up} e {e} o {o}: no 50 % output crossing (in {:.2})", tin * 1e9);
                            }
                            continue;
                        };
                        let d = tout - tin;
                        // the edge time: the 10-90 % time of the swing the output makes in this bench (TTL outputs
                        // swing 0.2..3.5 V, not 0..5 V; a released output under a 1 kOhm pull swings the full supply)
                        let (Some(yb), Some(ya)) = (at(&p.x, vo, t0 - 4e-9), at(&p.x, vo, stop - 0.05 * stop)) else { continue };
                        let (l10, l90) = (yb + 0.1 * (ya - yb), yb + 0.9 * (ya - yb));
                        let (Some(t10), Some(t90)) = (cross_h(&p.x, vo, tin, l10), cross_h(&p.x, vo, tin, l90)) else {
                            if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                                eprintln!("comb delay edge: j {j} up {up} e {e} o {o}: no 10-90 % crossings (in {:.2}, out {:.2}, swing {:.2}->{:.2})", tin * 1e9, tout * 1e9, yb, ya);
                            }
                            continue;
                        };
                        let tr = ((t90 - t10).abs() / 0.608).clamp(0.05e-9, 200e-9);
                        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                            eprintln!(
                                "comb delay edge: j {j} up {up} e {e} -> {} o {o} {k:?} d {:.3} ns tr {:.3} ns (in {:.2}, out {:.2})",
                                e ^ (1 << j),
                                d * 1e9,
                                tr * 1e9,
                                tin * 1e9,
                                tout * 1e9
                            );
                        }
                        if d > 0.0 && d < 2e-6 {
                            delays.push(MeasuredEdge { kind: k, d, tr });
                        }
                    }
                }
            }
            if !delays.is_empty() {
                break;
            }
        }
        if !delays.is_empty() {
            return Ok(delays);
        }
    }
    Ok(vec![])
}

/// First crossing of the level `h` (volts) by `y` after time `t0`.
fn cross_h(x: &[f64], y: &[f64], t0: f64, h: f64) -> Option<f64> {
    let from = x.partition_point(|&xx| xx < t0).max(1);
    (from..y.len()).find(|&k| (y[k - 1] - h) * (y[k] - h) <= 0.0 && y[k] != y[k - 1]).map(|k| x[k - 1] + (x[k] - x[k - 1]) * (h - y[k - 1]) / (y[k] - y[k - 1]))
}

/// A place in the schematic documents of the crossing-offset benches (the engine loads the same format as a `.bsc`).
fn put(parts: &mut Vec<Value>, labels: &mut Vec<Value>, x: &mut i32, id: &str, ty: &str, nets: &[&str], p: Value) {
    let mut pts = Vec::with_capacity(nets.len());
    for n in nets {
        *x += 2;
        let pt = json!([*x, 0]);
        if *n == "0" {
            parts.push(json!({"id": format!("G{x}"), "type": "gnd", "pins": [pt.clone()]}));
        } else {
            labels.push(json!({"name": n, "at": pt.clone()}));
        }
        pts.push(pt);
    }
    parts.push(json!({"id": id, "type": ty, "pins": pts, "p": p}));
}

/// One crossing offset on the engine: a 2-input truth-table unit (`tpd = 0`) in the same bench as the measured
/// edge, the 50 % crossing of its output against the 50 % crossing of the input that steps, in seconds.
fn edge_offset(tt: &str, zt: Option<&str>, a: (f64, f64), b: (f64, f64), pull_up: bool, load: f64, tr: f64, fam: &str, vdd: f64) -> Option<f64> {
    let mut p = Map::new();
    p.insert("tt".into(), json!(tt));
    if let Some(z) = zt {
        p.insert("zt".into(), json!(z));
    }
    p.insert("family".into(), json!(fam));
    p.insert("vcc".into(), json!(vdd));
    p.insert("tpd".into(), json!(0.0));
    p.insert("tr".into(), json!(tr));
    let equiv = json!({"type": "gate", "variant": "lut2x1", "p": p, "pins": [0, 1, 2]});
    let mut parts = vec![];
    let mut labels = vec![];
    let mut x = 0;
    put(&mut parts, &mut labels, &mut x, "X1", "subckt", &["a", "b", "y"], json!({"pinout": "A:l B:l Y:l", "model": "TEST", "equiv": equiv}));
    // the same step the measured edges use: from 0 to the supply at DLY_T0, 0.5 ns edge
    let pts = |v0: f64, v1: f64| json!({"points": [[0.0, v0], [DLY_T0, v0], [DLY_T0 + 0.5e-9, v1], [3.0 * DLY_T0, v1]]});
    put(&mut parts, &mut labels, &mut x, "VA", "vpwl", &["a", "0"], pts(a.0, a.1));
    put(&mut parts, &mut labels, &mut x, "VB", "vpwl", &["b", "0"], pts(b.0, b.1));
    if pull_up {
        put(&mut parts, &mut labels, &mut x, "RV", "vdc", &["v5", "0"], json!({"v": vdd}));
        put(&mut parts, &mut labels, &mut x, "RL", "res", &["y", "v5"], json!({"r": load}));
    } else {
        put(&mut parts, &mut labels, &mut x, "RL", "res", &["y", "0"], json!({"r": load}));
    }
    let doc = json!({"bsc": 1, "name": "lut edge", "parts": parts, "wires": [], "labels": labels});
    let c = bs_engine::load(&doc.to_string()).ok()?;
    let w = bs_engine::analysis::tran(&c, 3.0 * DLY_T0, 0.05e-9).ok()?;
    let vi = if a.0 != a.1 { w.get("V(a)")? } else { w.get("V(b)")? };
    let vo = w.get("V(y)")?;
    let tin = cross_after(&w.t, &vi.values, DLY_T0 - 20e-9, vdd)?;
    let tout = cross_after(&w.t, &vo.values, tin, vdd)?;
    Some(tout - tin)
}

/// The crossing offset of each transition kind on the engine, for one family at one supply and one edge time `tr`:
/// the part of the edge (and of the input threshold's place in the input edge) that passes before the 50 % crossing.
/// Measured on the engine's own truth-table unit with `tpd = 0` and that `tr` in the delay bench of `measure_delay`
/// (data edges at 10 kOhm, released edges at 1 kOhm); a kind whose bench fails keeps the middle of the edge.
fn edge_offsets(fam: &str, vdd: f64, tr: f64) -> [f64; 6] {
    let mut offs = [0.5 * tr; 6];
    let cases: [(EdgeKind, &str, Option<&str>, (f64, f64), (f64, f64), bool, f64); 6] = [
        (EdgeKind::Rise, "a", None, (0.0, vdd), (0.0, 0.0), false, DLY_LOAD),
        (EdgeKind::Fall, "a", None, (vdd, 0.0), (0.0, 0.0), false, DLY_LOAD),
        (EdgeKind::HiRel, "2", Some("c"), (vdd, vdd), (0.0, vdd), false, DLY_LOAD_Z),
        (EdgeKind::HiDrive, "2", Some("c"), (vdd, vdd), (vdd, 0.0), false, DLY_LOAD_Z),
        (EdgeKind::LoRel, "2", Some("c"), (0.0, 0.0), (0.0, vdd), true, DLY_LOAD_Z),
        (EdgeKind::LoDrive, "2", Some("c"), (0.0, 0.0), (vdd, 0.0), true, DLY_LOAD_Z),
    ];
    for (k, tt, zt, a, b, pu, load) in cases {
        if let Some(o) = edge_offset(tt, zt, a, b, pu, load, tr, fam, vdd) {
            offs[k.index()] = o;
        }
    }
    offs
}

/// Fit one `tpd` to the measured edges: an edge of kind k has its 50 % crossing `offs[k]` after the start of the live
/// block's edge, so the live block reproduces it with `tpd + offs[k]`. The `tpd` that minimizes the worst relative
/// error is the one whose largest shortfall or excess over the measured delays (each shifted back by its offset) is
/// smallest. Returns (tpd, worst relative error).
fn fit_delay(delays: &[(EdgeKind, f64)], offs: &[f64; 6]) -> Option<(f64, f64)> {
    let ok: Vec<(f64, f64)> = delays
        .iter()
        .filter(|(_, d)| d.is_finite() && *d > 0.0)
        .map(|(k, d)| (*d - offs[k.index()], *d))
        .collect();
    if ok.is_empty() {
        return None;
    }
    let err_at = |tpd: f64| ok.iter().map(|(a, d)| (tpd - a).abs() / d).fold(0.0f64, f64::max);
    // the worst relative error is convex in tpd: ternary search between 0 and the largest implied delay
    let hi = ok.iter().map(|(a, _)| *a).fold(0.0f64, f64::max).max(1e-12);
    let (mut lo, mut hi) = (0.0f64, hi);
    for _ in 0..100 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if err_at(m1) <= err_at(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let t = 0.5 * (lo + hi);
    // the minimum is at zero when no positive delay helps: report a clean 0 rather than the search's limit
    let tpd = if t < 1e-12 { 0.0 } else { t };
    Some((tpd, err_at(tpd)))
}

/// The delay fit of one truth table: what `comb_record` puts in the record's `tpd`, `tr`, `err`, `limit` and `how`.
#[derive(Clone, Debug, PartialEq)]
pub struct DelayFit {
    /// edge time of the live block (s)
    pub tr: f64,
    /// the delay of the truth-table unit (s): one `tpd` drives every output
    pub tpd: f64,
    /// measured edges in the table, and how many of them the delay was fitted to (all, or the slowest path)
    pub edges: usize,
    pub fitted: usize,
    /// worst relative and absolute error over the fitted edge(s)
    pub rel: f64,
    pub abs: f64,
    /// true when the measured paths have different delays and the one `tpd` was fitted to the slowest path alone
    pub slowest: bool,
    /// worst relative error over every measured edge of the live block's delay
    pub other_rel: f64,
    /// measured 50 % delays over every edge (s), and the live block's 50 % crossings over the measured kinds (s)
    pub measured: (f64, f64),
    pub live: (f64, f64),
    /// the live 50 % crossing on the slowest path (s); 0 for an all-edges fit
    pub live_slow: f64,
    /// error under which a delay error passes whatever its relative size: 2 ns, or 5 % of the family's default delay
    pub floor: f64,
    /// the family's default delay at this supply (s)
    pub family_default: f64,
    /// the fitted delay misses the 20 % limit and the floor: the table is kept as the block, flagged over its limit
    pub over_limit: bool,
}

/// Fit the truth-table unit's delay to the measured edges.
///
/// 1. One `tpd` is fitted to every measured edge (the least worst relative error). It passes when that error is within
///    the limit (20 %) or under the absolute floor: 2 ns, or 5 % of the family's default delay. The floor is what lets
///    a vendor model with a ~0 ns output (an ideal gate) be met by the engine's shortest edge: its relative error is
///    large, its absolute error is under the floor.
/// 2. A single `tpd` cannot follow a part whose paths have different delays (an open-drain release against its
///    drive-on, a parity tree's shortest and longest input paths). The truth-table unit takes one `tpd` for all
///    outputs (no per-output delay), so the fit is then made to the slowest path alone: `tpd` is set from the longest
///    measured edge, and every output runs at the slowest path's delay. That is within its limit when the slowest
///    path's error is within 20 % or under the floor; the faster paths' deviation is reported (`other_rel`).
/// 3. Still over: the table is kept (`over_limit`), the measured and the live delay are reported.
pub fn fit_table_delay(delays: &[MeasuredEdge], offs: &[f64; 6], tr: f64, family_default: f64) -> Option<DelayFit> {
    let floor = 2e-9_f64.max(0.05 * family_default);
    let valid: Vec<&MeasuredEdge> = delays.iter().filter(|e| e.d.is_finite() && e.d > 0.0).collect();
    if valid.is_empty() {
        return None;
    }
    let ds: Vec<(EdgeKind, f64)> = valid.iter().map(|e| (e.kind, e.d)).collect();
    let errs = |tpd: f64, set: &[(EdgeKind, f64)]| -> (f64, f64) {
        let (mut rel, mut abs) = (0.0f64, 0.0f64);
        for &(k, d) in set {
            let e = (tpd + offs[k.index()] - d).abs();
            abs = abs.max(e);
            rel = rel.max(e / d);
        }
        (rel, abs)
    };
    let (tpd_all, rel_all) = fit_delay(&ds, offs).unwrap_or((0.0, 0.0));
    let (_, abs_all) = errs(tpd_all, &ds);
    let measured = valid.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), e| (lo.min(e.d), hi.max(e.d)));
    let (mut tpd, mut rel, mut abs, mut slowest, mut fitted, mut live_slow) = (tpd_all, rel_all, abs_all, false, valid.len(), 0.0f64);
    let mut within = rel_all <= MAX_DELAY_ERR || abs_all < floor;
    if !within {
        let slow = valid.iter().max_by(|a, b| a.d.partial_cmp(&b.d).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
        let a = slow.d - offs[slow.kind.index()];
        let ts = if a > 0.0 { a } else { 0.0 };
        let (rs, as_) = errs(ts, &[(slow.kind, slow.d)]);
        tpd = ts;
        rel = rs;
        abs = as_;
        slowest = true;
        fitted = 1;
        live_slow = ts + offs[slow.kind.index()];
        within = rel <= MAX_DELAY_ERR || abs < floor;
    }
    let live = valid.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), e| {
        let t = tpd + offs[e.kind.index()];
        (lo.min(t), hi.max(t))
    });
    let other_rel = if slowest { errs(tpd, &ds).0 } else { rel };
    Some(DelayFit { tr, tpd, edges: valid.len(), fitted, rel, abs, slowest, other_rel, measured, live, live_slow, floor, family_default, over_limit: !within })
}

fn levels(dn: &[Vec<(f64, f64)>], up: &[Vec<(f64, f64)>], vdd: f64) -> Result<Vec<Vec<L3>>, FitError> {
    let mut t = vec![];
    for (e, (r1, r2)) in dn.iter().zip(up).enumerate() {
        let mut row = vec![];
        for (o, (a, b)) in r1.iter().zip(r2).enumerate() {
            match lvl3(a.0, b.0, vdd) {
                Some(l) => row.push(l),
                None => return Err(format!("output {} is {:.2} V against 47 kOhm to ground and {:.2} V against 47 kOhm to the supply (not a logic level) at input pattern {e}", o + 1, a.0, b.0).into()),
            }
        }
        t.push(row);
    }
    Ok(t)
}

fn settled(runs: &[&Vec<Vec<(f64, f64)>>], vdd: f64) -> bool {
    runs.iter().all(|r| r.iter().all(|row| row.iter().all(|(a, b)| (a - b).abs() < 0.08 * vdd)))
}

/// A pseudo-random walk over the input patterns (`seq`), outputs against 10 kOhm to ground sampled late in each step: the
/// level (above half the supply) of every output at every step. A part with memory (a counter, a latch, a one-shot) gives a
/// different level on a second visit of a pattern than the table of the first sweep says.
fn walk(rig: &mut PinRig, c: &CombPins, vdd: f64, t: f64, seq: &[u32]) -> Result<Vec<Vec<bool>>, NgFail> {
    let ni = c.inputs.len();
    let mut src = vec![format!("VS vs 0 DC {vdd}")];
    for j in 0..ni {
        let lv = |k: usize| if seq[k] >> j & 1 == 1 { vdd } else { 0.0 };
        let mut pts = vec![(0.0, lv(0))];
        for k in 1..seq.len() {
            if lv(k) != lv(k - 1) {
                pts.push((k as f64 * t, lv(k - 1)));
                pts.push((k as f64 * t + 1e-9, lv(k)));
            }
        }
        pts.push((seq.len() as f64 * t, lv(seq.len() - 1)));
        // continuation lines of 8 points: a PWL of hundreds of points is not one line
        let mut line = format!("VI{j} i{j} 0 PWL(");
        for (k, ch) in pts.chunks(8).enumerate() {
            let body = ch.iter().map(|(a, b)| format!("{a:e} {b}")).collect::<Vec<_>>().join(" ");
            if k == 0 {
                line.push_str(&body);
                src.push(std::mem::take(&mut line));
            } else {
                src.push(format!("+ {body}"));
            }
        }
        src.push("+ )".to_string());
    }
    for o in 0..c.outputs.len() {
        src.push(format!("RM{o} y{o} 0 {LOAD:e}"));
    }
    let p = rig.run("comb walk", &src, &format!(".tran {:e} {:e} 0 {:e}", t / 20.0, seq.len() as f64 * t, t / 8.0))?;
    let mut out = vec![];
    for k in 0..seq.len() {
        let mut row = vec![];
        for o in 0..c.outputs.len() {
            let v = p.get(&format!("v(y{o})")).ok_or_else(|| nofail("no output vector in the walk run"))?;
            row.push(at(&p.x, v, (k as f64 + 0.9) * t).ok_or_else(|| nofail("the walk run stopped early"))? > 0.5 * vdd);
        }
        out.push(row);
    }
    Ok(out)
}

/// Measure the table of a combinational part. Ok(Err(why)) when the part is not one.
pub fn measure_comb(rig: &mut PinRig, names: &[String], vdd: f64, tag: &str) -> Result<Result<CombTable, FitError>, NgFail> {
    let mut found = match find_outputs(rig, names, vdd, 50e-9, 50.0) {
        Ok(f) => f,
        Err(e) if e.fatal || rig.dead => return Err(e),
        Err(_) => vec![],
    };
    if found.is_empty() {
        // no pin fights 50 Ohm: a weak output (some CD4000 models drive through 10 kOhm) still fights 47 kOhm, and
        // a slow step lets a high-impedance input follow the drive there
        if let Ok(f) = find_outputs(rig, names, vdd, 2e-6, 47e3) {
            found = f;
        }
    }
    let mut t = 50e-9;
    let (mut dn, mut up);
    let mut tries = 0;
    let mut rounds = 0;
    let c = loop {
        let Some(c) = comb_pins(names, &found) else {
            return Ok(Err(format!("comb-pins: {} signal pins, {} look like outputs", drive_pins(names).len(), found.len()).into()));
        };
        // a wide truth table runs one transient over every input pattern (4096 patterns at 12 inputs), a 3n-pattern walk
        // over them again and the backward sweep: a slow vendor model needs more than the 10 s bench timeout for those
        if c.inputs.len() >= 10 {
            rig.timeout = rig.timeout.max(std::time::Duration::from_secs(90));
        }
        set_table_nodes(rig, names, &c);
        let (d, imax) = staircase(rig, &c, vdd, t, false, false)?;
        // an "input" that sources or sinks more than 5 mA is an output the role run missed
        let bad: Vec<usize> = (0..c.inputs.len()).filter(|&j| imax[j] > 5e-3).map(|j| c.inputs[j]).collect();
        if !bad.is_empty() && rounds < 3 {
            rounds += 1;
            found.extend(bad);
            continue;
        }
        if !bad.is_empty() {
            return Ok(Err("comb-roles: an input pin draws more than 5 mA from its source (it is an output)".into()));
        }
        dn = d;
        break c;
    };
    let ni = c.inputs.len();
    let no = c.outputs.len();
    loop {
        up = staircase(rig, &c, vdd, t, true, false)?.0;
        if settled(&[&dn, &up], vdd) {
            break;
        }
        tries += 1;
        // a transistor-level open-collector model (74141) charges its output capacitance through the 47 kOhm pull-up:
        // the 1.8 us step it needs for that is still short, so a slow table goes one step further (10.8 us)
        if tries >= 4 || t > 20e-6 {
            return Ok(Err(format!("comb-slow: the outputs are still moving at the end of a {} ns step", (t * 1e9) as u64).into()));
        }
        t *= 6.0;
        dn = staircase(rig, &c, vdd, t, false, false)?.0;
    }
    let lv = match levels(&dn, &up, vdd) {
        Ok(l) => l,
        Err(m) => return Ok(Err(format!("comb-level: {m}").into())),
    };
    // backwards: a part with memory gives another table
    let rdn = staircase(rig, &c, vdd, t, false, true)?.0;
    let rup = staircase(rig, &c, vdd, t, true, true)?.0;
    let rlv = match levels(&rdn, &rup, vdd) {
        Ok(l) => l,
        Err(m) => return Ok(Err(format!("comb-level: {m}").into())),
    };
    let n = 1usize << ni;
    // the reverse run sees pattern n - 1 - e at step e
    let mut diff = 0;
    for e in 0..n {
        if lv[e] != rlv[n - 1 - e] {
            diff += 1;
        }
    }
    if diff > 0 {
        return Ok(Err(format!("comb-memory: the table differs in {diff} of {n} patterns when the patterns are run backwards").into()));
    }
    // a random walk over the patterns, each visited about three times in a different order: the levels must be the table's
    {
        let len = (3 * n).clamp(96, 600);
        let mut seed = 0x9E37_79B9u32 ^ (n as u32).wrapping_mul(2654435761);
        let mut seq = Vec::with_capacity(len);
        for k in 0..len {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            // every pattern is visited once in the first n steps' worth of picks when n is small
            seq.push(if k < n && n <= len / 3 { ((seed >> 8) as usize % n) as u32 } else { (seed >> 8) % n as u32 });
        }
        let w = match walk(rig, &c, vdd, t, &seq) {
            Ok(w) => w,
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(e) => return Ok(Err(format!("comb-walk: {}", e.message.chars().take(120).collect::<String>()).into())),
        };
        let mut bad = 0;
        for (k, &e) in seq.iter().enumerate() {
            for o in 0..no {
                // a released output reads low against the pull-down
                let want = lv[e as usize][o] == L3::H;
                if w[k][o] != want {
                    bad += 1;
                }
            }
        }
        if bad > 0 {
            return Ok(Err(format!("comb-memory: {bad} of {} output readings in a random walk over the patterns differ from the table (the outputs depend on the order: a counter, latch or one-shot)", len * no).into()));
        }
    }
    // an output that does not depend on the inputs at all is a counter or register that did not move in the short steps
    for o in 0..no {
        if (1..n).all(|e| lv[e][o] == lv[0][o]) {
            return Ok(Err(format!("comb-const: output pin {} has the same level for every pattern (a clocked part whose state never moved, or a pin that is not an output)", names[c.outputs[o]]).into()));
        }
    }
    // a clock-like input: the part is sequential whatever the short bench saw
    if let Some(&k) = c.inputs.iter().find(|&&k| clock_name(&names[k])) {
        return Ok(Err(format!("comb-clock: input pin {} is a clock", names[k]).into()));
    }
    // an output that is never driven, or never changes at all
    for o in 0..no {
        if (0..n).all(|e| lv[e][o] == L3::Z) {
            return Ok(Err(format!("comb-hiz: output pin {} is released for every pattern", names[c.outputs[o]]).into()));
        }
    }
    // eight patterns on their own, in .op (BSPICE_COMB_DUMP: 24, and the raw voltages are appended to that file for the live-view proof)
    let dump = std::env::var_os("BSPICE_COMB_DUMP");
    let mut seed = 0x2545_F491u32 ^ (n as u32);
    for _ in 0..if dump.is_some() { 24 } else { 8 } {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let e = (seed >> 8) % n as u32;
        let a = op_pattern(rig, &c, vdd, e, false)?;
        let b = op_pattern(rig, &c, vdd, e, true)?;
        if let Some(d) = &dump {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d) {
                for o in 0..no {
                    let _ = writeln!(f, "{tag}	{e}	{o}	{:.5}	{:.5}", a[o], b[o]);
                }
            }
        }
        for o in 0..no {
            let l = lvl3(a[o], b[o], vdd);
            if l != Some(lv[e as usize][o]) {
                return Ok(Err(format!("comb-op: pattern {e:0w$b}: output {} is {:?} on its own but {:?} in the table run", o + 1, l, lv[e as usize][o], w = ni).into()));
            }
        }
    }
    // the delay of every output edge of the table (data and output enable): the live block's tpd must reproduce it
    let delays = match measure_delay(rig, names, &c, &lv, vdd) {
        Ok(d) => d,
        Err(e) if e.fatal || rig.dead => return Err(e),
        Err(e) => return Ok(Err(format!("comb-delay: {}", e.message.chars().take(120).collect::<String>()).into())),
    };
    let mut tt = vec![false; n * no];
    let mut zt = vec![false; n * no];
    let mut tri = 0;
    for o in 0..no {
        let z = (0..n).filter(|&e| lv[e][o] == L3::Z).count();
        if z > 0 && z < n {
            tri += 1;
        }
    }
    for e in 0..n {
        for o in 0..no {
            tt[e * no + o] = lv[e][o] == L3::H;
            zt[e * no + o] = lv[e][o] == L3::Z;
        }
    }
    if delays.is_empty() {
        return Ok(Err(format!("comb-delay: no output edge responded to an input step in {} patterns (the delay cannot be measured)", n).into()));
    }
    Ok(Ok(CombTable { pins: c, tt, zt, step: t, tri, delays }))
}

/// Little-endian hex: digit c carries bits 4c .. 4c+3.
pub fn hex_bits(bits: &[bool]) -> String {
    bits.chunks(4).map(|c| std::char::from_digit(c.iter().enumerate().map(|(i, b)| (*b as u32) << i).sum::<u32>(), 16).unwrap()).collect()
}

pub fn comb_record(job: &EquivJob, t: &CombTable, names: &[String], vdd: f64, fam: &str) -> EquivOut {
    let c = &t.pins;
    let powered = c.vcc.is_some() && c.gnd.is_some();
    let (ni, no) = (c.inputs.len(), c.outputs.len());
    let variant = format!("lut{ni}x{no}{}", if powered { "_p" } else { "" });
    let mut pins: Vec<usize> = c.inputs.iter().chain(&c.outputs).copied().collect();
    if let (Some(vcc), Some(gnd)) = (c.vcc, c.gnd) {
        pins.extend([vcc, gnd]);
    }
    let mut p = Map::new();
    p.insert("tt".into(), json!(hex_bits(&t.tt)));
    if t.zt.iter().any(|&b| b) {
        p.insert("zt".into(), json!(hex_bits(&t.zt)));
    }
    p.insert("family".into(), json!(fam));
    if !powered {
        p.insert("vcc".into(), json!(vdd));
    }
    // the measured edges: `tr` is the median of the edge times the measured transitions ask for (the live block's
    // 10-90 % time then matches the vendor's), and the 50 % crossing of an edge of kind k falls offs[k] after the
    // start of the live block's edge; `fit_table_delay` fits the one `tpd` and decides whether it is within its limit
    let mut trs: Vec<f64> = t.delays.iter().map(|e| e.tr).collect();
    trs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let tr = trs.get(trs.len() / 2).copied().unwrap_or(6e-9);
    let offs = edge_offsets(fam, vdd, tr);
    let fam_default = bs_engine::devices::ext::common::Family::parse(fam).map_or(10e-9, |f| f.tpd(vdd));
    let fit = fit_table_delay(&t.delays, &offs, tr, fam_default);
    let (tpd, delay_err, over_limit) = fit.as_ref().map_or((0.0, 0.0, false), |f| (f.tpd, f.rel, f.over_limit));
    if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
        let mut cnt = [0usize; 6];
        for e in &t.delays {
            cnt[e.kind.index()] += 1;
        }
        let extra = fit.as_ref().map_or(String::new(), |f| {
            format!(
                ", measured {:.3}..{:.3} ns, live {:.3}..{:.3} ns, worst over every path {:.1} %{}",
                f.measured.0 * 1e9,
                f.measured.1 * 1e9,
                f.live.0 * 1e9,
                f.live.1 * 1e9,
                f.other_rel * 100.0,
                if f.slowest { format!(" SLOWEST path measured {:.3} ns live {:.3} ns", f.measured.1 * 1e9, f.live_slow * 1e9) } else { String::new() }
            )
        });
        eprintln!(
            "comb delay {}: fam {fam} tr {:.2} ns (family {:.1}) offs [{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}] ns, edges R{} F{} HR{} HD{} LR{} LD{}, tpd {:.3} ns, err {:.1} %{extra}{}",
            job.mpn,
            tr * 1e9,
            fam_default * 1e9,
            offs[0] * 1e9,
            offs[1] * 1e9,
            offs[2] * 1e9,
            offs[3] * 1e9,
            offs[4] * 1e9,
            offs[5] * 1e9,
            cnt[0],
            cnt[1],
            cnt[2],
            cnt[3],
            cnt[4],
            cnt[5],
            tpd * 1e9,
            delay_err * 100.0,
            if over_limit { " OVER" } else { "" }
        );
    }
    p.insert("tr".into(), json!(sig(tr)));
    p.insert("tpd".into(), json!(sig(tpd)));
    let data = t.delays.iter().any(|e| matches!(e.kind, EdgeKind::Rise | EdgeKind::Fall));
    let edge_txt = if data {
        "the live block's edge and delay reproduce the vendor's data edges; released outputs are not delayed separately"
    } else {
        "the live block's edge and delay reproduce the vendor's released / driven edges"
    };
    let floor_txt = if 0.05 * fam_default > 2e-9 {
        format!("{} (5 % of the family's default delay {})", eng(0.05 * fam_default).trim(), eng(fam_default).trim())
    } else {
        "2 ns (more than 5 % of the family's default delay)".to_string()
    };
    let delay_txt = match &fit {
        None => "the family's default delay".to_string(),
        Some(f) => {
            let base = format!(
                "tr {}s and tpd {}s fitted to the 10-90 % edge times and 50 % crossings of {} measured {} at {} (measured 50 % delay {}..{}, live 50 % delay {}..{}, fitted edge error {:.1} %, limit {:.0} %, absolute floor {})",
                eng(tr).trim(),
                eng(tpd).trim(),
                t.delays.len(),
                if data { "data edges" } else { "released / driven edges" },
                if data { "10 kOhm" } else { "1 kOhm" },
                eng(f.measured.0).trim(),
                eng(f.measured.1).trim(),
                eng(f.live.0).trim(),
                eng(f.live.1).trim(),
                f.rel * 100.0,
                MAX_DELAY_ERR * 100.0,
                floor_txt
            );
            if f.over_limit {
                format!(
                    "{base}; OVER THE DELAY LIMIT: the table is kept as the functional block (class functional, over_limit); the measured 50 % delay {}..{} is met by a live 50 % delay of {}..{} (slowest path measured {}, live {}, error {:.1} %, worst over every path {:.1} %); {edge_txt}",
                    eng(f.measured.0).trim(),
                    eng(f.measured.1).trim(),
                    eng(f.live.0).trim(),
                    eng(f.live.1).trim(),
                    eng(f.measured.1).trim(),
                    eng(f.live_slow).trim(),
                    f.rel * 100.0,
                    f.other_rel * 100.0
                )
            } else if f.slowest {
                format!(
                    "{base}; the measured paths differ and the unit takes one tpd for all outputs, so the delay is fitted to the slowest path (measured {}, live {}, error {:.1} %); the faster measured paths run at the slowest path's delay in the live block (worst error over every path {:.1} %); {edge_txt}",
                    eng(f.measured.1).trim(),
                    eng(f.live_slow).trim(),
                    f.rel * 100.0,
                    f.other_rel * 100.0
                )
            } else {
                format!("{base}; {edge_txt}")
            }
        }
    };
    let err = sig(delay_err);
    let limit = MAX_DELAY_ERR;
    let nm = |v: &[usize]| v.iter().map(|&k| names[k].clone()).collect::<Vec<_>>().join(" ");
    let ns = |x: f64| format!("{}s", eng(x).trim());
    // the long text: every measured edge, the fitted edge time, the floor and the pin map; the short user sentence is
    // built around the figures a user knows (rows, pins, outputs, delay, error) from the same numbers
    let detail = format!(
        "combinational truth table measured in ngspice at {vdd} V: all {} input patterns of {} input pin{} ({}) against {} output{} ({}){}. Live block `gate` {variant}, family {fam}, {delay_txt}.",
        1u32 << ni,
        ni,
        if ni == 1 { "" } else { "s" },
        nm(&c.inputs),
        no,
        if no == 1 { "" } else { "s" },
        nm(&c.outputs),
        if t.tri > 0 { format!(", {} output{} also release{} to high impedance", t.tri, if t.tri == 1 { "" } else { "s" }, if t.tri == 1 { "s" } else { "" }) } else { String::new() },
    );
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(format!("truth table over all {} input patterns", 1u32 << ni));
    ht.figure(format!("{ni} input{} and {no} output{}", if ni == 1 { "" } else { "s" }, if no == 1 { "" } else { "s" }));
    if t.tri > 0 {
        ht.figure(format!("{} output{} release{} to high impedance", t.tri, if t.tri == 1 { "" } else { "s" }, if t.tri == 1 { "s" } else { "" }));
    }
    match &fit {
        None => {
            ht.figure("delay the family value");
        }
        Some(f) if f.over_limit => {
            ht.figure(format!(
                "delay {} measured and {} live on the slowest path, error {:.1} % over the 20 % limit",
                ns(f.measured.1),
                ns(f.live_slow),
                f.rel * 100.0
            ));
            ht.not_modelled("the delay within the 20 % limit");
        }
        Some(f) if f.slowest => {
            ht.figure(format!("delay {} fitted to the slowest path, error {:.1} % within the 20 % limit", ns(f.tpd), f.rel * 100.0));
            ht.not_modelled("a separate delay for each output");
        }
        Some(f) if f.rel <= MAX_DELAY_ERR => {
            ht.figure(format!("delay {} fitted, error {:.1} % within the 20 % limit", ns(f.tpd), f.rel * 100.0));
        }
        Some(f) => {
            // a table whose relative error is over the limit but whose absolute error is under the floor (2 ns, or 5 %
            // of the family's default delay): an ideal vendor edge met by the engine's shortest edge
            ht.figure(format!("delay {} fitted, error {:.1} % within the {} tolerance", ns(f.tpd), f.rel * 100.0, ns(f.floor)));
        }
    }
    if data && t.tri > 0 {
        ht.not_modelled("a separate delay for the released outputs");
    }
    let how = ht.how();
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "gate".into(),
        equiv: Some(json!({ "type": "gate", "variant": variant, "p": p, "pins": pins })),
        err,
        max: err,
        band: (0.0, 0.0),
        limit,
        over_limit,
        class: over_limit.then(|| "functional".to_string()),
        how,
        detail,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_level_beyond_the_rails_is_not_a_logic_level() {
        assert_eq!(lvl3(5.0, 4.9, 5.0), Some(L3::H));
        assert_eq!(lvl3(0.0, 0.1, 5.0), Some(L3::L));
        assert_eq!(lvl3(0.1, 4.9, 5.0), Some(L3::Z));
        assert_eq!(lvl3(5000.0, 5000.0, 5.0), None);
        assert_eq!(lvl3(-5000.0, -5000.0, 5.0), None);
        assert_eq!(lvl3(0.0, 5000.0, 5.0), None);
    }

    #[test]
    fn output_names() {
        for n in ["Y", "1Y3", "Y0", "Q7", "QA", "QH", "O3", "OUT", "Z", "YBAR", "1Y1", "SUM", "ZA", "ZB", "YA", "YB"] {
            assert!(out_name(n), "{n}");
        }
        for n in ["A", "B", "G1BAR", "S0", "1A2", "SEL", "OEZ", "VCC", "D0", "EN", "OE", "OC", "STROBE", "I0A", "A_BAR"] {
            assert!(!out_name(n), "{n}");
        }
    }

    #[test]
    fn clock_names() {
        for n in ["CLK", "clk", "CP", "CP1", "CPBAR", "CKI", "CLK_I", "Clock", "LE", "LATCH"] {
            assert!(clock_name(n), "{n}");
        }
        for n in ["A", "G1BAR", "CLR", "OEZ", "CN", "C", "D0", "STROBE"] {
            assert!(!clock_name(n), "{n}");
        }
    }

    #[test]
    fn a_delay_is_fitted_to_the_edges_that_change() {
        // data edges with no offset: 10, 12 and 14 ns measured. The worst relative error is least when the model is
        // the harmonic mean of the shortest and longest, 11.667 ns, which leaves 16.7 % on both ends.
        let mut offs = [0.0; 6];
        let d = [(EdgeKind::Rise, 10e-9), (EdgeKind::Fall, 12e-9), (EdgeKind::Rise, 14e-9)];
        let (tpd, err) = fit_delay(&d, &offs).unwrap();
        assert!((tpd - 11.667e-9).abs() < 0.02e-9, "{tpd}");
        assert!((err - 0.1667).abs() < 0.002, "{err}");
        assert!(err < MAX_DELAY_ERR + 1e-9);
        // an edge shorter than the family's crossing offset: tpd stays at 0 and the error is the shortfall
        let (tpd, err) = fit_delay(&[(EdgeKind::Rise, 2e-9)], &[3e-9; 6]).unwrap();
        assert_eq!(tpd, 0.0);
        assert!((err - 0.5).abs() < 1e-9, "{err}");
        assert!(fit_delay(&[], &offs).is_none());
        // a release crosses late (offset 7 ns) and a drive-on early (offset 1 ns): a 10 ns delay of each implies
        // tpd 3 ns and 9 ns, so the least worst error is at tpd 6 ns with 30 % either way
        offs = [0.0, 0.0, 7e-9, 0.0, 0.0, 1e-9];
        let d = [(EdgeKind::HiRel, 10e-9), (EdgeKind::LoDrive, 10e-9)];
        let (tpd, err) = fit_delay(&d, &offs).unwrap();
        assert!((tpd - 6e-9).abs() < 0.05e-9, "{tpd}");
        assert!((err - 0.3).abs() < 0.01, "{err}");
    }

    #[test]
    fn a_delay_fit_has_a_floor_fits_the_slowest_path_and_keeps_an_over_limit_table() {
        let edge = |k: EdgeKind, d: f64| MeasuredEdge { kind: k, d, tr: 0.2e-9 };
        let offs = [0.0; 6];
        // an ideal gate: 0.15 ns and 0.05 ns paths, 50 % apart at the minimax tpd (0.075 ns), but only 0.075 ns absolute:
        // the 2 ns floor passes it, so it is an all-edges fit and not over its limit
        let d = [edge(EdgeKind::Rise, 0.15e-9), edge(EdgeKind::Fall, 0.05e-9)];
        let f = fit_table_delay(&d, &offs, 0.2e-9, 9e-9).unwrap();
        assert!(!f.slowest && !f.over_limit, "{f:?}");
        assert!((f.tpd - 0.075e-9).abs() < 0.002e-9, "{f:?}");
        assert!((f.rel - 0.5).abs() < 0.01 && f.abs < 2e-9, "{f:?}");
        assert_eq!(f.measured, (0.05e-9, 0.15e-9));
        // 10 ns and 20 ns paths: one tpd cannot put both within 20 % (the minimax tpd 13.33 ns leaves 33 % either way and
        // 6.7 ns absolute, over the floor). The unit takes one tpd for all outputs, so the fit goes to the slowest path:
        // tpd 20 ns, 0 % on the 20 ns path, and the 10 ns path runs at 20 ns (worst error over every path 100 %)
        let d = [edge(EdgeKind::Rise, 10e-9), edge(EdgeKind::Fall, 20e-9)];
        let f = fit_table_delay(&d, &offs, 20e-9, 9e-9).unwrap();
        assert!(f.slowest && !f.over_limit, "{f:?}");
        assert!((f.tpd - 20e-9).abs() < 0.01e-9, "{f:?}");
        assert_eq!(f.fitted, 1);
        assert!((f.rel - 0.0).abs() < 1e-9, "{f:?}");
        assert!((f.other_rel - 1.0).abs() < 0.01, "{f:?}");
        assert!((f.live_slow - 20e-9).abs() < 0.01e-9 && f.measured == (10e-9, 20e-9), "{f:?}");
        // the floor is 5 % of the family's default delay when that is more than 2 ns: 100 ns default (CD4000) gives 5 ns,
        // so 6 ns and 10 ns paths (2.5 ns absolute, 25 % relative) pass as an all-edges fit under the floor; with a 9 ns
        // default the same edges are 2.5 ns absolute (over 2 ns) and go to the slowest path
        let d = [edge(EdgeKind::Rise, 6e-9), edge(EdgeKind::Fall, 10e-9)];
        let f = fit_table_delay(&d, &offs, 6e-9, 100e-9).unwrap();
        assert!(!f.slowest && !f.over_limit && (f.floor - 5e-9).abs() < 1e-12, "{f:?}");
        let f = fit_table_delay(&d, &offs, 6e-9, 9e-9).unwrap();
        assert!(f.slowest && !f.over_limit && (f.tpd - 10e-9).abs() < 0.01e-9, "{f:?}");
        // still over after the slowest path: a 1..1.5 ns path whose live edge cannot cross before 10 ns (the edge's own
        // crossing offset at the fitted edge time): the table is kept, over its limit, with the measured and live delay
        let mut offs = [0.0; 6];
        offs[0] = 10e-9;
        let d = [edge(EdgeKind::Rise, 1.0e-9), edge(EdgeKind::Rise, 1.5e-9)];
        let f = fit_table_delay(&d, &offs, 20e-9, 9e-9).unwrap();
        assert!(f.over_limit && f.slowest, "{f:?}");
        assert_eq!(f.tpd, 0.0);
        assert!((f.measured.1 - 1.5e-9).abs() < 1e-12 && (f.live_slow - 10e-9).abs() < 1e-12, "{f:?}");
        assert!(f.abs > f.floor, "{f:?}");
    }

    #[test]
    fn hex_is_little_endian() {
        assert_eq!(hex_bits(&[true, false, false, true, false, true, false, false]), "92");
        assert_eq!(hex_bits(&[true, true]), "3");
    }

    #[test]
    fn pins_by_name_and_role_run() {
        let n = names("A B S Y VCC GND");
        let c = comb_pins(&n, &[3]).unwrap();
        assert_eq!(c.inputs, vec![0, 1, 2]);
        assert_eq!(c.outputs, vec![3]);
        assert_eq!((c.vcc, c.gnd), (Some(4), Some(5)));
        // a found output joins the named ones
        let c = comb_pins(&n, &[2, 3]).unwrap();
        assert_eq!(c.outputs, vec![2, 3]);
        // no input left, or no output
        assert!(comb_pins(&names("Y Q"), &[]).is_none());
        assert!(comb_pins(&names("A B C"), &[]).is_none());
    }

    #[test]
    fn pulse_patterns_count_in_binary() {
        for e in 0..16u32 {
            let v: u32 = (0..4).map(|j| (bitn(e, 1 << j) as u32) << j).sum();
            assert_eq!(v, e);
        }
    }
}
