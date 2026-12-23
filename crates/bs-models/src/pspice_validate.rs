//! Validation and live-view characterisation of Cadence-encrypted (CDNENC) catalog entries through PSpice.
//!
//! The encrypted model is a black box: the same device-class benches as the ngspice validation (`crate::ic`,
//! `crate::bench`: op-amp swing / open loop / Zout / step, comparator threshold and delay, regulator line and load,
//! reference line, MOSFET / BJT / diode curves, every pin to ground for other subcircuits) run in PSpice with the vendor
//! file `.LIB`ed as it is, PSpice decrypts it internally, and the measured I/O behaviour goes to the same fitter that
//! makes the live-view parameters (`model-params`). This is characterisation from simulated terminal behaviour; no
//! encrypted text is read.
//!
//! Throughput: PSpice runs many circuits per process (one file, one `.END` each), so the benches of many entries share
//! one process. Entries of the same file that only get the generic operating-point bench are first tried together in
//! one circuit (every instance on its own nets); if PSpice reports a problem they run one by one.
//!
//! Status written: `works` with `sim: "pspice"` (and `engine: "pspice"`) when the benches ran; `broken` with PSpice's
//! own error otherwise; `encrypted` with the reason when PSpice is not installed or the encryption is not Cadence's.

use crate::bench::{discrete, Bench, Class};
use crate::catalog::default_search_dirs;
use crate::ic;
use crate::ng::Plot;
use crate::parse::{DefRef, Library};
use crate::pspice::{self, Circ, CircOut};
use crate::validate::{discrete_measures, discrete_subckt_class, remap_bench, Job, Outcome};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What one entry still has to run.
enum Stage {
    /// Every pin to ground through 1 MΩ, operating point.
    Generic { npins: usize },
    /// Discrete class benches, one set per polarity tried.
    Discrete { sets: Vec<(Class, Vec<Bench>)>, prefix: char, perm: Option<Vec<Option<usize>>> },
    /// Op-amp: swing at ±5 / ±15 / ±2.5 V for every role order (phase 0), then open loop + Zout (1), then the step (2).
    Opamp { cands: Vec<Vec<&'static str>>, phase: u8, pick: Option<(f64, Vec<&'static str>)>, plots: Vec<Plot> },
    Comparator { cands: Vec<Vec<&'static str>> },
    Regulator { cands: Vec<Vec<&'static str>>, phase: u8, pick: Option<Vec<&'static str>>, plots: Vec<Plot> },
    Reference { cands: Vec<Vec<&'static str>> },
}

struct Entry {
    job: Job,
    file: PathBuf,
    /// `.LIB` files: the model's own, then those of the dependencies the resolver found.
    libs: Vec<PathBuf>,
    name: String,
    pins: Vec<String>,
    at: String,
    stage: Stage,
    /// Circuits of the current phase and what each one is.
    circs: Vec<Circ>,
    tags: Vec<String>,
    started: Instant,
    out: Option<Outcome>,
    /// Why the class benches failed, when the entry fell back to the operating-point bench.
    class_err: Option<String>,
    /// `.PARAM` cards added for global parameters the encrypted body uses and the vendor file never defines
    /// (TI's own schematics define them on the page: Steady_State, VIN, VOUT, L1 ...), found from PSpice's
    /// "Undefined parameter" errors.
    params: Vec<String>,
}

/// `.PARAM` cards learned in this process from "Undefined parameter" errors.
static LEARNED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A bench value for a global parameter PSpice reports as undefined.
fn param_default(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    let digits_after = |c: char| l.starts_with(c) && l[1..].chars().next().is_some_and(|x| x.is_ascii_digit());
    if l.contains("tol") || l.contains("percent") || l.contains("steady") || l == "ss" || l.contains("external") {
        "0"
    } else if l.contains("dcr") || l.contains("esr") {
        "10m"
    } else if l.contains("load") {
        "10"
    } else if l == "vin" || l == "vinput" {
        "3.6"
    } else if l.starts_with("vout") {
        "1.8"
    } else if digits_after('l') {
        "4.7u"
    } else if digits_after('c') {
        "10u"
    } else if digits_after('r') || (l.starts_with('r') && l.len() > 2) {
        "10k"
    } else {
        "1"
    }
}

fn ok_run(c: &CircOut) -> bool {
    c.errors.is_empty() && !c.unfinished && !c.data.is_empty()
}

fn first_error(cs: &[&CircOut]) -> String {
    cs.iter().flat_map(|c| c.errors.iter()).next().cloned().unwrap_or_else(|| "PSpice returned no data.".into())
}

/// Id, part number and place of an entry (outcomes are built while its stage is borrowed).
struct Entry0 {
    id: String,
    mpn: String,
    at: String,
}

impl Entry0 {
    fn works(&self, reason: String) -> Outcome {
        Outcome { id: self.id.clone(), mpn: self.mpn.clone(), status: "works".into(), reason, at: self.at.clone(), sim: "pspice".into(), ..Default::default() }
    }
    fn broken(&self, err: &str) -> Outcome {
        Outcome { id: self.id.clone(), mpn: self.mpn.clone(), status: "broken".into(), reason: format!("Cadence-encrypted. Fails in PSpice: {}", crate::parse::shorten(err, 300)), at: self.at.clone(), sim: "pspice".into(), ..Default::default() }
    }
}

fn works(e: &Entry, reason: String) -> Outcome {
    Outcome { id: e.job.id.clone(), mpn: e.job.mpn.clone(), status: "works".into(), reason, at: e.at.clone(), sim: "pspice".into(), ..Default::default() }
}

fn broken(e: &Entry, err: &str) -> Outcome {
    Outcome {
        id: e.job.id.clone(),
        mpn: e.job.mpn.clone(),
        status: "broken".into(),
        reason: format!("Cadence-encrypted. Fails in PSpice: {}", crate::parse::shorten(err, 300)),
        at: e.at.clone(),
        sim: "pspice".into(),
        ..Default::default()
    }
}

/// Outcome when PSpice cannot be used for this entry.
pub fn not_run(job: &Job, reason: String, at: String) -> Outcome {
    Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "encrypted".into(), reason, at, ..Default::default() }
}

