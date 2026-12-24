//! Pre-solve checks: exact diagnostics before any matrix is built.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::circuit::Circuit;
use crate::diag::{codes, Diag};
use crate::math::CrMath as _;
use crate::params;

/// Warning: a floating island that is normal on real boards (isolated ground, open connector).
pub const W_FLOATING_NET: &str = "W_FLOATING_NET";
/// Note: a part is bypassed (`"bypass": "open"` or `"short"`), so the simulation leaves it out.
pub const W_BYPASSED: &str = "W_BYPASSED";

/// Warning: after the operating point, a node whose total small-signal conductance to everything else is below
/// [`LEAKAGE_G`]: only leakage (or the gmin shunts) sets its voltage, so the value is not reliable.
pub const W_LEAKAGE_NODE: &str = "W_LEAKAGE_NODE";

/// Conductance (S) under which a node counts as set by leakage only. gmin is 1e-12 S (ngspice's too), so a node held
/// by gmin alone sits 100 times under it. 1e-10 S is a 10 GOhm resistor: any resistor a designer places (even the
/// 1 GOhm the fix suggests) is above it, and the leakage of an off junction or an off MOSFET (pS to tens of pS) below.
pub const LEAKAGE_G: f64 = 1e-10;

/// Pin index meaning "internally tied to ground" in DC groups.
pub const GND: usize = usize::MAX;

/// How a part conducts at DC, for the graph checks.
pub struct DcInfo {
    /// Sets of pins joined by a DC path inside the part (GND = ground).
    pub groups: Vec<Vec<usize>>,
    /// Pin pairs that act as ideal voltage constraints (V-source, ideal inductor).
    pub vbranches: Vec<(usize, usize)>,
    /// Pin pairs that are ideal current sources (+ pin, - pin).
    pub ibranches: Vec<(usize, usize)>,
    /// Pins that are normal to leave unconnected.
    pub optional: Vec<usize>,
}

fn g(groups: &[&[usize]]) -> Vec<Vec<usize>> {
    groups.iter().map(|s| s.to_vec()).collect()
}

/// POLY sources with several current controls: every sense port after the first is a 0 V branch too.
fn poly_senses(d: &mut DcInfo, pins: usize) {
    for k in 2..pins / 2 {
        d.groups.push(vec![2 * k, 2 * k + 1]);
        d.vbranches.push((2 * k, 2 * k + 1));
    }
}