const RUNS_NOTE: &str = "the model is Cadence-encrypted, so Simulate runs it in PSpice";

/// Prepare an entry: find its definition and plan the first benches. Err = final outcome (not PSpice-runnable).
fn prepare(job: Job, libs: &mut HashMap<PathBuf, Library>, quick: bool) -> Result<Entry, Outcome> {
    let path = job.path.clone();
    if !path.is_file() {
        return Err(Outcome::broken(&job, format!("Model file {} does not exist (catalog out of date).", path.display()), String::new()));
    }
    if libs.len() > 8 {
        libs.clear();
    }
    let lib = libs.entry(path.clone()).or_insert_with(|| {
        let mut l = Library::with_search(default_search_dirs());
        l.load_file(&path);
        l
    });
    let fid = lib.file_index(&path).unwrap_or(0);
    if let Some((line, m)) = &lib.files.get(fid).and_then(|f| f.encrypted.clone()) {
        return Err(not_run(&job, format!("{m}: the vendor file is encrypted for a simulator BetterSPICE cannot drive (not Cadence PSpice)."), format!("{}:{line}", lib.display(fid))));
    }
    let def = lib.at_line(fid, job.line).or_else(|| if job.ty == "subckt" { lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt) } else { lib.find_model(&job.mpn, Some(fid)).map(DefRef::Model) });
    let Some(def) = def else {
        return Err(Outcome::broken(&job, format!("No .model / .subckt `{}` at {}:{}.", job.mpn, lib.display(fid), job.line), format!("{}:{}", lib.display(fid), job.line)));
    };
    let deck = crate::deck::closure_full(lib, def);
    let mut libs_used: Vec<PathBuf> = vec![path.clone()];
    for r in &deck.resolved {
        let f = lib.files[r.file].path.clone();
        if !libs_used.contains(&f) {
            libs_used.push(f);
        }
    }
    let at = deck.encrypted.as_ref().map(|(f, l, _)| format!("{}:{l}", lib.display(*f))).unwrap_or_else(|| format!("{}:{}", lib.display(fid), job.line));
    match &deck.encrypted {
        Some((_, _, m)) if pspice::is_cdnenc(m) => {}
        Some((_, _, m)) => return Err(not_run(&job, format!("{m}: encrypted for another simulator. PSpice cannot run it."), at)),
        None => return Err(not_run(&job, "Not Cadence-encrypted: validated by the ngspice benches.".into(), at)),
    }
    let (name, mtype, pins, pchan) = match def {
        DefRef::Model(i) => {
            let m = &lib.models[i];
            (m.name.clone(), m.mtype.clone(), vec![], m.params.iter().any(|p| p.key == "pchan"))
        }
        DefRef::Subckt(i) => (lib.subckts[i].name.clone(), String::new(), lib.subckts[i].pins.clone(), false),
    };
    let class = Class::of(&job.kind, &mtype, pchan);
    let stage = if quick {
        Stage::Generic { npins: pins.len().max(if matches!(def, DefRef::Model(_)) { 0 } else { 1 }) }
    } else if class.is_discrete() {
        Stage::Discrete { sets: vec![(class, discrete(class, None))], prefix: class.prefix(), perm: None }
    } else if let (DefRef::Subckt(_), Some((cl, perm))) = (def, discrete_subckt_class(&job.kind, &pins)) {
        let flips: Vec<Class> = match cl {
            Class::Jfet { .. } => vec![Class::Jfet { pch: false }, Class::Jfet { pch: true }],
            Class::Mos { pch, vdmos } => vec![Class::Mos { pch, vdmos }, Class::Mos { pch: !pch, vdmos }],
            Class::Bjt { pnp } => vec![Class::Bjt { pnp }, Class::Bjt { pnp: !pnp }],
            c => vec![c],
        };
        let sets = flips
            .into_iter()
            .map(|c| {
                let b: Vec<Bench> = discrete(c, None)
                    .iter()
                    .map(|b| {
                        let mut b = remap_bench(b, &perm, &pins);
                        b.reltol = 1e-4;
                        if let crate::bench::Ana::Dc { step, .. } = &mut b.ana {
                            *step *= 2.5;
                        }
                        b
                    })
                    .collect();
                (c, b)
            })
            .collect();
        Stage::Discrete { sets, prefix: 'X', perm: Some(perm) }
    } else if matches!(class, Class::Opamp | Class::Comparator | Class::Regulator | Class::Reference) && !pins.is_empty() {
        let ladder = match def {
            DefRef::Subckt(i) => ic::ladder_roles(&ic::header_comments(lib, lib.subckts[i].file, lib.subckts[i].line), pins.len()),
            _ => None,
        };
        let cands = ic::candidates(class, &pins, ladder);
        if cands.is_empty() {
            Stage::Generic { npins: pins.len() }
        } else {
            match class {
                Class::Opamp => Stage::Opamp { cands, phase: 0, pick: None, plots: vec![] },
                Class::Comparator => Stage::Comparator { cands },
                Class::Regulator => Stage::Regulator { cands, phase: 0, pick: None, plots: vec![] },
                _ => Stage::Reference { cands },
            }
        }
    } else {
        Stage::Generic { npins: pins.len() }
    };
    // a .model card in quick mode: its first discrete bench instead of the subcircuit op bench
    let stage = match stage {
        Stage::Generic { .. } if matches!(def, DefRef::Model(_)) => Stage::Discrete { sets: vec![(class, discrete(class, None).into_iter().take(1).collect())], prefix: class.prefix(), perm: None },
        s => s,
    };
    Ok(Entry { file: path, libs: libs_used, name, pins, at, stage, circs: vec![], tags: vec![], started: Instant::now(), out: None, class_err: None, params: vec![], job })
}