pub fn dc_info(part: &crate::circuit::Part) -> DcInfo {
    if let Some(d) = crate::devices::ext::dc_info(part) {
        return d;
    }
    let n = part.pins.len();
    let mut d = DcInfo { groups: vec![], vbranches: vec![], ibranches: vec![], optional: vec![] };
    match part.kind.as_str() {
        "res" | "switch" | "fuse" | "diode" | "led" => d.groups = g(&[&[0, 1]]),
        "pot" => d.groups = g(&[&[0, 1, 2]]),
        "ind" => {
            d.groups = g(&[&[0, 1]]);
            if part.num("dcr", 0.0) == 0.0 {
                d.vbranches.push((0, 1));
            }
        }
        "xfmr" => {
            // windings carry a 1 µΩ resistance in the model
            d.groups = g(&[&[0, 1], &[2, 3]]);
        }
        // every winding is a DC path of its own (each carries at least 1 uOhm); the core joins none of them
        "xfmr_wdg" => d.groups = crate::devices::xfmr_wdg::dc_groups(part),
        // each winding carries a nano-ohm at DC: its two pins are one group, the matrix joins no two windings
        "ind_matrix" => d.groups = (0..n / 2).map(|k| vec![2 * k, 2 * k + 1]).collect(),
        "vswitch" => d.groups = g(&[&[0, 1], &[2, 3]]),
        "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" => {
            d.groups = g(&[&[0, 1]]);
            d.vbranches.push((0, 1));
        }
        "battery" => {
            d.groups = g(&[&[0, 1]]);
            if part.num("r", 0.05) == 0.0 {
                d.vbranches.push((0, 1));
            }
        }
        "idc" | "isin" | "ifunc" => d.ibranches.push((0, 1)),
        "cap" => {}
        "vcvs" => {
            d.groups = g(&[&[0, 1]]);
            d.vbranches.push((0, 1));
        }
        "vccs" => d.ibranches.push((0, 1)),
        // behavioural source: a voltage (out = v) or current (out = i) output; the control pins draw nothing; every sense
        // pair at the end of the pins is a 0 V branch
        "bsrc" => {
            if part.str("out").is_some_and(|s| s.trim().eq_ignore_ascii_case("v")) {
                d.groups.push(vec![0, 1]);
                d.vbranches.push((0, 1));
            } else {
                d.ibranches.push((0, 1));
            }
            let ns = crate::devices::bsrc::senses_of(part).min(n.saturating_sub(2) / 2);
            for k in 0..ns {
                let (a, b) = (n - 2 * ns + 2 * k, n - 2 * ns + 2 * k + 1);
                d.groups.push(vec![a, b]);
                d.vbranches.push((a, b));
            }
            d.optional = (2..n - 2 * ns).collect();
        }
        // a digital network: a source to ground at every output pin, its inputs draw nothing
        "dnet" => {
            for k in crate::devices::dnet::output_pins(part).into_iter().filter(|&k| k < n) {
                d.groups.push(vec![k, GND]);
            }
        }
        // the sense port is a 0 V branch (a short at DC); the output a voltage (ccvs) or current (cccs) source
        "ccvs" => {
            d.groups = g(&[&[0, 1], &[2, 3]]);
            d.vbranches.push((0, 1));
            d.vbranches.push((2, 3));
            poly_senses(&mut d, n);
        }
        "cccs" => {
            d.groups = g(&[&[2, 3]]);
            d.ibranches.push((0, 1));
            d.vbranches.push((2, 3));
            poly_senses(&mut d, n);
        }
        "gnd" => d.groups = g(&[&[0, GND]]),
        "npn" | "pnp" | "igbt" => d.groups = g(&[&[0, 1, 2]]),
        "njf" | "pjf" => d.groups = g(&[&[0, 1, 2]]),
        "nmos" | "pmos" => {
            // gate is insulated
            if n >= 4 {
                d.groups = g(&[&[0, 2, 3]]);
            } else {
                d.groups = g(&[&[0, 2]]);
            }
        }
        "opamp" => {
            // inputs: differential input resistance; output driven vs ground
            let mut gs = vec![vec![0, 1], vec![2, GND]];
            if n >= 5 {
                gs.push(vec![3, 4, GND]);
            }
            if n >= 6 {
                if part.variant.as_deref() == Some("sd") {
                    // en is an input
                } else {
                    d.optional.extend(5..n);
                }
            }
            d.groups = gs;
        }
        "comparator" => d.groups = g(&[&[0, 1], &[2, GND], &[3, 4, GND]]),
        "vref" => {
            if part.variant.as_deref() == Some("shunt") {
                d.groups = g(&[&[0, 1, 2]]);
            } else {
                d.groups = g(&[&[0, 1]]);
            }
        }
        "timer555" => d.groups = g(&[&[0, 4, 6, 7, GND], &[2, GND]]),
        // the isolated form: gnd2 is tied to gnd through the barrier (r_iso), so all four pins are one DC group
        "reg" if part.pins.len() == 4 => d.groups = g(&[&[0, 1, 2, 3]]),
        "reg" => d.groups = g(&[&[0, 1, 2]]),
        "not" => d.groups = g(&[&[1, GND]]),
        "and" | "or" | "nand" | "nor" | "xor" => d.groups = g(&[&[2, GND]]),
        "dff" => d.groups = g(&[&[2, GND], &[3, GND]]),
        "counter4" => d.groups = g(&[&[1, GND], &[2, GND], &[3, GND], &[4, GND]]),
        "dlatch" | "srlatch" => d.groups = g(&[&[2, GND], &[3, GND]]),
        // set and reset are active high: an open pin reads low (inactive)
        "jkff" => {
            d.groups = g(&[&[5, GND], &[6, GND]]);
            d.optional = vec![3, 4];
        }
        "tff" => {
            d.groups = g(&[&[4, GND], &[5, GND]]);
            d.optional = vec![2, 3];
        }
        "pwmgen" => d.groups = g(&[&[1, 2]]),
        "ctrl" => d.groups = vec![(0..n).collect()],
        "probe" | "label" => d.optional = (0..n).collect(),
        "subckt" => match crate::devices::subckt::equiv_units(part) {
            Some(Ok(units)) => {
                // a network package's pin past its internal nodes is the circuit ground
                let gnd_pin = n + crate::devices::subckt::equiv_nodes(part);
                for (inner, map) in &units {
                    let di = dc_info(inner);
                    let m = |k: usize| if k == GND { GND } else { map.get(k).copied().map(|x| if x == gnd_pin { GND } else { x }).unwrap_or(GND) };
                    d.groups.extend(di.groups.iter().map(|g| g.iter().map(|&k| m(k)).collect::<Vec<_>>()));
                    // a branch to an internal node of a network package (index n and up) has no pin to report
                    d.vbranches.extend(di.vbranches.iter().map(|&(a, b)| (m(a), m(b))).filter(|&(a, b)| (a == GND || a < n) && (b == GND || b < n)));
                    d.ibranches.extend(di.ibranches.iter().map(|&(a, b)| (m(a), m(b))).filter(|&(a, b)| (a == GND || a < n) && (b == GND || b < n)));
                }
                // groups that meet at an internal node of the package are one group (its pins reach each other through it)
                merge_internal_groups(&mut d.groups, n);
                d.optional = (0..n).filter(|k| !units.iter().any(|u| u.1.contains(k))).collect();
            }
            // open pins: 1 GΩ to the box's GND pin (else to ground) in the model; unconnected pins are normal
            _ => {
                d.groups = match crate::devices::subckt::ground_pin(part) {
                    Some(g) => vec![(0..n).collect(), vec![g, GND]],
                    None => (0..n).map(|k| vec![k, GND]).collect(),
                };
                d.optional = (0..n).collect();
            }
        },
        // behavioural blocks: every pin has a path (input leak / output source) to the block's gnd pin
        "adc" => {
            d.groups = vec![(0..n).collect()];
            d.optional.push(1);
        }
        "dac" | "sh" | "vco" | "pfd" | "divider" | "pid" | "filter" | "lut" | "deadtime" | "softstart" | "uvlo" | "ocp" | "fsm" => d.groups = vec![(0..n).collect()],
        _ => d.groups = vec![(0..n).collect()],
    }
    // drop groups that refer to pins the part does not have
    for gr in d.groups.iter_mut() {
        gr.retain(|&p| p == GND || p < n);
    }
    d
}

/// Join the groups that share an internal node (an index `n` or above, a network package's own node) and drop those nodes.
fn merge_internal_groups(groups: &mut Vec<Vec<usize>>, n: usize) {
    if !groups.iter().flatten().any(|&k| k != GND && k >= n) {
        return;
    }
    loop {
        let mut joined = false;
        'outer: for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                if groups[i].iter().any(|&k| k != GND && k >= n && groups[j].contains(&k)) {
                    let g = groups.remove(j);
                    groups[i].extend(g);
                    joined = true;
                    break 'outer;
                }
            }
        }
        if !joined {
            break;
        }
    }
    for g in groups.iter_mut() {
        g.retain(|&k| k == GND || k < n);
        g.sort_unstable();
        g.dedup();
    }
    groups.retain(|g| !g.is_empty());
}

/// Every check. Errors and warnings, ordered by severity of cause.
pub fn check(c: &Circuit) -> Vec<Diag> {
    let mut out = check_all(c);
    note_bypassed(c, &mut out);
    out
}

/// A bypassed part (`"bypass"`, circuit.rs `take_bypassed`) gets one note (W_BYPASSED), and a floating net, an open
/// pin or a short it causes says so: "R5 is bypassed (open), so net N@4,0 floats".
fn note_bypassed(c: &Circuit, out: &mut Vec<Diag>) {
    if c.bypassed.is_empty() {
        return;
    }
    for d in out.iter_mut() {
        let floats = matches!(d.code.as_str(), codes::E_FLOATING_NET | W_FLOATING_NET | codes::E_UNCONNECTED_PIN | codes::E_ISRC_OPEN);
        let shorts = matches!(d.code.as_str(), codes::W_PART_SHORTED | codes::E_VSRC_SHORT | codes::E_VSRC_LOOP);
        if !floats && !shorts {
            continue;
        }
        let nets: BTreeSet<usize> = d.at.iter().filter_map(|&q| c.net_at(q)).collect();
        let mut causes: Vec<(String, String)> = Vec::new();
        for b in &c.bypassed {
            let Some(n) = b.pins.iter().filter_map(|&q| c.net_at(q)).find(|n| nets.contains(n)) else { continue };
            let why = if b.mode == crate::circuit::BYPASS_SHORT {
                if !shorts {
                    continue;
                }
                format!("{} is bypassed (short), so its two pins are one net, {}.", b.id, c.net_name(n))
            } else {
                if !floats {
                    continue;
                }
                if d.code == codes::E_UNCONNECTED_PIN {
                    format!("{} is bypassed (open), so nothing else reaches net {}.", b.id, c.net_name(n))
                } else {
                    format!("{} is bypassed (open), so net {} floats.", b.id, c.net_name(n))
                }
            };
            causes.push((b.id.clone(), why));
        }
        if causes.is_empty() {
            continue;
        }
        let ids: Vec<String> = causes.iter().map(|(id, _)| id.clone()).collect();
        for (_, why) in &causes {
            d.message = format!("{} {why}", d.message.trim_end());
        }
        let mut fix = d.fix.clone();
        if let Some(f) = fix.get_mut(0..1) {
            f.make_ascii_lowercase();
        }
        d.fix = format!("Put {} back in the circuit (Inspector, Simulation: In circuit), or {fix}", join_and(&ids));
        for id in ids {
            if !d.parts.contains(&id) {
                d.parts.push(id);
            }
        }
    }
    for b in &c.bypassed {
        let msg = if b.mode == crate::circuit::BYPASS_SHORT {
            format!("{} is bypassed (short): the simulation joins its two pins with a wire and leaves the part out.", b.id)
        } else {
            format!("{} is bypassed (open): the simulation leaves it out, as if it were not fitted.", b.id)
        };
        out.push(Diag::warning(W_BYPASSED, msg, format!("Put {} back in the circuit: Inspector, Simulation, In circuit.", b.id)).with_parts([b.id.clone()]).with_at(b.pins.clone()));
    }
}

fn check_all(c: &Circuit) -> Vec<Diag> {
    let mut out = c.load_diags.clone();
    check_structure(c, &mut out);
    if out.iter().any(|d| d.code == codes::E_MODEL) {
        return out;
    }
    for p in &c.parts {
        params::check_part(p, &mut out);
        params::unknown_key_notes(p, &mut out);
    }
    if !c.has_ground {
        let iso: BTreeSet<String> = c.parts.iter().filter(|p| p.kind == "gnd").filter_map(|p| crate::circuit::gnd_domain(&p.p)).collect();
        let mut d = if iso.is_empty() {
            Diag::error(codes::E_NO_GROUND, "The circuit has no ground.", "Place a ground symbol on the 0 V net.")
        } else {
            let names: Vec<String> = iso.into_iter().collect();
            Diag::error(
                codes::E_NO_GROUND,
                format!("The circuit has only isolated grounds ({}) and no main ground.", names.join(", ")),
                "Place an unnamed ground symbol on the main 0 V net.",
            )
        };
        // highlight the minus pin of the first source, a natural place for ground
        if let Some(p) = c.parts.iter().find(|p| p.kind.starts_with('v') && p.pins.len() >= 2) {
            d = d.with_parts([p.id.clone()]).with_at([p.pins[1]]);
        }
        out.push(d);
        return out;
    }
    for p in c.parts.iter().filter(|p| p.kind == "subckt") {
        crate::devices::subckt::diags(p, &mut out);
    }
    // DC connectivity per part, computed once (the checks below are linear in pins)
    let infos: Vec<DcInfo> = c.parts.iter().map(dc_info).collect();
    check_iso_grounds(c, &mut out);
    check_unconnected(c, &infos, &mut out);
    check_vsrc(c, &infos, &mut out);
    check_shorted_parts(c, &mut out);
    check_floating(c, &infos, &mut out);
    check_floating_inputs(c, &infos, &mut out);
    out
}