/// The circuits of the entry's current phase.
fn plan(e: &mut Entry) {
    let mut circs = vec![];
    let mut tags = vec![];
    let f = e.libs.clone();
    let name = e.name.clone();
    match &e.stage {
        Stage::Generic { npins } => {
            for b in ic::generic_bench(*npins) {
                circs.push(pspice::bench_circ_libs(&b, &f, 'X', &name));
                tags.push("op".into());
            }
        }
        Stage::Discrete { sets, prefix, .. } => {
            for (k, (_, bs)) in sets.iter().enumerate() {
                for b in bs {
                    circs.push(pspice::bench_circ_libs(b, &f, *prefix, &name));
                    tags.push(format!("{k}"));
                }
            }
        }
        Stage::Opamp { cands, phase, pick, plots } => match phase {
            0 => {
                for vs in [5.0, 15.0, 2.5] {
                    for (k, r) in cands.iter().enumerate() {
                        circs.push(pspice::bench_circ_libs(&ic::opamp_benches(r, vs, 1e-3)[0], &f, 'X', &name));
                        tags.push(format!("{vs}|{k}"));
                    }
                }
            }
            1 => {
                let (vs, r) = pick.clone().unwrap();
                let b = ic::opamp_benches(&r, vs, 1e-3);
                for x in &b[1..3] {
                    circs.push(pspice::bench_circ_libs(x, &f, 'X', &name));
                    tags.push(x.name.clone());
                }
            }
            _ => {
                let (vs, r) = pick.clone().unwrap();
                let m = ic::opamp_measures(plots, vs);
                let gbw = m.get("gbw").copied().unwrap_or(1e6);
                let t_step = (20.0 / gbw).clamp(2e-6, 20e-3).max(4.0 / m.get("slew").copied().unwrap_or(1e9));
                circs.push(pspice::bench_circ_libs(&ic::opamp_benches(&r, vs, t_step)[3], &f, 'X', &name));
                tags.push(format!("{t_step}"));
            }
        },
        Stage::Comparator { cands } => {
            for (k, r) in cands.iter().enumerate() {
                for b in ic::comparator_benches(r) {
                    circs.push(pspice::bench_circ_libs(&b, &f, 'X', &name));
                    tags.push(format!("{k}"));
                }
            }
        }
        Stage::Regulator { cands, phase, pick, plots } => {
            if *phase == 0 {
                for (k, r) in cands.iter().enumerate() {
                    circs.push(pspice::bench_circ_libs(&ic::regulator_benches(r, 15.0, 8.0)[0], &f, 'X', &name));
                    tags.push(format!("{k}"));
                }
            } else {
                let r = pick.clone().unwrap();
                let vout = ic::regulator_measures(plots).get("vout").copied().unwrap_or(5.0);
                circs.push(pspice::bench_circ_libs(&ic::regulator_benches(&r, 15.0, (vout + 3.0).min(15.0))[1], &f, 'X', &name));
                tags.push("load".into());
            }
        }
        Stage::Reference { cands } => {
            for (k, r) in cands.iter().enumerate() {
                for b in ic::reference_benches(r) {
                    circs.push(pspice::bench_circ_libs(&b, &f, 'X', &name));
                    tags.push(format!("{k}"));
                }
            }
        }
    }
    // the cards this entry needed, then those other entries of the run needed (PSpice names one undefined parameter per run; an unused
    // global `.PARAM` costs nothing, so a later entry of the same family starts with them)
    let mut cards: Vec<String> = e.params.clone();
    if let Ok(l) = LEARNED.lock() {
        for p in l.iter() {
            if !cards.iter().any(|c| c.eq_ignore_ascii_case(p)) {
                cards.push(p.clone());
            }
        }
    }
    for c in circs.iter_mut() {
        for (k, p) in cards.iter().enumerate() {
            c.lines.insert(k, p.clone());
        }
    }
    e.circs = circs;
    e.tags = tags;
}

fn plot_of(c: &CircOut, op: bool) -> Option<Plot> {
    if !ok_run(c) {
        return None;
    }
    pspice::to_plot(c, op)
}

/// Evaluate the phase results: sets `e.out` when the entry is finished, else plans the next phase.
fn evaluate(e: &mut Entry, res: &[CircOut]) {
    let all: Vec<&CircOut> = res.iter().collect();
    let any_ok = res.iter().any(ok_run);
    let pins = e.pins.join(" ");
    let head = Entry0 { id: e.job.id.clone(), mpn: e.job.mpn.clone(), at: e.at.clone() };
    let wk = |r: String| head.works(r);
    let bk = |m: &str| head.broken(m);
    let mut replan = false;
    let mut finish = false;
    match &mut e.stage {
        Stage::Generic { .. } => {
            let why = e.class_err.as_ref().map(|c| format!(", its class benches did not run: {}", crate::parse::shorten(c, 200))).unwrap_or_default();
            e.out = Some(if any_ok { wk(format!("Runs in PSpice (operating point, every pin to ground through 1 MΩ){why}. {RUNS_NOTE}.")) } else { bk(&first_error(&all)) });
        }
        Stage::Discrete { sets, perm, .. } => {
            let mut k0 = 0;
            let mut first_err: Option<String> = None;
            for (k, (cl, bs)) in sets.iter().enumerate() {
                let rs: Vec<&CircOut> = res[k0..k0 + bs.len()].iter().collect();
                k0 += bs.len();
                if !rs.iter().all(|r| ok_run(r)) {
                    first_err.get_or_insert_with(|| first_error(&rs));
                    continue;
                }
                let plots: Vec<Plot> = rs.iter().zip(bs.iter()).filter_map(|(r, b)| plot_of(r, matches!(b.ana, crate::bench::Ana::Op))).collect();
                let m = discrete_measures(*cl, &plots);
                let plausible = match cl {
                    Class::Jfet { .. } => m.get("idss").map(|i| *i > 1e-7).unwrap_or(false),
                    Class::Mos { .. } => m.get("id_max_vgs").map(|i| *i > 1e-4).unwrap_or(false),
                    Class::Bjt { .. } => m.get("hfe_1m").map(|h| *h > 1.0).unwrap_or(false),
                    _ => true,
                };
                if !plausible && k + 1 < sets.len() {
                    continue;
                }
                let mut o = wk(format!("Runs in PSpice on the {} benches. {RUNS_NOTE}.", cl.words()));
                let ident: Vec<Option<usize>> = (0..crate::bench::engine_pins(*cl).len()).map(Some).collect();
                let figures = ic::discrete::Figures { class: *cl, drive: None, gate: None, m: m.clone() };
                o.fit = ic::discrete::fit_discrete(&e.job.kind, &figures, perm.as_ref().unwrap_or(&ident));
                if !plausible {
                    o.reason = format!("Runs in PSpice, but does not conduct like a {} with pins {pins} (no live-view fit). {RUNS_NOTE}.", e.job.kind);
                    o.fit = None;
                }
                o.m = m;
                e.out = Some(o);
                return;
            }
            e.out = Some(if any_ok { wk(format!("Runs in PSpice, but the discrete benches were incomplete. {RUNS_NOTE}.")) } else { bk(&first_err.unwrap_or_else(|| first_error(&all))) });
        }
        Stage::Opamp { cands, phase, pick, plots } => match *phase {
            0 => {
                let mut i = 0;
                'outer: for vs in [5.0, 15.0, 2.5] {
                    for r in cands.iter() {
                        if let Some(p) = plot_of(&res[i], false) {
                            if buffer_ok(&p) {
                                *pick = Some((vs, r.clone()));
                                *plots = vec![p];
                                *phase = 1;
                                replan = true;
                                break 'outer;
                            }
                        }
                        i += 1;
                    }
                }
                if !replan {
                e.out = Some(if any_ok { wk(format!("Runs in PSpice, but no pin order tried makes a unity-gain buffer (tried {} orders at ±5/±15/±2.5 V, pins {pins}). {RUNS_NOTE}.", cands.len())) } else { bk(&first_error(&all)) });
                }
            }
            1 => {
                for (k, r) in res.iter().enumerate() {
                    match plot_of(r, false) {
                        Some(p) => plots.push(p),
                        None if k == 0 => break,
                        None => break,
                    }
                }
                *phase = 2;
                if plots.len() < 3 {
                    // open loop / Zout failed: measure what there is, no step
                    finish = true;
                } else {
                    replan = true;
                }
            }
            _ => {
                if let Some(p) = res.first().and_then(|r| plot_of(r, false)) {
                    plots.push(p);
                }
                finish = true;
            }
        },
        Stage::Comparator { cands } => {
            for (k, r) in cands.iter().enumerate() {
                let ps: Vec<Plot> = res[2 * k..2 * k + 2].iter().filter_map(|c| plot_of(c, false)).collect();
                if ps.len() < 2 {
                    continue;
                }
                let m = ic::comparator_measures(&ps);
                if comparator_ok(&m) {
                    let mut o = wk(format!("Runs in PSpice on the comparator benches. {RUNS_NOTE}."));
                    o.fit = ic::fit_comparator(&m, r);
                    o.m = m;
                    e.out = Some(o);
                    return;
                }
            }
            e.out = Some(if any_ok { wk(format!("Runs in PSpice, but no pin order tried switches at 2.5 V with a 10 kΩ pull-up (pins {pins}). {RUNS_NOTE}.")) } else { bk(&first_error(&all)) });
        }
        Stage::Regulator { cands, phase, pick, plots } => {
            if *phase == 0 {
                for (k, r) in cands.iter().enumerate() {
                    let Some(p) = plot_of(&res[k], false) else { continue };
                    let m = ic::regulator_measures(std::slice::from_ref(&p));
                    let vout = m.get("vout").copied().unwrap_or(0.0);
                    if vout > 0.5 && vout < 14.0 && m.get("line_reg").map(|l| *l < 0.05).unwrap_or(false) {
                        *pick = Some(r.clone());
                        *plots = vec![p];
                        *phase = 1;
                        replan = true;
                        break;
                    }
                }
                if !replan {
                e.out = Some(if any_ok { wk(format!("Runs in PSpice, but no pin order tried regulates (500 Ω load, 0-15 V input, pins {pins}). Switching regulators need their external parts. {RUNS_NOTE}.")) } else { bk(&first_error(&all)) });
                }
            } else {
                if let Some(p) = res.first().and_then(|r| plot_of(r, false)) {
                    plots.push(p);
                }
                let m = ic::regulator_measures(plots);
                let r = pick.clone().unwrap();
                let mut o = wk(format!("Runs in PSpice on the regulator benches. {RUNS_NOTE}."));
                o.fit = ic::fit_regulator(&m, &r);
                o.m = m;
                e.out = Some(o);
            }
        }
        Stage::Reference { cands } => {
            for (k, r) in cands.iter().enumerate() {
                let Some(p) = plot_of(&res[k], false) else { continue };
                let shunt = r.contains(&"k");
                let m = ic::reference_measures(std::slice::from_ref(&p), shunt);
                let v = m.get("vref").copied().unwrap_or(0.0);
                if v > 0.5 && v < 12.0 {
                    let mut o = wk(format!("Runs in PSpice on the reference bench. {RUNS_NOTE}."));
                    o.fit = ic::fit_reference(&m, r);
                    o.m = m;
                    e.out = Some(o);
                    return;
                }
            }
            e.out = Some(if any_ok { wk(format!("Runs in PSpice, but no pin order tried gives a reference voltage (pins {pins}). {RUNS_NOTE}.")) } else { bk(&first_error(&all)) });
        }
    }
    if replan {
        plan(e);
    }
    if finish {
        finish_opamp(e);
    }
}