/// W_FLOATING_INPUT: an input that nothing sets (pin_roles.rs: logic inputs, transistor gates, amplifier inputs, enable
/// pins...). Its net needs a DC path to a defined level: ground, a source or a driving output, through parts that
/// conduct at DC. Not a path: a capacitor, an open switch (its roff counts for the other checks), another input, an
/// open-drain output. One warning per part. A net E_FLOATING_NET already reports is left to that error.
fn check_floating_inputs(c: &Circuit, infos: &[DcInfo], out: &mut Vec<Diag>) {
    let roles: Vec<crate::pin_roles::Roles> = c.parts.iter().map(crate::pin_roles::roles).collect();
    if roles.iter().all(|r| r.inputs.is_empty()) {
        return;
    }
    let nn = c.nets.len();
    let mut parent: Vec<usize> = (0..nn).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    for (pi, p) in c.parts.iter().enumerate() {
        let r = &roles[pi];
        // the contacts closed in the file's lever position; a core switch by `closed`
        let groups: Vec<Vec<usize>> = match p.kind.as_str() {
            "sw" => crate::devices::ext::switch::closed_pairs(p).into_iter().map(|(a, b)| vec![a, b]).collect(),
            "switch" if p.num("closed", 1.0) == 0.0 => Vec::new(),
            _ => infos[pi].groups.clone(),
        };
        // a current source drives its nets, as in check_floating: a current into a capacitor (an integrator, a
        // charge pump's loop filter) sets the node
        let groups = groups.into_iter().chain(infos[pi].ibranches.iter().map(|&(a, b)| vec![a, b]));
        for gr in groups {
            let nets: Vec<usize> = gr
                .iter()
                .filter(|&&k| k == GND || !(r.inputs.contains(&k) || r.od.contains(&k)))
                .filter_map(|&k| if k == GND { Some(0) } else { p.nets.get(k).copied() })
                .collect();
            for w in nets.windows(2) {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    // a net another sheet drives (a sheet port, a label of its name) counts as set
    let mut set = vec![false; nn];
    set[find(&mut parent, 0)] = true;
    let ports: BTreeSet<&str> = c.file.ports.iter().map(|l| l.name.as_str()).collect();
    for q in c.file.ports.iter().map(|l| l.at).chain(c.file.labels.iter().filter(|l| ports.contains(l.name.as_str())).map(|l| l.at)) {
        if let Some(n) = c.net_at(q) {
            let r = find(&mut parent, n);
            set[r] = true;
        }
    }
    let reported: BTreeSet<usize> = out
        .iter()
        .filter(|d| d.code == codes::E_FLOATING_NET || d.code == W_FLOATING_NET)
        .flat_map(|d| d.at.iter().filter_map(|&q| c.net_at(q)))
        .collect();
    for (pi, p) in c.parts.iter().enumerate() {
        let r = &roles[pi];
        if r.inputs.is_empty() {
            continue;
        }
        let open: Vec<usize> = r
            .inputs
            .iter()
            .copied()
            .filter(|&k| {
                let Some(&n) = p.nets.get(k) else { return false };
                let root = find(&mut parent, n);
                !set[root] && !reported.contains(&n)
            })
            .collect();
        if open.is_empty() {
            continue;
        }
        let names = crate::pin_roles::names(p);
        let shown: Vec<String> = open.iter().map(|&k| crate::pin_roles::shown(names.get(k).map(String::as_str).unwrap_or(&(k + 1).to_string()))).collect();
        let (msg, fix) = if r.gate {
            (format!("{} gate is floating.", p.id), "Add a gate pull-down or drive the gate.")
        } else if open.len() == r.inputs.len() && open.len() > 1 {
            (format!("{} inputs floating.", p.id), "Add a pull-down or pull-up.")
        } else {
            (format!("{} {} floating.", p.id, shown.join(", ")), "Add a pull-down or pull-up.")
        };
        out.push(Diag::warning(codes::W_FLOATING_INPUT, msg, fix).with_parts([p.id.clone()]).with_at(open.iter().map(|&k| p.pins[k])));
    }
}

fn check_structure(c: &Circuit, out: &mut Vec<Diag>) {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for p in &c.parts {
        if !seen.insert(p.id.as_str()) {
            out.push(
                Diag::error(
                    codes::E_PARAM,
                    format!("Two parts have the id {}.", p.id),
                    format!("Rename one of the {} parts.", p.id),
                )
                .with_parts([p.id.clone()])
                .with_at(p.pins.first().copied()),
            );
        }
        if params::dynamic_pins(&p.kind) {
            let want = params::pin_names_of(p).map(|v| v.len()).unwrap_or(0);
            if p.pins.len() != want {
                let how = match p.kind.as_str() {
                    "ctrl" | "fsm" => format!(
                        "with inputs = {} and outputs = {} it needs {}",
                        p.num("inputs", 2.0).max(0.0) as usize,
                        p.num("outputs", 2.0).max(0.0) as usize,
                        want
                    ),
                    "adc" | "dac" => format!("with bits = {} it needs {}", p.num("bits", 8.0).round(), want),
                    "xfmr_wdg" => format!("its windings define {}", want),
                    _ => format!("its pinout lists {}", want),
                };
                let fix = match p.kind.as_str() {
                    "ctrl" | "fsm" => format!("Set inputs/outputs of {} to match its pins.", p.id),
                    "adc" | "dac" => format!("Set bits of {} to match its pins.", p.id),
                    "xfmr_wdg" => format!("Change the windings of {} back, or re-place it from the library.", p.id),
                    _ => format!("Make the pinout of {} list one name per pin.", p.id),
                };
                out.push(
                    Diag::error(codes::E_MODEL, format!("{} ({}) has {} pins, but {}.", p.id, p.kind, p.pins.len(), how), fix)
                        .with_parts([p.id.clone()])
                        .with_at(p.pins.iter().copied()),
                );
            }
            continue;
        }
        if params::pin_names(&p.kind, p.variant.as_deref()).is_none() {
            out.push(
                Diag::error(
                    codes::E_MODEL,
                    format!("{} has type {}, which the engine does not support.", p.id, p.kind),
                    format!("Replace {} with a supported part type.", p.id),
                )
                .with_parts([p.id.clone()])
                .with_at(p.pins.first().copied()),
            );
            continue;
        }
        let counts = params::pin_counts(&p.kind, p.variant.as_deref());
        if !counts.contains(&p.pins.len()) {
            let want: Vec<String> = counts.iter().map(|n| n.to_string()).collect();
            out.push(
                Diag::error(
                    codes::E_MODEL,
                    format!("{} ({}) has {} pins. This type needs {}.", p.id, p.kind, p.pins.len(), want.join(" or ")),
                    format!("Re-place {} from the library.", p.id),
                )
                .with_parts([p.id.clone()])
                .with_at(p.pins.iter().copied()),
            );
        }
    }
}

/// Isolated ground domains (rule 3a) must stay apart from the main ground and from each other: a wire, label
/// or tie that joins them makes one net, and the isolation is gone.
fn check_iso_grounds(c: &Circuit, out: &mut Vec<Diag>) {
    // net -> domains on it, with their symbols
    let mut on: BTreeMap<usize, BTreeMap<String, Vec<usize>>> = BTreeMap::new();
    for (i, p) in c.parts.iter().enumerate() {
        if let (true, Some(d), Some(&n)) = (p.kind == "gnd", crate::circuit::gnd_domain(&p.p), p.nets.first()) {
            on.entry(n).or_default().entry(d).or_default().push(i);
        }
    }
    for (n, doms) in on {
        let ids: Vec<String> = doms.values().flatten().map(|&i| c.parts[i].id.clone()).collect();
        let at: Vec<[i32; 2]> = doms.values().flatten().filter_map(|&i| c.parts[i].pins.first().copied()).collect();
        let names: Vec<&str> = doms.keys().map(String::as_str).collect();
        let d = if n == 0 {
            Diag::warning(
                codes::W_ISO_TIED,
                format!("Isolated ground {} is joined to the main ground.", names.join(" and ")),
                format!("Remove the wire, label or tie that joins {} to GND, or clear the ground's name.", names.join(" / ")),
            )
        } else if names.len() > 1 {
            Diag::warning(
                codes::W_ISO_TIED,
                format!("Isolated grounds {} are joined into one net.", names.join(" and ")),
                "Remove the wire or label that joins them, or give their ground symbols the same name.",
            )
        } else {
            continue;
        };
        out.push(d.with_parts(ids).with_at(at));
    }
}

/// Model values no real part has (D35): the parameter ranges only ask for a positive number, so a diode with IS = 1e18 A
/// passed validate and the operating point then failed with E_NEWTON. IS is the reverse saturation current: the largest
/// power and Schottky diodes have about 1e-4 A (the leakage a datasheet gives is nA to mA), and a junction with IS of
/// an ampere or more has a forward voltage at or below 0 V at any current a part carries (Vf = N Vt ln(I / IS)). N, the
/// emission coefficient, is 1 to 2 for one junction and a few tens for a string of junctions modelled as one. Errors
/// at validate only: the analyses still run the values given (and name the part when they fail).
pub fn check_model_values(c: &Circuit, out: &mut Vec<Diag>) {
    const LIMITS: [(&[&str], &str, f64, &str); 4] = [
        (&["diode", "led"], "is", 1.0, "a real diode has 1e-15 to 1e-4 A"),
        (&["npn", "pnp"], "is", 1.0, "a real transistor has 1e-16 to 1e-9 A"),
        (&["diode", "led"], "n", 1000.0, "one junction has 1 to 2, a string of junctions modelled as one a few tens"),
        (&["npn", "pnp"], "nf", 1000.0, "a real transistor has about 1"),
    ];
    for p in &c.parts {
        for (kinds, key, max, _real) in LIMITS {
            if !kinds.contains(&p.kind.as_str()) {
                continue;
            }
            let Some(x) = p.p.get(key).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(crate::params::parse_value))) else { continue };
            if x.is_finite() && x > max {
                out.push(
                    Diag::error(
                        codes::E_PARAM,
                        format!("{} parameter {key} = {} is far outside what a real part has. The limit is {}.", p.id, crate::diag::eng(x, "").trim(), crate::diag::eng(max, "").trim()),
                        format!("Check {} {key} for a unit or exponent slip.", p.id),
                    )
                    .with_parts([p.id.clone()])
                    .with_at(p.pins.first().copied()),
                );
            }
        }
    }
}

/// D33: the engine's E_SINGULAR at a net advises "Connect net X to ground", which is right for a floating net. When the
/// net has a DC path to ground the matrix is singular because it is too badly conditioned (values over 30 decades: a
/// 1e15 ohm and a 1e-15 ohm resistor on one net), and that advice sent the user looking for an open that is not there.
/// Such errors get the cause and a fix that names the extreme values.
pub fn explain_singular(c: &Circuit, mut errs: Vec<Diag>) -> Vec<Diag> {
    let advice = |d: &Diag| d.code == codes::E_SINGULAR && d.fix.starts_with("Connect net ");
    if !errs.iter().any(advice) {
        return errs;
    }
    // nets joined by DC paths (resistors, sources, inductors, closed switches), as `check_floating` builds them
    let nn = c.nets.len();
    let mut parent: Vec<usize> = (0..nn).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    for p in &c.parts {
        for gr in &dc_info(p).groups {
            let nets: Vec<usize> = gr.iter().filter_map(|&k| if k == GND { Some(0) } else { p.nets.get(k).copied() }).collect();
            for w in nets.windows(2) {
                let (ra, rb) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                if ra != rb {
                    parent[ra.max(rb)] = ra.min(rb);
                }
            }
        }
    }
    // the smallest and the largest resistance, the usual pair behind a matrix that spans many decades
    let rs: Vec<(&str, f64)> = c.parts.iter().filter(|p| p.kind == "res").filter_map(|p| p.p.get("r").and_then(|v| v.as_f64()).filter(|r| *r > 0.0).map(|r| (p.id.as_str(), r))).collect();
    let lo = rs.iter().cloned().min_by(|a, b| a.1.total_cmp(&b.1));
    let hi = rs.iter().cloned().max_by(|a, b| a.1.total_cmp(&b.1));
    for d in errs.iter_mut().filter(|d| advice(d)) {
        let name = d.fix.trim_start_matches("Connect net ").split(" to ground").next().unwrap_or("").to_string();
        let Some(n) = (1..nn).find(|&n| c.nets[n].name == name) else { continue };
        let r0 = find(&mut parent, 0);
        if find(&mut parent, n) != r0 {
            continue;
        }
        let spread = match (lo, hi) {
            (Some(a), Some(b)) if b.1 / a.1 > 1e9 => format!(
                " The resistances span {:.0} decades ({} {} to {} {}).",
                (b.1 / a.1).cr_log10(),
                a.0,
                crate::diag::eng(a.1, "Ω"),
                b.0,
                crate::diag::eng(b.1, "Ω")
            ),
            _ => String::new(),
        };
        d.message = format!("{} Net {name} has a DC path to ground, so it is not floating: the equations are too badly conditioned to solve in double precision.{spread}", d.message);
        d.fix = match (lo, hi) {
            (Some(a), Some(b)) if b.1 / a.1 > 1e9 => format!(
                "Bring the extreme values closer together: use a wire for {} or leave {} out (a resistance under a milliohm or over a gigaohm is rarely needed in a circuit simulation).",
                a.0, b.0
            ),
            _ => "Bring the extreme part values closer together (a resistance under a milliohm or over a gigaohm, a capacitance under a femtofarad), or replace them by a wire or an open.".to_string(),
        };
    }
    errs
}

fn net_pin_count(c: &Circuit, n: usize) -> usize {
    c.nets[n].pins.iter().filter(|r| c.parts[r.part].kind != "gnd").count()
}

/// Supply net names a misspelt label is checked against (lower case).
const SUPPLY_NAMES: [&str; 14] = ["vcc", "vdd", "vee", "vss", "gnd", "agnd", "dgnd", "avdd", "dvdd", "vbat", "vin", "vref", "3v3", "5v"];

/// `a` reads as a misspelling of the supply name `s` (both lower case, three letters or more): the same length, one
/// letter changed after the first (VCX, VDX for VCC, VDD). SS (soft start) or AIN are names of their own.
fn supply_typo(a: &str, s: &str) -> bool {
    let (a, s): (Vec<char>, Vec<char>) = (a.chars().collect(), s.chars().collect());
    a.len() == s.len() && a.len() >= 3 && a[0] == s[0] && a.iter().zip(&s).filter(|(x, y)| x != y).count() == 1
}

fn check_unconnected(c: &Circuit, infos: &[DcInfo], out: &mut Vec<Diag>) {
    // the (non-bus) label on each net. A label joins only the pins under labels of the same name: one that nothing else
    // carries (a lone or misspelt label, VCX for VCC) leaves its pin as open as no label at all (D06, check_drawing
    // already said so). A net named by a sheet port or a global joins pins of another sheet: those count as connected.
    let mut labeled: Vec<Option<&str>> = vec![None; c.nets.len()];
    for l in &c.file.labels {
        if !crate::hier::is_bus_name(&l.name) {
            if let Some(n) = c.net_at(l.at) {
                labeled[n] = Some(l.name.as_str());
            }
        }
    }
    let elsewhere = |name: &str| c.file.ports.iter().chain(&c.file.globals).any(|g| g.name == name);
    // A label on an output that nothing reads names a signal to probe (OUT, Q1 of a counter, SS): that is not a slip, and
    // the examples have about 270 of them. A lone label is one when it looks misspelt (the same name in another case as
    // another label, or a supply name with one letter changed: VCX for VCC), or when no pin of its part reaches anything
    // (a resistor between two labels nothing else carries)
    let names: Vec<&str> = c.file.labels.iter().map(|l| l.name.as_str()).collect();
    let misspelt = |name: &str| {
        let l = name.to_lowercase();
        names.iter().any(|o| *o != name && o.to_lowercase() == l) || SUPPLY_NAMES.iter().any(|s| supply_typo(&l, s))
    };
    let all_open = |pi: usize| {
        let p = &c.parts[pi];
        p.nets.iter().all(|&n| n != 0 && c.nets[n].pins.len() == 1 && c.nets[n].pins[0].part == pi)
    };
    for (pi, p) in c.parts.iter().enumerate() {
        if p.kind == "gnd" {
            continue;
        }
        let info = &infos[pi];
        for (k, &n) in p.nets.iter().enumerate() {
            if n == 0 || info.optional.contains(&k) {
                continue;
            }
            let net = &c.nets[n];
            let alone = net.pins.len() == 1 && net.pins[0].part == pi;
            if alone && labeled[n].is_some_and(|name| elsewhere(name) || !(misspelt(name) || all_open(pi))) {
                continue;
            }
            if alone {
                let (msg, fix) = match labeled[n] {
                    Some(name) => (
                        format!("{} is not connected: only label {name} is on it, and nothing else carries {name}.", p.pin_label(k)),
                        format!("Check the spelling of label {name} (a label joins only pins under labels of the same name), or wire {} to the circuit.", p.pin_label(k)),
                    ),
                    None => (format!("{} is not connected to anything.", p.pin_label(k)), format!("Wire {} to the circuit or delete the part.", p.pin_label(k))),
                };
                out.push(
                    Diag::warning(codes::E_UNCONNECTED_PIN, msg, fix)
                    .with_parts([p.id.clone()])
                    .with_at([p.pins[k]]),
                );
            }
        }
    }
}

/// A resistor, capacitor, diode or LED with both pins on one net does nothing: a wire runs across it (a part dropped on
/// a wire at a junction, or a wire drawn over it). Voltage sources and inductors have their own checks. Not on ground:
/// a part wired across a short to ground (the last section of a line shorted at its far end) is a design, not a slip.
fn check_shorted_parts(c: &Circuit, out: &mut Vec<Diag>) {
    for p in &c.parts {
        if !matches!(p.kind.as_str(), "res" | "cap" | "diode" | "led") || p.pins.len() != 2 || p.nets.len() != 2 || p.nets[0] != p.nets[1] || p.nets[0] == 0 {
            continue;
        }
        out.push(
            Diag::warning(
                codes::W_PART_SHORTED,
                format!("{} has both pins on net {}. It does nothing.", p.id, c.net_name(p.nets[0])),
                format!("Remove the wire across {} or move one of its pins.", p.id),
            )
            .with_parts([p.id.clone()])
            .with_at([p.pins[0], p.pins[1]]),
        );
    }
}

/// A pin's label, or the ground inside a network package's model ([`GND`] in a DcInfo branch).
fn gnd_label(p: &crate::circuit::Part, k: usize) -> String {
    if k == GND || k >= p.pins.len() {
        format!("{} (the ground inside its model)", p.id)
    } else {
        p.pin_label(k)
    }
}

/// A pin's grid point; the ground inside a model has none, so the part's first pin stands for it.
fn pin_at(p: &crate::circuit::Part, k: usize) -> [i32; 2] {
    p.pins.get(k).or(p.pins.first()).copied().unwrap_or([0, 0])
}

fn check_vsrc(c: &Circuit, infos: &[DcInfo], out: &mut Vec<Diag>) {
    // Edges: (net a, net b, part index)
    let mut edges = Vec::new();
    for (pi, p) in c.parts.iter().enumerate() {
        for &(a, b) in &infos[pi].vbranches {
            // a network package's unit on the circuit ground inside the model (GND)
            let net_of = |k: usize| if k == GND { 0 } else { p.nets[k] };
            let (na, nb) = (net_of(a), net_of(b));
            if na == nb {
                if p.kind == "ind" || p.kind == "xfmr" {
                    continue; // shorted inductor: harmless
                }
                out.push(
                    Diag::error(
                        codes::E_VSRC_SHORT,
                        format!(
                            "{} is shorted: {} and {} are both on net {}.",
                            p.id,
                            gnd_label(p, a),
                            gnd_label(p, b),
                            c.net_name(na)
                        ),
                        format!("Remove the wire across {} or move one of its pins.", p.id),
                    )
                    .with_parts([p.id.clone()])
                    .with_at([pin_at(p, a), pin_at(p, b)]),
                );
                continue;
            }
            edges.push((na, nb, pi));
        }
    }
    // spanning forest; an edge closing a cycle is a loop
    let nn = c.nets.len();
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nn];
    let mut parent: Vec<usize> = (0..nn).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    for &(a, b, pi) in &edges {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra == rb {
            // path a -> b in forest
            let path = forest_path(&adj, a, b);
            let mut ids: Vec<String> = path.iter().map(|&e| c.parts[e].id.clone()).collect();
            ids.push(c.parts[pi].id.clone());
            let all_ind = ids.iter().all(|id| {
                let k = &c.part(id).unwrap().kind;
                k == "ind" || k == "xfmr"
            });
            let msg = format!(
                "{} form a loop of {}. The current around it is undefined.",
                join_and(&ids),
                if all_ind { "ideal inductors" } else { "voltage sources and inductors" }
            );
            let fix = if all_ind {
                format!("Give {} a small dcr.", ids[0])
            } else {
                format!("Add a series resistor in the loop or remove one of {}.", join_and(&ids))
            };
            let at: Vec<[i32; 2]> = ids.iter().filter_map(|id| c.part(id).and_then(|p| p.pins.first().copied())).collect();
            out.push(Diag::error(codes::E_VSRC_LOOP, msg, fix).with_parts(ids).with_at(at));
        } else {
            parent[ra] = rb;
            adj[a].push((b, pi));
            adj[b].push((a, pi));
        }
    }
}