fn finish_opamp(e: &mut Entry) {
    let Stage::Opamp { pick, plots, .. } = &e.stage else { return };
    let (vs, r) = pick.clone().unwrap();
    let m = ic::opamp_measures(plots, vs);
    let gbw = m.get("gbw").copied().unwrap_or(1e6);
    let t_step = (20.0 / gbw).clamp(2e-6, 20e-3).max(4.0 / m.get("slew").copied().unwrap_or(1e9));
    let mut o = works(e, format!("Runs in PSpice and buffers at ±{vs} V. {RUNS_NOTE}."));
    o.fit = ic::fit_opamp(&m, &r, vs, t_step);
    if o.fit.is_none() {
        o.reason = format!("Runs in PSpice and buffers, but the open-loop measurements were incomplete. No behavioural fit. {RUNS_NOTE}.");
    }
    o.m = m;
    o.m.insert("vs".into(), vs);
    e.out = Some(o);
}

/// Same as crate::ic's private check: |vout - vin| < 0.2 V at 0 and ±0.5 V.
fn buffer_ok(p: &Plot) -> bool {
    let Some(vo) = p.get("v(bsout)") else { return false };
    [-0.5, 0.0, 0.5].iter().all(|&x| crate::bench::y_at(&p.x, vo, x).map(|y| (y - x).abs() < 0.2).unwrap_or(false))
}

fn comparator_ok(m: &BTreeMap<String, f64>) -> bool {
    match (m.get("vol"), m.get("voh"), m.get("vth")) {
        (Some(l), Some(h), Some(t)) => *h > 4.0 && *l < 1.0 && (*t - 2.5).abs() < 0.1,
        _ => false,
    }
}

/// Generic entries of one file in one circuit: each instance on its own nets (`g<k>_<pin>`), every pin to ground
/// through 1 MΩ. Returns the circuit.
fn combined_generic(file: &std::path::Path, es: &[&Entry]) -> Circ {
    let mut files: Vec<PathBuf> = vec![file.to_path_buf()];
    for e in es {
        for f in &e.libs {
            if !files.contains(f) {
                files.push(f.clone());
            }
        }
    }
    let mut l: Vec<String> = files.iter().map(|f| format!(".LIB \"{}\"", pspice::plain(f))).collect();
    l.push(".OPTIONS ITL1=500 ITL2=200 NUMDGT=8 NOBIAS ADVCONV".into());
    let mut first_node = None;
    for (k, e) in es.iter().enumerate() {
        let n = e.pins.len().max(1);
        let nodes: Vec<String> = (0..n).map(|i| format!("g{k}_{i}")).collect();
        for (i, nd) in nodes.iter().enumerate() {
            l.push(format!("RG{k}_{i} {nd} 0 1e6"));
            // a second element on every node: PSpice rejects a node with one connection (a pin the model leaves
            // unused inside), ngspice does not; 1 TΩ changes nothing else
            l.push(format!("RQ{k}_{i} {nd} 0 1e12"));
        }
        first_node.get_or_insert(nodes[0].clone());
        if !e.pins.is_empty() {
            l.push(format!("XG{k} {} {}", nodes.join(" "), e.name));
        }
    }
    l.push("V_BSOP BSOP 0 0".into());
    l.push(".DC V_BSOP 0 1 1".into());
    l.push(format!(".PROBE/CSDF V([{}])", first_node.unwrap_or_else(|| "BSOP".into())));
    Circ { lines: l, group: None }
}