fn forest_path(adj: &[Vec<(usize, usize)>], a: usize, b: usize) -> Vec<usize> {
    let mut prev: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let mut q = VecDeque::new();
    q.push_back(a);
    prev.insert(a, (a, usize::MAX));
    while let Some(k) = q.pop_front() {
        if k == b {
            break;
        }
        for &(o, e) in &adj[k] {
            if let std::collections::btree_map::Entry::Vacant(v) = prev.entry(o) {
                v.insert((k, e));
                q.push_back(o);
            }
        }
    }
    let mut path = Vec::new();
    let mut k = b;
    while k != a {
        let Some(&(p, e)) = prev.get(&k) else { break };
        path.push(e);
        k = p;
    }
    path.reverse();
    path
}

pub(crate) fn join_and(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        2 => format!("{} and {}", v[0], v[1]),
        _ => format!("{} and {}", v[..v.len() - 1].join(", "), v[v.len() - 1]),
    }
}

fn check_floating(c: &Circuit, infos: &[DcInfo], out: &mut Vec<Diag>) {
    let nn = c.nets.len();
    let mut parent: Vec<usize> = (0..nn).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    let union = |p: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(p, a), find(p, b));
        if ra != rb {
            let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
            p[hi] = lo;
        }
    };
    let mut isrcs = Vec::new();
    for (pi, p) in c.parts.iter().enumerate() {
        let info = &infos[pi];
        for gr in &info.groups {
            let nets: Vec<usize> = gr.iter().map(|&k| if k == GND { 0 } else { p.nets[k] }).collect();
            for w in nets.windows(2) {
                union(&mut parent, w[0], w[1]);
            }
        }
        for &(a, b) in &info.ibranches {
            isrcs.push((pi, a, b));
        }
    }
    let mut suppressed: BTreeSet<usize> = BTreeSet::new();
    for &(pi, a, b) in &isrcs {
        let p = &c.parts[pi];
        let net_of = |k: usize| if k == GND { 0 } else { p.nets[k] };
        let (na, nb) = (net_of(a), net_of(b));
        let (ra, rb) = (find(&mut parent, na), find(&mut parent, nb));
        // a package can hold the path itself: a source at an output beside a resistor to its ground pin
        let inside = |k: usize| p.kind == "subckt" && infos[pi].groups.iter().any(|g| g.len() > 1 && g.contains(&k));
        let open_a = net_pin_count(c, na) <= 1 && na != 0 && !inside(a);
        let open_b = net_pin_count(c, nb) <= 1 && nb != 0 && !inside(b);
        if ra != rb || open_a || open_b {
            let r0 = find(&mut parent, 0);
            let which = if open_a {
                a
            } else if open_b || ra == r0 {
                b
            } else {
                a
            };
            let nw = net_of(which);
            out.push(
                Diag::error(
                    codes::E_ISRC_OPEN,
                    format!(
                        "{} has no DC path for its current: {} reaches only {}.",
                        p.id,
                        gnd_label(p, which),
                        if net_pin_count(c, nw) <= 1 { "nothing".to_string() } else { describe_open(c, nw, pi) }
                    ),
                    format!("Add a resistor from net {} to ground or across {}.", c.net_name(nw), p.id),
                )
                .with_parts([p.id.clone()])
                .with_at([pin_at(p, a), pin_at(p, b)]),
            );
            suppressed.insert(find(&mut parent, na));
            suppressed.insert(find(&mut parent, nb));
        }
        // the source itself joins its nets for the rest of the check
        union(&mut parent, na, nb);
    }
    let r0 = find(&mut parent, 0);
    // group floating nets by component
    let mut comps: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 1..nn {
        if c.nets[n].pins.is_empty() {
            continue;
        }
        let r = find(&mut parent, n);
        if r == r0 || suppressed.contains(&r) {
            continue;
        }
        // a net with one non-optional pin only is reported as unconnected
        let real: Vec<_> = c.nets[n]
            .pins
            .iter()
            .filter(|pr| {
                !infos[pr.part].optional.contains(&pr.pin)
            })
            .collect();
        // (a net with one real pin plus open connector / optional pins still floats: report it, as a warning below)
        if real.len() <= 1 && (real.is_empty() || c.nets[n].pins.len() <= 1) {
            continue;
        }
        comps.entry(r).or_default().push(n);
    }
    for (_, nets) in comps {
        let first = nets[0];
        let mut parts = Vec::new();
        let mut at = Vec::new();
        for &n in &nets {
            parts.extend(c.net_parts(n));
            at.extend(c.net_points(n));
        }
        let msg = if nets.len() == 1 {
            format!("{} has no DC path to ground.", c.net_desc(first))
        } else {
            let others: Vec<String> = nets[1..].iter().map(|&n| c.net_name(n).to_string()).collect();
            format!("{} and nets {} have no DC path to ground.", c.net_desc(first), others.join(", "))
        };
        let fix = fix_for_floating(c, first);
        // isolated grounds / shields and nets held only by open or no-model pins (connectors,
        // placeholder ICs) are normal on imported boards: warn, the engine ties them to ground
        // with gmin and the rest simulates
        let benign = nets.iter().any(|&n| {
            let nm = c.net_name(n).to_ascii_uppercase();
            nm.contains("GND") || nm.contains("SHIELD") || nm.contains("EARTH") || c.nets[n].pins.iter().any(|r| crate::devices::is_passthrough(&c.parts[r.part].kind))
        });
        if benign {
            out.push(Diag::warning(W_FLOATING_NET, format!("{msg} It is held at 0 V by gmin (1e-12 S)."), fix).with_parts(parts).with_at(at));
        } else {
            out.push(Diag::error(codes::E_FLOATING_NET, msg, fix).with_parts(parts).with_at(at));
        }
    }
}