/// The global parameter a PSpice error names ("Undefined parameter: Steady_State."), if any.
fn undefined_param(c: &CircOut) -> Option<String> {
    c.errors.iter().find_map(|m| m.split("Undefined parameter:").nth(1).map(|x| x.trim().trim_end_matches('.').to_string())).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Add the `.PARAM` card for `nm` to the entry (and to the run's learned cards); false when it already has one.
fn add_param(e: &mut Entry, nm: &str) -> bool {
    if e.params.len() >= 12 || e.params.iter().any(|p| p.to_ascii_lowercase().starts_with(&format!(".param {}=", nm.to_ascii_lowercase()))) {
        return false;
    }
    let card = format!(".PARAM {nm}={}", param_default(nm));
    if let Ok(mut l) = LEARNED.lock() {
        if !l.iter().any(|c| c.eq_ignore_ascii_case(&card)) {
            l.push(card.clone());
        }
    }
    e.params.push(card);
    true
}

/// Find the global parameters the encrypted bodies need before the class benches run. PSpice stops a batch at every circuit that
/// fails, so a bench of 100+ pin orders that all die on the same `Undefined parameter` costs a PSpice restart each (minutes, and a
/// result that depends on the time limit and on the neighbours in the batch). One operating-point circuit per entry shows the
/// missing parameters; the entries that name one get its card and are probed again.
fn probe_params(entries: &mut [Entry], per_circ: Duration) {
    for _ in 0..14 {
        let mut circs: Vec<Circ> = vec![];
        let mut who: Vec<usize> = vec![];
        for (i, e) in entries.iter().enumerate() {
            if e.out.is_some() {
                continue;
            }
            let b = ic::generic_bench(e.pins.len().max(1)).remove(0);
            let mut c = pspice::bench_circ_libs(&b, &e.libs, 'X', &e.name);
            let mut cards: Vec<String> = e.params.clone();
            if let Ok(l) = LEARNED.lock() {
                cards.extend(l.iter().filter(|p| !e.params.iter().any(|q| q.eq_ignore_ascii_case(p))).cloned());
            }
            for (k, p) in cards.iter().enumerate() {
                c.lines.insert(k, p.clone());
            }
            c.group = Some(i);
            circs.push(c);
            who.push(i);
        }
        if circs.is_empty() {
            return;
        }
        let Ok(res) = pspice::run_batch(&circs, per_circ, false) else { return };
        let mut any = false;
        for (k, &i) in who.iter().enumerate() {
            if let Some(nm) = undefined_param(&res[k]) {
                any |= add_param(&mut entries[i], &nm);
            }
        }
        if !any {
            return;
        }
    }
}

/// Run `chunk` entries to completion (several PSpice processes, each with many circuits).
fn run_chunk(entries: &mut [Entry], per_circ: Duration) {
    // combined operating point of the generic entries of each file
    let mut groups: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if matches!(e.stage, Stage::Generic { .. }) && e.out.is_none() {
            groups.entry(e.file.clone()).or_default().push(i);
        }
    }
    // every circuit costs ~0.05 s, but a convergence failure costs a PSpice restart (~10 s): a combined circuit with
    // one bad model fails for all of them and adds a restart, so it is only used with BSPICE_PSPICE_COMBINE=1
    let combine = std::env::var("BSPICE_PSPICE_COMBINE").is_ok_and(|v| v == "1");
    // ...except for big files: PSpice reads the whole .LIB for every circuit (a 20 MB obfuscated library takes seconds),
    // so the entries of a big file share one circuit first
    let big = |f: &PathBuf| std::fs::metadata(f).map(|m| m.len() > 1_000_000).unwrap_or(false);
    let multi: Vec<(PathBuf, Vec<usize>)> = groups.into_iter().filter(|(f, v)| (combine || big(f)) && v.len() > 1).collect();
    if !multi.is_empty() {
        let circs: Vec<Circ> = multi.iter().map(|(f, idx)| combined_generic(f, &idx.iter().map(|&i| &entries[i]).collect::<Vec<_>>())).collect();
        if let Ok(rs) = pspice::run_batch(&circs, per_circ, false) {
            for ((_, idx), r) in multi.iter().zip(rs.iter()) {
                if ok_run(r) {
                    for &i in idx {
                        let n = idx.len();
                        let mut o = works(&entries[i], format!("Runs in PSpice (operating point, every pin to ground through 1 MΩ, checked with {n} models of its file in one circuit). {RUNS_NOTE}."));
                        o.ms = entries[i].started.elapsed().as_millis() as u64;
                        entries[i].out = Some(o);
                    }
                }
            }
        }
    }
    probe_params(entries, per_circ);
    for e in entries.iter_mut() {
        if e.out.is_none() {
            plan(e);
        }
    }
    let mut guard = 0;
    let mut extra = 0;
    loop {
        guard += 1;
        let live: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].out.is_none() && !entries[i].circs.is_empty()).collect();
        if live.is_empty() || guard > 6 + extra {
            break;
        }
        let mut all: Vec<Circ> = vec![];
        let mut span: Vec<(usize, usize, usize)> = vec![];
        for &i in &live {
            let a = all.len();
            // a generic (operating-point) entry is grouped with the other entries of its file: when PSpice does not get
            // through one of them in time, the file's others are skipped too (one slow library cost a restart per entry)
            let g = if matches!(entries[i].stage, Stage::Generic { .. }) {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                entries[i].file.hash(&mut h);
                (h.finish() as usize) | (1usize << (usize::BITS - 1))
            } else {
                i
            };
            all.extend(entries[i].circs.iter().cloned().map(|mut c| {
                c.group = Some(g);
                c
            }));
            span.push((i, a, all.len()));
        }
        let res = match pspice::run_batch(&all, per_circ, false) {
            Ok(r) => r,
            Err(m) => {
                for &(i, _, _) in &span {
                    let o = not_run(&entries[i].job, format!("Cadence-encrypted. PSpice could not run: {m}"), entries[i].at.clone());
                    entries[i].out = Some(o);
                }
                break;
            }
        };
        for (i, a, b) in span {
            let r: Vec<CircOut> = res[a..b].to_vec();
            entries[i].circs.clear();
            // a global parameter the encrypted body uses is undefined: define it and run the same stage again
            let undefined: Option<String> = r.iter().flat_map(|c| c.errors.iter()).find_map(|m| m.split("Undefined parameter:").nth(1).map(|x| x.trim().trim_end_matches('.').to_string()));
            if let Some(nm) = undefined.filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
                if entries[i].params.len() < 12 && !entries[i].params.iter().any(|p| p.to_ascii_lowercase().starts_with(&format!(".param {}=", nm.to_ascii_lowercase()))) {
                    let v = param_default(&nm);
                    let card = format!(".PARAM {nm}={v}");
                    if let Ok(mut l) = LEARNED.lock() {
                        if !l.iter().any(|c| c.eq_ignore_ascii_case(&card)) {
                            l.push(card.clone());
                        }
                    }
                    entries[i].params.push(card);
                    plan(&mut entries[i]);
                    extra += 1;
                    continue;
                }
            }
            evaluate(&mut entries[i], &r);
            // the class benches failed (too slow, convergence, a bench topology the model rejects): does the model run
            // at all? the operating-point bench decides works / broken, the class error stays in the reason
            let fell = entries[i].out.as_ref().is_some_and(|o| o.status == "broken") && !matches!(entries[i].stage, Stage::Generic { .. }) && entries[i].class_err.is_none();
            if fell {
                let reason = entries[i].out.take().map(|o| o.reason.trim_start_matches("Cadence-encrypted. Fails in PSpice: ").to_string()).unwrap_or_default();
                entries[i].class_err = Some(reason);
                entries[i].stage = Stage::Generic { npins: entries[i].pins.len().max(1) };
                plan(&mut entries[i]);
            }
            if entries[i].out.is_some() {
                let ms = entries[i].started.elapsed().as_millis() as u64;
                if let Some(o) = entries[i].out.as_mut() {
                    o.ms = ms;
                }
            }
        }
    }
    for e in entries.iter_mut() {
        if e.out.is_none() {
            e.out = Some(broken(e, "the PSpice benches did not finish"));
        }
    }
}