fn describe_open(c: &Circuit, n: usize, skip: usize) -> String {
    let mut v: Vec<String> = Vec::new();
    for r in &c.nets[n].pins {
        if r.part != skip {
            v.push(c.parts[r.part].pin_label(r.pin));
        }
    }
    if v.is_empty() {
        "nothing".into()
    } else {
        join_and(&v)
    }
}

fn fix_for_floating(c: &Circuit, n: usize) -> String {
    // name a capacitor or gate on the net, the usual cause
    for r in &c.nets[n].pins {
        let p = &c.parts[r.part];
        match p.kind.as_str() {
            "cap" => return format!("Add a resistor from net {} to ground or connect {}.", c.net_name(n), p.id),
            "nmos" | "pmos" if r.pin == 1 => {
                return format!("Drive the gate of {} or add a resistor from it to ground.", p.id)
            }
            _ => {}
        }
    }
    format!("Add a resistor from net {} to ground.", c.net_name(n))
}

/// Nets with no DC path to ground through conductive elements (the pre-check reports those; the leakage check skips them).
fn nets_without_dc_path(c: &Circuit) -> Vec<bool> {
    let nn = c.nets.len();
    let mut parent: Vec<usize> = (0..nn).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    for p in &c.parts {
        for gr in dc_info(p).groups {
            let nets: Vec<usize> = gr.iter().map(|&k| if k == GND { 0 } else { p.nets[k] }).collect();
            for w in nets.windows(2) {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    let r0 = find(&mut parent, 0);
    (0..nn).map(|n| find(&mut parent, n) != r0).collect()
}

/// Groups of nets (with the group's DC conductance to the rest of the circuit, in S) that the engine's accepted
/// operating point leaves to leakage: the conductance between the group and everything else is under `thr`.
///
/// The linearised DC matrix is read as a graph over all unknowns (nets, internal nodes, branch currents). Entries of
/// at least `thr` join two unknowns into one group (a MOSFET's source resistance joins the net to its internal source
/// node, a voltage source joins its two nets). What is left connecting a group to the rest is the sum of all matrix
/// entries in the group's rows: for a conductance network that is exactly the group's conductance to ground, and the
/// source terms of a floating voltage source cancel. A group under `thr` is held by leakage (and gmin) only.
/// Call after `Engine::op`.
pub fn weak_nodes(c: &Circuit, e: &mut crate::engine::Engine, thr: f64) -> Vec<(Vec<usize>, f64)> {
    let Ok((g, _)) = e.linearize() else { return Vec::new() };
    let nn = c.nets.len();
    let nu = e.n_unknowns() + 1;
    if e.nnodes < nn || nu < nn {
        return Vec::new();
    }
    let pos = &e.pattern().pos;
    let mut parent: Vec<usize> = (0..nu).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    // conductance part: node rows, node and internal-node columns. A current unknown's row is a voltage equation, so
    // its entries at node columns count per branch (a source tied to ground gives 1, a floating one cancels to 0)
    let mut rowsum = vec![0.0f64; nu];
    for (h, &(r, col)) in pos.iter().enumerate().skip(1) {
        if r >= nu || col >= nu || r == 0 || col == 0 {
            continue;
        }
        if !e.unk[col].is_current {
            rowsum[r] += g[h];
        }
        if r != col && g[h].abs() >= thr {
            let (a, b) = (find(&mut parent, r), find(&mut parent, col));
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        }
    }
    let mut tie = vec![0.0f64; nu];
    for k in 1..nu {
        let r = find(&mut parent, k);
        // a node row adds its (signed) conductance sum to the group; a branch row adds the size of its own sum
        tie[r] += if e.unk[k].is_current { 0.0 } else { rowsum[k] };
    }
    let mut branch = vec![0.0f64; nu];
    for k in 1..nu {
        if e.unk[k].is_current {
            let r = find(&mut parent, k);
            branch[r] += rowsum[k].abs();
        }
    }
    for k in 1..nu {
        tie[k] = tie[k].abs() + branch[k];
    }
    let nodc = nets_without_dc_path(c);
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 1..nn {
        if nodc[n] || c.nets[n].pins.len() < 2 {
            continue;
        }
        let r = find(&mut parent, n);
        if tie[r] < thr {
            groups.entry(r).or_default().push(n);
        }
    }
    groups.into_iter().map(|(r, nets)| (nets, tie[r])).collect()
}

/// The `W_LEAKAGE_NODE` warnings for the groups `weak_nodes` found, with the operating-point voltages.
pub fn leakage_diags(c: &Circuit, weak: &[(Vec<usize>, f64)], v: &[f64]) -> Vec<Diag> {
    weak.iter()
        .map(|(nets, _)| {
            let first = nets[0];
            let who = if nets.len() == 1 {
                c.net_desc(first)
            } else {
                let others: Vec<String> = nets[1..].iter().map(|&n| c.net_name(n).to_string()).collect();
                format!("{} and nets {}", c.net_desc(first), others.join(", "))
            };
            // four decimals as before, but an exponent from 1e15 V on: {:.4} wrote 1e307 V out in 308 digits (D32, T1)
            let vf = v.get(first).copied().unwrap_or(0.0);
            let vs = if vf.abs() >= 1e15 { format!("{vf:.3e}") } else { format!("{vf:.4}") };
            let msg = format!(
                "{who} {} under {} to every other node at the operating point ({vs} V), so {} set by leakage only.",
                if nets.len() == 1 { "has a conductance of" } else { "have a conductance of" },
                crate::diag::eng(LEAKAGE_G, "S"),
                if nets.len() == 1 { "its voltage is" } else { "their voltage is" }
            );
            let fix = format!(
                "Its voltage is set by leakage only: add the real leakage (for example 1 GΩ between net {} and ground or the supply) if the value matters.",
                c.net_name(first)
            );
            let (mut parts, mut at) = (Vec::new(), Vec::new());
            for &n in nets {
                parts.extend(c.net_parts(n));
                at.extend(c.net_points(n));
            }
            parts.sort();
            parts.dedup();
            Diag::warning(W_LEAKAGE_NODE, msg, fix).with_parts(parts).with_at(at)
        })
        .collect()
}