/// Validate encrypted catalog entries through PSpice with `threads` parallel PSpice processes (at most 2 are
/// sensible on a shared machine). Entries are handled in chunks of about `chunk` (same-file entries together);
/// `on_result` gets every outcome as it is known.
/// `quick`: only the operating-point bench (does it run in PSpice at all; no live-view fit), for a first pass over
/// many entries.
pub fn validate_jobs(mut jobs: Vec<Job>, threads: usize, chunk: usize, quick: bool, mut on_result: impl FnMut(Outcome) + Send) {
    if pspice::find_pspice().is_none() {
        for j in &jobs {
            on_result(not_run(j, format!("Cadence-encrypted: runs only in PSpice, and {}.", pspice::missing_text()), format!("{}:{}", j.path.display(), j.line)));
        }
        return;
    }
    // PSpice runs one simulation per session and validation answers its "a simulation is running" prompt: never
    // start while someone else's PSpice runs
    #[cfg(windows)]
    if pspice::find_pspice().is_some_and(|e| crate::pspice_proc::pspice_running(&e)) {
        for j in &jobs {
            on_result(not_run(j, "Cadence-encrypted: runs only in PSpice, and PSpice is in use (close PSpice, then validate again).".into(), format!("{}:{}", j.path.display(), j.line)));
        }
        return;
    }
    jobs.sort_by(|a, b| (a.path.as_os_str(), a.line).cmp(&(b.path.as_os_str(), b.line)));
    #[cfg(windows)]
    crate::pspice_proc::KEEP_HELPERS.store(true, std::sync::atomic::Ordering::SeqCst);
    let chunks: Vec<Vec<Job>> = jobs.chunks(chunk.max(1)).map(|c| c.to_vec()).collect();
    let queue = Mutex::new(chunks.into_iter());
    let sink = Mutex::new(&mut on_result);
    let per = Duration::from_secs(std::env::var("BSPICE_PSPICE_TIMEOUT").ok().and_then(|s| s.parse().ok()).unwrap_or(180));
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                let mut libs: HashMap<PathBuf, Library> = HashMap::new();
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.next());
                    let Some(js) = next else { break };
                    let mut entries: Vec<Entry> = vec![];
                    for j in js {
                        match prepare(j, &mut libs, quick) {
                            Ok(e) => entries.push(e),
                            Err(o) => {
                                if let Ok(mut f) = sink.lock() {
                                    (*f)(o);
                                }
                            }
                        }
                    }
                    run_chunk(&mut entries, per);
                    if let Ok(mut f) = sink.lock() {
                        for e in entries {
                            if let Some(o) = e.out {
                                (*f)(o);
                            }
                        }
                    }
                }
            });
        }
    });
    #[cfg(windows)]
    if let Some(exe) = pspice::find_pspice() {
        crate::pspice_proc::finish_series(&exe);
    }
}
