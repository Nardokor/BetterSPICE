//! Accurate-only transistor `.model` cards fitted onto MOS level 3, VDMOS or BJT from measured curves.
//!
//! The catalog entries of the transistor kinds whose `.model` card has no direct live view (BSIM3/4 and other MOS
//! levels, VDMOS cards, BJT cards, and the discrete MOSFET cards) are measured in ngspice and fitted onto an engine
//! device. The results are written as `model-params` records (`class: "approx"`), the record format the live view
//! applies to a placed `.model` part (`nmos`, `pmos`, `npn`, `pnp`); a `.model` part gets its values from
//! `model-params`, not from a `model-equiv` record.
//!
//! Sizes (the live part follows the size the vendor card declares):
//!
//! - **Discrete parts:** a card instantiated by a `.subckt` (or an `M` line) of the same vendor file, or whose card or
//!   header text carries a geometry, is measured and stored **at that size** (`W`, `L`, and the instance's `AD`, `AS`,
//!   `PD`, `PS`, `M`, `NRD`, `NRS`). The fitted level-3 set stores that `w`, `l` and the instance parameters, so the
//!   live part runs the real transistor. A discrete part number with no size anywhere is not live: the reason is
//!   "the card needs W and L" (never a default size).
//! - **Process cards** (BSIM3 / BSIM4 / level 1 to 3 without `W` and `L`): the vendor model is measured at six
//!   geometries, `L` = `LMIN`, `2 LMIN`, `min(10 LMIN, LMAX)` and `W` = `10 L`, `100 L` (`LMIN` / `LMAX` from the card,
//!   its header text or, failing that, `10 × LINT`; one bin of a binned set at its own `LMIN` to `LMAX` and `WMIN` to
//!   `WMAX`), and one level-3 set is fitted over all six with real `w`, `l`,
//!   `tox`, `ld`, `cgso`, `cgdo` from the card; `RD` and `RS` scale with `1/W` (the fitted set's series resistances
//!   are per-width at the reference geometry and are scaled by `W_ref / W` at each size). The bench limits (`35 %`
//!   drain-current RMS and `35 %` on-resistance) are held at **each** size and the worst size is reported; a card
//!   whose single set cannot hold over `L` is kept as `over_limit`. The level-3 gate capacitances follow `W` and `L`
//!   through `cgso`, `cgdo` (per width) and `ld` (`leff = l - 2 ld`); `Ciss`, `Crss`, `Coss` are measured at each size.
//! - **VDMOS and BJT cards** have no size: a VDMOS card models the whole vertical device (measured on the power-MOS
//!   bench, fitted onto the engine VDMOS) and a BJT card is fitted onto the engine Gummel-Poon (`bench::discrete`:
//!   Gummel sweep and output sweep, the three figures of `ic::discrete_error`, worst relative error within 35 %).
//!
//! The existing bench limits are unchanged (`MAX_MOS_RMS` 35 %, `MAX_RDS_ERR` 35 %; BJT `hfe_1m` floor 1,
//! `vbe_1m` floor 0.05 V, `ic_ib100u_5v` floor 1e-4 A). Every discrete part also passes a plausibility gate (vendor
//! `Rds(on)` above 100 Ohm or on-current below 10 mA for a part that is not a small-signal type) that is written into
//! the record and listed in the report; the headline figures (`Rds(on)`, threshold, on-current; `hFE`, `VBE` for a
//! BJT) sit beside the fit error.
//!
//! The engine is evaluated directly (the same curve points through the fitted part's own `.bsc` benches), so the
//! error reported is the one of the engine part that the live view runs. A fit over its limit is returned with
//! `limit = 1.0`, `err` = the ratio of the worst bench error to its limit and `over_limit = true`, so the automatic
//! run can keep it as a flagged candidate. Parts whose card cannot be measured or fitted return `Ok(None)` with the
//! reason in `why`.

use crate::fit_error::FitError;
use crate::bench::{self, Ana, Bench, El, Src};
use crate::deck::Deck;
use crate::equiv::{lm, EquivJob, EquivOut};
use crate::equiv_multi::{junction_at_0, Curve, HowText, PinRig, JUNCTION_MJ, JUNCTION_PB, MAX_MOS_RMS, MAX_RDS_ERR};
use crate::ng::{self, Mode, NgFail, Plot};
use crate::parse::Param;
use crate::validate::assemble;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use super::family::Family;

/// The family: accurate-only transistor `.model` cards measured in ngspice and fitted from their curves.
pub struct AccurateFamily;

impl Family for AccurateFamily {
    fn name(&self) -> &'static str {
        "accurate"
    }

    fn serves_models(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, _pins: &[String]) -> bool {
        job.mode == "accurate" && matches!(job.kind.as_str(), "nmos" | "pmos" | "npn" | "pnp")
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, _pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        // The deck of a `.model` card may reference `.param`s of a corner section of the vendor file (035.L: the
        // MOS section's cards use `dxl`, `toxn`, ... defined in the `.LIB TT` section above them), which the
        // closure leaves out because a model selects only its own section. Add the typical-corner declarations the
        // deck uses: the vendor model then runs in ngspice on its intended parameters (TT).
        let deck = augment_deck(&job.path, rig.deck);
        let raw = RawFile::load(&job.path);
        // a Micro-Cap model name starting with `$` (`.model $BSIM3_N NMOS`) is a comment in ngspice: the card line is
        // renamed in the deck (`$` -> `x`) and the DUT line uses the same safe name
        let model = safe_model_name(&rig.model);
        let card = match read_card(&job.kind, &deck, &model) {
            Ok(c) => c,
            Err(m) => {
                *why = Some(m.into());
                return Ok(None);
            }
        };
        let env = env_of(&job.path, &deck);
        let raw_card = raw.card_at(job.line, &card.name);
        let raw_params: Vec<Param> = raw_card.as_deref().and_then(crate::parse::parse_model_card).map(|(_, _, _, p)| p).unwrap_or_default();
        let geom = Geom::read(&raw, &card, &raw_params, &env, job.line);
        // the vendor text that may show a flagged part is a small-signal type (or a model test circuit)
        let class_text = format!("{} {} {} {}", job.mpn, card.name, raw.header_text(job.line), raw_card.as_deref().unwrap_or(""));
        let small = small_signal_evidence(&class_text);
        match card.body {
            Body::Mos { pch, vdmos: true } => fit_vdmos(job, &card, &geom, rig, &model, pch, small, why),
            Body::Mos { pch, vdmos: false } => {
                // a bin: the six sizes of every process card first. Where they lie outside the bin's own widths the card's
                // equations can go wrong and no set fits: then the sizes inside its limits
                let whole = Geom { bin_w: None, ..geom.clone() };
                let first = fit_mos(job, &card, &whole, rig, &raw, &raw_params, &model, pch, small, why);
                let live = matches!(&first, Ok(Some(o)) if !o.over_limit);
                let stop = rig.dead || matches!(&first, Err(f) if f.fatal);
                if geom.bin_w.is_none() || live || stop {
                    return first;
                }
                let kept = why.take();
                match fit_mos(job, &card, &geom, rig, &raw, &raw_params, &model, pch, small, why) {
                    Ok(Some(o)) if !o.over_limit => Ok(Some(o)),
                    _ => {
                        *why = kept;
                        first
                    }
                }
            }
            Body::Bjt { pnp } => fit_bjt(job, &card, rig, &model, pnp, why),
        }
    }
}

// ------------------------------------------------------------------------------------------------------ helpers

/// 4 significant digits, as the stored records of `equiv.rs` / `equiv_multi.rs`.
fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

fn nofail(msg: &str) -> NgFail {
    NgFail { kind: "run", message: msg.into(), deck_line: None, lines: vec![], fatal: false }
}

/// 3 significant digits for the sentence the live view shows.
fn si(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let a = x.abs();
    if !(1e-2..1e4).contains(&a) {
        format!("{x:.2e}")
    } else if a >= 100.0 {
        format!("{x:.0}")
    } else if a >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    }
}

/// `x` at which `y` first reaches `level` (rising curve), log-interpolated in `y` for positive currents.
fn x_at_level(pts: &[(f64, f64)], level: f64) -> Option<f64> {
    for w in pts.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if y0 < level && y1 >= level {
            let f = if y1 > y0 && y0 > 0.0 && y1 > 0.0 {
                (level.ln() - y0.ln()) / (y1.ln() - y0.ln())
            } else if y1 > y0 {
                (level - y0) / (y1 - y0)
            } else {
                0.0
            };
            return Some(x0 + (x1 - x0) * f.clamp(0.0, 1.0));
        }
    }
    None
}

fn sweep(cr: &mut CardRig, title: &str, src: &[String], var: &str, a: f64, b: f64, step: f64) -> Result<Plot, NgFail> {
    cr.run(title, src, &format!(".dc {var} {a} {b} {step}"))
}

// ------------------------------------------------------------------------------------------------------ vendor text and sizes

/// The raw vendor file: the `.model` card definition and the lines that instantiate or describe it (a `.subckt`'s `M`
/// line, the header text). The deck handed to the family may be the converted text (which drops model-card `L`/`W` on a
/// level-1 card, and `.param`s of a corner section), so sizes and geometry are read from the vendor's own text.
struct RawFile {
    lines: Vec<String>,
}

impl RawFile {
    fn load(path: &std::path::Path) -> RawFile {
        // not every vendor file is UTF-8 (some carry a Latin-1 micro or ohm sign): decode lossily so the line numbers
        // still match the catalog; the model text itself is parsed from the deck, not from this copy
        let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        RawFile { lines: text.lines().map(|s| s.to_string()).collect() }
    }

    /// The logical `.model` card whose definition is at `line` (1-based) or, failing that, the first `.model` card of
    /// the file that names `model`; continuation lines are joined across blank and comment lines.
    fn card_at(&self, line: usize, model: &str) -> Option<String> {
        let n = self.lines.len();
        let is_model = |t: &str| t.get(..6).map(|s| s.eq_ignore_ascii_case(".model")).unwrap_or(false) && t.as_bytes().get(6).map(|c| c.is_ascii_whitespace()).unwrap_or(false);
        let mut starts: Vec<usize> = Vec::new();
        if line >= 1 && line <= n && is_model(self.lines[line - 1].trim()) {
            starts.push(line - 1);
        }
        if starts.is_empty() {
            for (i, l) in self.lines.iter().enumerate() {
                let t = l.trim();
                if is_model(t) {
                    let low = t.to_ascii_lowercase();
                    let want = model.trim().to_ascii_lowercase();
                    if low.split_whitespace().nth(1).map(|x| x.trim_matches(|c| c == '(' || c == ',')) == Some(want.as_str()) {
                        starts.push(i);
                        break;
                    }
                }
            }
        }
        let i0 = *starts.first()?;
        let mut out = vec![self.lines[i0].trim().to_string()];
        let mut i = i0 + 1;
        while i < n {
            let t = self.lines[i].trim();
            if t.starts_with('+') {
                out.push(t.trim_start_matches('+').trim().to_string());
                i += 1;
                continue;
            }
            if t.is_empty() || t.starts_with('*') {
                let mut j = i;
                while j < n && (self.lines[j].trim().is_empty() || self.lines[j].trim().starts_with('*')) {
                    j += 1;
                }
                if j < n && self.lines[j].trim_start().starts_with('+') {
                    i = j;
                    continue;
                }
                break;
            }
            break;
        }
        Some(out.join(" "))
    }

    /// Comment lines directly before `line` (1-based), nearest first.
    fn comments_before(&self, line: usize, max: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut j = line.saturating_sub(1).min(self.lines.len());
        while j > 0 && out.len() < max {
            j -= 1;
            let t = self.lines[j].trim();
            if t.starts_with('*') {
                out.push(t.to_string());
            } else if !(t.is_empty() || t.starts_with('+') || t.starts_with('*')) {
                break;
            }
        }
        out
    }

    /// The `.subckt` / `M` line that instantiates the card with a geometry: the `M` line whose model token is `model`
    /// and that carries both `W` and `L`; a line inside a `.subckt` wins over a top-level one.
    fn instance_size(&self, model: &str, _line: usize) -> Option<Size> {
        let want = model.trim().to_ascii_lowercase();
        let mut cands: Vec<(bool, usize, Size)> = Vec::new();
        let mut in_sub = false;
        for (i, l) in self.lines.iter().enumerate() {
            let t = l.trim();
            let low = t.to_ascii_lowercase();
            if low.starts_with(".subckt") {
                in_sub = true;
                continue;
            }
            if low.starts_with(".ends") {
                in_sub = false;
                continue;
            }
            if t.is_empty() || t.starts_with('*') || t.starts_with('.') {
                continue;
            }
            if !t.starts_with('m') && !t.starts_with('M') {
                continue;
            }
            let toks: Vec<&str> = t.split_whitespace().collect();
            if toks.len() < 6 || !toks[1..toks.len()].iter().any(|x| x.eq_ignore_ascii_case(&want)) {
                continue;
            }
            let assigns = scan_assignments(t, &["w", "l", "ad", "as", "pd", "ps", "m", "nrd", "nrs"]);
            let get = |k: &str| assigns.iter().find(|(a, _)| a == k).map(|(_, v)| *v);
            if let (Some(w), Some(lv)) = (get("w"), get("l")) {
                if w > 0.0 && lv > 0.0 {
                    let extra = assigns.iter().filter(|(k, _)| !matches!(k.as_str(), "w" | "l")).cloned().collect();
                    let s = Size { w, l: lv, extra, source: format!("instance line {}", i + 1) };
                    cands.push((in_sub, i, s));
                }
            }
        }
        cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        cands.into_iter().next().map(|(_, _, s)| s)
    }

    /// A size in the comment header next to the card (`W=... L=...`, as in a CD4007 note) or just above it (the Sanyo
    /// header `W = 228740 E-6 m`, `L = 3.0 E-6 m`).
    fn header_size(&self, line: usize) -> Option<Size> {
        let com = self.comments_before(line, 16);
        let mut assigns: Vec<(String, f64)> = Vec::new();
        for c in &com {
            for (k, v) in scan_assignments(c, &["w", "l", "ad", "as", "pd", "ps", "m", "nrd", "nrs"]) {
                if !assigns.iter().any(|(a, _)| *a == k) {
                    assigns.push((k, v));
                }
            }
        }
        let get = |k: &str| assigns.iter().find(|(a, _)| a == k).map(|(_, v)| *v);
        let (w, l) = (get("w")?, get("l")?);
        if !(w > 0.0 && l > 0.0) {
            return None;
        }
        let extra = assigns.iter().filter(|(k, _)| !matches!(k.as_str(), "w" | "l")).cloned().collect();
        Some(Size { w, l, extra, source: "header text".into() })
    }

    /// Comments near the card then the first comments of the file: where a process header states its `Lmin`/`Lmax` or
    /// its technology node (`0.35u CMOS process`, `PTM 130nm NMOS`, `0.18 micron process`).
    fn header_text(&self, line: usize) -> String {
        let near = self.comments_before(line, 30);
        let top: Vec<String> = self.lines.iter().take(80).filter(|l| l.trim().starts_with('*')).cloned().collect();
        format!("{} {}", near.join(" "), top.join(" "))
    }
}

/// A geometry read from the vendor card / instance / header: `W`, `L` and any of the instance's `AD`, `AS`, `PD`,
/// `PS`, `M`, `NRD`, `NRS` that the vendor text gives.
#[derive(Clone, Debug, Default)]
struct Size {
    w: f64,
    l: f64,
    extra: Vec<(String, f64)>,
    source: String,
}

impl Size {
    /// Instance parameters of the DUT line (all in SI base units, as ngspice reads them).
    fn dut(&self) -> String {
        let mut s = format!("W={:.9e} L={:.9e}", self.w, self.l);
        for (k, v) in &self.extra {
            s.push_str(&format!(" {}={:.9e}", k.to_ascii_uppercase(), v));
        }
        s
    }

    /// The size in words for `how` and the record: `W=228.7 mm L=3 um AD=228.7 pF`-style, with the source.
    fn label(&self) -> String {
        let mut s = format!("W={} um L={} um", si(self.w * 1e6), si(self.l * 1e6));
        for (k, v) in &self.extra {
            s.push_str(&format!(" {}={}", k.to_ascii_uppercase(), si(*v)));
        }
        s
    }

    fn record(&self) -> BTreeMap<String, f64> {
        let mut m = BTreeMap::new();
        m.insert("w".into(), sig(self.w));
        m.insert("l".into(), sig(self.l));
        for (k, v) in &self.extra {
            let key = match k.as_str() {
                "m" => "m".to_string(),
                other => other.to_string(),
            };
            m.insert(key, sig(*v));
        }
        m
    }
}

/// The model-card geometry of a process card (or of a discrete card's card): `tox`, `ld` (lateral diffusion),
/// `cgso` / `cgdo` (per width), and the process range `LMIN` / `LMAX` with where it came from.
#[derive(Clone, Debug, Default)]
struct Geom {
    tox: Option<f64>,
    ld: f64,
    cgso: f64,
    cgdo: f64,
    lmin: Option<f64>,
    lmax: Option<f64>,
    lmin_src: String,
    /// `WMIN`, `WMAX` of one bin of a binned set (`nch.11`): the card is fitted by its vendor for these widths and the
    /// card's `LMIN` to `LMAX` only. Outside, its binned terms run away (`Pclm = -0.23 is not positive`).
    bin_w: Option<(f64, f64)>,
}

impl Geom {
    fn read(raw: &RawFile, card: &Card, raw_params: &[Param], env: &HashMap<String, f64>, line: usize) -> Geom {
        let num = |keys: &[&str]| -> Option<f64> {
            let mut p = raw_params.to_vec();
            p.extend(card.params.iter().cloned());
            param_keys(&p, keys, env)
        };
        let mut tox = num(&["tox", "toxe", "toxp", "toxm"]);
        if let Some(t) = tox {
            // the Micro-Cap BSIM1 cards write the oxide in micrometres (`tox=0.03` for a 30 nm oxide)
            if t > 1e-4 && t < 1.0 {
                tox = Some(t * 1e-6);
            }
            if t <= 0.0 {
                tox = None;
            }
        }
        let ld = num(&["lint", "nlx", "ld"]).filter(|v| *v > 0.0).unwrap_or(0.0);
        let cgso = num(&["cgso"]).filter(|v| *v > 0.0).unwrap_or(0.0);
        let cgdo = num(&["cgdo"]).filter(|v| *v > 0.0).unwrap_or(0.0);
        // LMIN / LMAX: the card, the header text next to the card or at the top of the file, then a technology node
        // in the header text; finally 10 x LINT (or 10 x TOX). A header value without a unit is in micrometres when it
        // is written as a process number (`Lmin=0.12`, `Lmax=20`).
        let mut lmin = num(&["lmin"]);
        let mut lmax = num(&["lmax"]);
        let mut lmin_src = if lmin.is_some() { "card" } else { "" };
        let ht = raw.header_text(line);
        if lmin.is_none() {
            if let Some(v) = header_lmin(&ht, "lmin") {
                lmin = Some(v);
                lmin_src = "header";
            }
        }
        if lmax.is_none() {
            lmax = header_lmin(&ht, "lmax");
        }
        if lmin.is_none() {
            if let Some(v) = header_node(&ht) {
                lmin = Some(v);
                lmin_src = "header node";
            }
        }
        if lmin.is_none() {
            // BSIM1 (level 4) cards have no LMIN/LMAX; their `DL` (channel-length offset, written in micrometres as
            // `dl = 0.798`) is the only geometry the card gives: L must stay well above it (a smaller L is a negative
            // effective channel in ngspice). 10 x DL is the same 10x rule as 10 x LINT / 10 x TOX.
            if let Some(d) = num(&["dl"]).filter(|v| *v > 0.0) {
                lmin = Some((10.0 * d * 1e-6).max(1e-7));
                lmin_src = "10 x DL";
            } else if ld > 0.0 {
                lmin = Some((10.0 * ld).max(1e-7));
                lmin_src = "10 x LINT";
            } else if let Some(t) = tox {
                lmin = Some((10.0 * t).max(1e-7));
                lmin_src = "10 x TOX";
            } else {
                lmin = Some(1e-7);
                lmin_src = "default";
            }
        }
        let lmin = lmin.unwrap_or(1e-7);
        let in_bin = lmin_src == "card" && lmax.is_some_and(|m| m > lmin) && card.name.rsplit_once('.').is_some_and(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        let bin_w = num(&["wmin"]).zip(num(&["wmax"])).filter(|(a, b)| in_bin && *a > 0.0 && b > a);
        let lmax = lmax.filter(|m| *m > lmin).unwrap_or(10.0 * lmin);
        Geom { tox, ld, cgso, cgdo, lmin: Some(lmin), lmax: Some(lmax), lmin_src: lmin_src.into(), bin_w }
    }

    /// Whether a real geometry range was found in the card or the vendor text (not the `default` fallback): the
    /// evidence that decides a size-less MOS card is a process card and not a discrete part number.
    fn has_range(&self) -> bool {
        self.lmin.is_some() && self.lmin_src != "default"
    }

    /// The six process geometries: `L` = `LMIN`, `2 LMIN`, `min(10 LMIN, LMAX)` (or `10 LMIN` when the card's range
    /// is a single point) and `W` = `10 L`, `100 L`; the first pair is the reference geometry of the fitted set. With
    /// `bin_w` the sizes lie inside the bin: `L` = `LMIN`, the geometric middle, `LMAX` and `W` = `WMIN`, `WMAX`.
    fn sizes(&self) -> Vec<(f64, f64)> {
        let lmin = self.lmin.unwrap_or(1e-7);
        let lmax = self.lmax.unwrap_or(10.0 * lmin);
        if let Some((a, b)) = self.bin_w {
            return [lmin, (lmin * lmax).sqrt(), lmax].iter().flat_map(|&l| [(a, l), (b, l)]).collect();
        }
        let l3 = if lmax > 2.0 * lmin { (10.0 * lmin).min(lmax) } else { 10.0 * lmin };
        let mut out = Vec::new();
        for l in [lmin, 2.0 * lmin, l3] {
            for m in [10.0, 100.0] {
                out.push((m * l, l));
            }
        }
        out
    }

    fn describe(&self) -> String {
        let mut s = String::new();
        if let Some(t) = self.tox {
            s.push_str(&format!("tox {} m, ", si(t)));
        }
        s.push_str(&format!("ld {} m, cgso {}, cgdo {} F/m", si(self.ld), si(self.cgso), si(self.cgdo)));
        s
    }
}

/// Scan `text` for `key = value` assignments of the geometry keys; both `W=10u` and `W = 228740 E-6 m` are read.
fn scan_assignments(text: &str, keys: &[&str]) -> Vec<(String, f64)> {
    let low = text.to_ascii_lowercase();
    let b = low.as_bytes();
    let mut out = Vec::new();
    for key in keys {
        let k = key.as_bytes();
        let mut i = 0;
        while i + k.len() <= b.len() {
            if &b[i..i + k.len()] == k {
                let before_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
                let after_ok = i + k.len() >= b.len() || !(b[i + k.len()].is_ascii_alphanumeric() || b[i + k.len()] == b'_');
                if before_ok && after_ok {
                    let mut j = i + k.len();
                    while j < b.len() && b[j] == b' ' {
                        j += 1;
                    }
                    if j < b.len() && b[j] == b'=' {
                        if let Some((v, _)) = quantity_at(&low, j + 1) {
                            out.push((key.to_string(), v));
                            i = j + 1;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
    }
    out
}

/// A quantity in a comment or assignment: `10u`, `170u`, `228740 E-6 m`, `889.0um`, `.35`, `0.18 micron`.
/// A trailing `m` after an exponent is the unit metre (the value is already in metres); without an exponent the SPICE
/// suffixes apply (`u` micro, `m` milli, ...).
fn quantity_at(low: &str, from: usize) -> Option<(f64, usize)> {
    let b = low.as_bytes();
    let mut i = from;
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    let mut start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    // a vendor note sometimes spells a leading zero as the letter O (`NRS=O.54` in a CD4007 header)
    if i + 1 < b.len() && b[i] == b'o' && b[i + 1] == b'.' {
        i += 1;
        start = i;
    }
    let mut digits = false;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        if b[i].is_ascii_digit() {
            digits = true;
        }
        i += 1;
    }
    if !digits {
        return None;
    }
    let mant_end = i;
    let mut j = i;
    while j < b.len() && b[j] == b' ' {
        j += 1;
    }
    let mut has_exp = false;
    let mut exp: i32 = 0;
    if j < b.len() && b[j] == b'e' {
        let mut k = j + 1;
        let mut sign = 1i32;
        if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
            if b[k] == b'-' {
                sign = -1;
            }
            k += 1;
        }
        let d0 = k;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        if k > d0 {
            has_exp = true;
            exp = sign * low[d0..k].parse::<i32>().ok()?;
            i = k;
            j = k;
        }
    }
    while j < b.len() && b[j] == b' ' {
        j += 1;
    }
    let u0 = j;
    while j < b.len() {
        if b[j].is_ascii_alphabetic() {
            j += 1;
        } else if j + 1 < b.len() && b[j] == 0xc2 && b[j + 1] == 0xb5 {
            j += 2;
        } else if b[j] == 0xb5 {
            j += 1;
        } else {
            break;
        }
    }
    let unit = &low[u0..j];
    let num: f64 = low[start..mant_end].parse().ok()?;
    let e = if has_exp { 10f64.powi(exp) } else { 1.0 };
    let mult = if has_exp {
        match unit {
            "" | "m" | "meter" | "meters" => 1.0,
            "mm" => 1e-3,
            "um" | "µm" | "micron" | "microns" => 1e-6,
            "nm" => 1e-9,
            "cm" => 1e-2,
            _ => 1.0,
        }
    } else {
        match unit {
            "" => 1.0,
            "m" => 1e-3,
            "u" | "um" | "µm" | "micron" | "microns" => 1e-6,
            "n" | "nm" => 1e-9,
            "p" => 1e-12,
            "k" => 1e3,
            "meg" => 1e6,
            "f" => 1e-15,
            _ => 1.0,
        }
    };
    Some((num * e * mult, j))
}

/// `Lmin=` / `Lmax=` in a header. A unitless header value is micrometres when it is written as a process number
/// (`Lmin=0.12`, `Lmax=20`); `Lmin=1.3e-7` is metres.
fn header_lmin(text: &str, key: &str) -> Option<f64> {
    let low = text.to_ascii_lowercase();
    let b = low.as_bytes();
    let k = key.as_bytes();
    let mut i = 0;
    while i + k.len() <= b.len() {
        if &b[i..i + k.len()] == k && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            let mut j = i + k.len();
            while j < b.len() && (b[j] == b' ' || b[j] == b'=') {
                j += 1;
            }
            if let Some((v, end)) = quantity_at(&low, j) {
                let raw = &low[j..end];
                let unit = raw.ends_with("nm") || raw.ends_with("um") || raw.contains("micron") || raw.ends_with("µm") || raw.ends_with("cm");
                let exp = raw.contains('e');
                return Some(if unit || exp { v } else if v < 1e-5 { v } else { v * 1e-6 });
            }
        }
        i += 1;
    }
    None
}

/// A technology node in a header: `130nm`, `0.35u CMOS`, `0.18 micron`, `0.5 um`, `90nm`.
fn header_node(text: &str) -> Option<f64> {
    let low = text.to_ascii_lowercase();
    let b = low.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'.')) {
            if let Some((v, end)) = quantity_at(&low, i) {
                let raw = &low[i..end];
                let unit = raw.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '+' || c == '-' || c == ' ' || c == 'e');
                let ok = matches!(unit, "nm" | "um" | "µm" | "micron" | "microns" | "u");
                if ok && (1e-9..=1e-4).contains(&v) {
                    return Some(v);
                }
                i = end.max(i + 1);
                continue;
            }
        }
        i += 1;
    }
    None
}

// ------------------------------------------------------------------------------------------------------ the model card

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Body {
    Mos { pch: bool, vdmos: bool },
    Bjt { pnp: bool },
}

/// One `.model` card read from the vendor deck: its transistor class and its parameters (with the deck's `.param`s).
#[derive(Clone, Debug)]
struct Card {
    body: Body,
    mtype: String,
    name: String,
    params: Vec<Param>,
    env: HashMap<String, f64>,
}

impl Card {
    fn param(&self, key: &str) -> Option<f64> {
        param_val(&self.params, key, &self.env)
    }

    fn level(&self) -> Option<f64> {
        self.param("level")
    }
}

/// Join the logical `.model` cards of a deck: a `.model` line plus its `+` continuation lines, skipping blank and
/// comment lines between them (as ngspice and the library parser do).
fn logical_model_cards(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if t.get(..6).map(|s| s.eq_ignore_ascii_case(".model")).unwrap_or(false) && t.as_bytes().get(6).map(|c| c.is_ascii_whitespace()).unwrap_or(false) {
            let mut card = t.to_string();
            i += 1;
            loop {
                let mut j = i;
                while j < lines.len() {
                    let t = lines[j].trim();
                    if t.is_empty() || t.starts_with('*') {
                        j += 1;
                    } else {
                        break;
                    }
                }
                if j < lines.len() && lines[j].trim_start().starts_with('+') {
                    card.push(' ');
                    card.push_str(lines[j].trim_start().trim_start_matches('+'));
                    i = j + 1;
                } else {
                    i = j;
                    break;
                }
            }
            out.push(card);
        } else {
            i += 1;
        }
    }
    out
}

/// Numeric environment of the deck's `.param` cards (continuations joined), in order.
fn deck_env(lines: &[String]) -> HashMap<String, f64> {
    let mut env: HashMap<String, f64> = HashMap::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        if t.get(..6).map(|s| s.eq_ignore_ascii_case(".param")).unwrap_or(false) {
            let mut l = t.to_string();
            let mut j = i + 1;
            loop {
                let mut k = j;
                while k < lines.len() {
                    let s = lines[k].trim();
                    if s.is_empty() || s.starts_with('*') {
                        k += 1;
                    } else {
                        break;
                    }
                }
                if k < lines.len() && lines[k].trim_start().starts_with('+') {
                    l.push(' ');
                    l.push_str(lines[k].trim_start().trim_start_matches('+'));
                    j = k + 1;
                } else {
                    break;
                }
            }
            for (k, v) in crate::convert::param_assignments(&l) {
                if let Ok(x) = crate::expr::eval_const(&v, &env) {
                    env.insert(k.to_ascii_lowercase(), x);
                }
            }
        }
        i += 1;
    }
    env
}

fn param_val(params: &[Param], key: &str, env: &HashMap<String, f64>) -> Option<f64> {
    let mut found = None;
    for p in params {
        if p.key.eq_ignore_ascii_case(key) {
            if let Some(v) = &p.value {
                // some converted-from-document cards keep a literal `\par` after a value (`VAF=10.158\par`)
                let v = v.split("\\par").next().unwrap_or(v).trim();
                let t = v.trim().trim_matches(|c| c == '{' || c == '}' || c == '\'');
                if let Some(x) = crate::text::spice_num(t) {
                    found = Some(x);
                } else if let Ok(x) = crate::expr::eval_const(v, env) {
                    found = Some(x);
                }
            }
        }
    }
    found
}

fn param_keys(params: &[Param], keys: &[&str], env: &HashMap<String, f64>) -> Option<f64> {
    for k in keys {
        if let Some(v) = param_val(params, k, env) {
            return Some(v);
        }
    }
    None
}

/// Read the `.model` card of a deck: the one whose name is `model` (the converted deck may carry a renamed one),
/// else the only MOS / BJT `.model` of the closure.
fn read_card(kind: &str, deck: &Deck, model: &str) -> Result<Card, FitError> {
    let env = deck_env(&deck.lines);
    let cards = logical_model_cards(&deck.lines);
    let mut parsed: Vec<(String, String, Vec<Param>)> = Vec::new();
    for c in &cards {
        if let Some((name, mtype, _, params)) = crate::parse::parse_model_card(c) {
            parsed.push((name, mtype.to_ascii_uppercase(), params));
        }
    }
    let want = model.trim().to_ascii_lowercase();
    let is_transistor = |t: &str| matches!(t, "NMOS" | "PMOS" | "VDMOS" | "NPN" | "PNP" | "LPNP");
    let pick = parsed
        .iter()
        .find(|(n, _, _)| n.trim().to_ascii_lowercase() == want)
        .or_else(|| parsed.iter().find(|(_, t, _)| is_transistor(t)))
        .ok_or_else(|| format!("no transistor .model card in the vendor deck for `{model}`"))?;
    let (name, mtype, params) = pick;
    let pch = kind == "pmos" || params.iter().any(|p| p.key.eq_ignore_ascii_case("pchan"));
    let pnp = kind == "pnp";
    let body = match mtype.as_str() {
        "VDMOS" => Body::Mos { pch, vdmos: true },
        "NMOS" | "PMOS" => Body::Mos { pch, vdmos: false },
        "NPN" | "PNP" | "LPNP" => Body::Bjt { pnp },
        other => return Err(format!("{other} model is not a MOS or BJT transistor level").into()),
    };
    Ok(Card { body, mtype: mtype.clone(), name: name.clone(), params: params.clone(), env })
}

// ------------------------------------------------------------------------------------------------------ corner parameters

/// Identifiers of a value expression (`1.197E-06-dxl` -> `dxl`), as the closure's `idents` reads them.
fn value_idents(s: &str, out: &mut BTreeSet<String>) {
    let mut cur = String::new();
    for c in s.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_alphanumeric() || c == '_' {
            cur.push(c.to_ascii_lowercase());
        } else if !cur.is_empty() {
            if !cur.starts_with(|c: char| c.is_ascii_digit()) {
                out.insert(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
}

/// Identifiers on the right of every `=` of a card (the values), which is where a model card names the parameters
/// it uses (`LMIN='1.197E-06-dxl'`, `TOX=toxn`, `Vto={1.35-(3m-1m)*(temp-25)}`).
fn rhs_idents(card: &str, out: &mut BTreeSet<String>) {
    for tok in crate::parse::split_tokens(card) {
        if let Some((_, v)) = tok.split_once('=') {
            value_idents(v, out);
        }
    }
}

/// The `.param` declarations of a vendor file with their `.LIB` section (also inside the corner sections), in file
/// order: `(section, name, value)`.
fn file_params(path: &std::path::Path) -> Vec<(Option<String>, String, String)> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut section: Option<String> = None;
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim();
        let low = t.to_ascii_lowercase();
        if low.starts_with(".lib") {
            let toks: Vec<&str> = t.split_whitespace().collect();
            // `.LIB <name>` opens a section; `.lib <file> <section>` selects one (not a section of this file)
            if toks.len() == 2 && !toks[1].contains('\\') && !toks[1].contains('/') && !toks[1].contains('.') {
                section = Some(toks[1].trim_matches(|c| c == '\'' || c == '"').to_ascii_lowercase());
            }
            i += 1;
            continue;
        }
        if low.starts_with(".endl") {
            section = None;
            i += 1;
            continue;
        }
        if low.starts_with(".param") {
            let mut card = t.to_string();
            let mut j = i + 1;
            loop {
                let mut k = j;
                while k < lines.len() {
                    let s = lines[k].trim();
                    if s.is_empty() || s.starts_with('*') {
                        k += 1;
                    } else {
                        break;
                    }
                }
                if k < lines.len() && lines[k].trim_start().starts_with('+') {
                    card.push(' ');
                    card.push_str(lines[k].trim_start().trim_start_matches('+'));
                    j = k + 1;
                } else {
                    break;
                }
            }
            for (name, value) in crate::convert::param_assignments(&card) {
                out.push((section.clone(), name.to_ascii_lowercase(), value));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// The value of a file parameter: the typical corner (`TT` / `TT_5V`) first, then a top-level one, else the first.
fn pick_param(defs: &[(Option<String>, String, String)], name: &str) -> Option<String> {
    let cands: Vec<&(Option<String>, String, String)> = defs.iter().filter(|d| d.1 == name).collect();
    if cands.is_empty() {
        return None;
    }
    cands
        .iter()
        .find(|d| d.0.as_deref().is_some_and(|s| s == "tt" || s.starts_with("tt_")))
        .or_else(|| cands.iter().find(|d| d.0.is_none()))
        .or_else(|| cands.first())
        .map(|d| d.2.clone())
}

/// A model name ngspice can read: `$` starts a comment in SPICE (a Micro-Cap card `.model $BSIM3_N NMOS` gives "no
/// model type given"), so every `$` in the name is replaced by `x` (in the `.model` line and on the DUT line).
fn safe_model_name(name: &str) -> String {
    name.replace('$', "x")
}

/// Add the `.param`s the deck uses but does not define from the vendor file's `.param` declarations (typical corner),
/// and make `$` model names readable. A deck that needs neither comes back as one clone.
fn augment_deck(path: &std::path::Path, deck: &Deck) -> Deck {
    let mut out = deck.clone();
    for l in out.lines.iter_mut() {
        let t = l.trim_start();
        if t.len() > 6 && t[..6].eq_ignore_ascii_case(".model") && t.as_bytes()[6].is_ascii_whitespace() {
            if l.contains('$') {
                *l = l.replace('$', "x");
            }
        }
    }
    let mut defined: BTreeSet<String> = BTreeSet::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    for l in &deck.lines {
        let t = l.trim();
        if t.is_empty() || t.starts_with('*') {
            continue;
        }
        let w = t.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if matches!(w.as_str(), ".param" | ".csparam") {
            for (k, v) in crate::convert::param_assignments(t) {
                defined.insert(k.to_ascii_lowercase());
                value_idents(&v, &mut used);
            }
        } else if w == ".func" {
            let rest = t[w.len()..].trim();
            if let Some(n) = rest.split(|c: char| c == '(' || c.is_whitespace() || c == '=').next() {
                defined.insert(n.to_ascii_lowercase());
            }
            if let Some(i) = rest.find('{') {
                value_idents(&rest[i..], &mut used);
            }
        } else {
            rhs_idents(t, &mut used);
        }
    }
    let unknown: Vec<String> = used.difference(&defined).cloned().collect();
    if unknown.is_empty() {
        return out;
    }
    let defs = file_params(path);
    let mut extra: Vec<String> = Vec::new();
    let mut added: BTreeSet<String> = BTreeSet::new();
    let mut todo = unknown;
    while let Some(name) = todo.pop() {
        if defined.contains(&name) || added.contains(&name) {
            continue;
        }
        if let Some(v) = pick_param(&defs, &name) {
            added.insert(name.clone());
            extra.push(format!(".param {name}={v}"));
            let mut more = BTreeSet::new();
            value_idents(&v, &mut more);
            for m in more {
                if !defined.contains(&m) && !added.contains(&m) {
                    todo.push(m);
                }
            }
        }
    }
    if extra.is_empty() {
        return out;
    }
    for e in extra.iter().rev() {
        out.lines.insert(0, e.clone());
        out.origin.insert(0, None);
    }
    out
}

/// The numeric environment of the vendor file's `.param` cards (typical corner preferred), then the deck's own
/// `.param`s: what an expression on a model card can evaluate against.
fn env_of(path: &std::path::Path, deck: &Deck) -> HashMap<String, f64> {
    let defs = file_params(path);
    let mut want: BTreeMap<String, (u8, String)> = BTreeMap::new();
    for (sec, name, val) in &defs {
        let rank = match sec.as_deref() {
            Some(s) if s == "tt" || s.starts_with("tt_") => 0u8,
            None => 1,
            _ => 2,
        };
        match want.get(name) {
            Some((r, _)) if *r <= rank => {}
            _ => {
                want.insert(name.clone(), (rank, val.clone()));
            }
        }
    }
    let mut env: HashMap<String, f64> = HashMap::new();
    for _ in 0..4 {
        for (_, name, val) in &defs {
            if env.contains_key(name) {
                continue;
            }
            if want.get(name).map(|(_, v)| v == val).unwrap_or(false) {
                if let Ok(x) = crate::expr::eval_const(val, &env) {
                    env.insert(name.clone(), x);
                }
            }
        }
    }
    for (k, v) in deck_env(&deck.lines) {
        env.insert(k, v);
    }
    env
}

// ------------------------------------------------------------------------------------------------------ ngspice runner

/// The vendor card in a bench: the deck (`rig.deck`), its mode (`rig.mode`) and the DUT instance line of the card.
struct CardRig<'a> {
    deck: &'a Deck,
    mode: Mode,
    model: String,
    device: DeviceLine,
    /// Instance geometry of the DUT (`W=... L=... AD=...`), empty for a card with no size (VDMOS, BJT).
    size: String,
    timeout: Duration,
    dead: bool,
}

enum DeviceLine {
    Mos4,
    Mos3,
    Bjt,
}

impl CardRig<'_> {
    fn dut(&self) -> String {
        let g = if self.size.is_empty() { String::new() } else { format!(" {}", self.size) };
        match self.device {
            DeviceLine::Mos4 => format!("M1 d g 0 0 {}{}", self.model, g),
            DeviceLine::Mos3 => format!("M1 d g 0 {}{}", self.model, g),
            DeviceLine::Bjt => format!("Q1 c b 0 {}{}", self.model, g),
        }
    }

    /// Run `ana` with `src` around the card, one relaxed retry on a convergence failure (as `PinRig::run`).
    fn run(&mut self, title: &str, src: &[String], ana: &str) -> Result<Plot, NgFail> {
        let mut last: Option<NgFail> = None;
        for opts in [
            ".options reltol=1e-3 itl1=500 itl2=200".to_string(),
            ".options reltol=1e-3 abstol=1e-10 vntol=1e-5 gmin=1e-10 rshunt=1e12 itl1=1000 itl2=500 method=gear".to_string(),
        ] {
            let mut lines = vec![opts];
            lines.extend(src.iter().cloned());
            lines.push(self.dut());
            lines.push(ana.to_string());
            let a = assemble(self.deck, title, &lines);
            match ng::run(&a.lines, self.mode, self.timeout) {
                Ok(p) => return Ok(p),
                Err(mut f) => {
                    if std::env::var_os("BSPICE_ACC_DEBUG").is_some() {
                        let head: Vec<&String> = a.lines.iter().take(8).collect();
                        eprintln!("[accurate] `{title}` failed on {} lines (deck line {:?}): {} | head: {:?}", a.lines.len(), f.deck_line, f.message.chars().take(140).collect::<String>(), head);
                    }
                    if f.fatal {
                        self.dead = true;
                    }
                    let retry = f.kind == "run" && !f.fatal;
                    f.message = format!("{title}: {}", f.message);
                    last = Some(f);
                    if !retry {
                        break;
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| NgFail { kind: "run", message: format!("{title}: no deck to run"), deck_line: None, lines: vec![], fatal: false }))
    }
}

fn card_rig<'a>(deck: &'a Deck, mode: Mode, model: String, device: DeviceLine, size: String, timeout: Duration) -> CardRig<'a> {
    CardRig { deck, mode, model, device, size, timeout, dead: false }
}

// ------------------------------------------------------------------------------------------------------ MOS measurement

/// Everything measured about one MOS card at one size.
#[derive(Clone, Debug, Default)]
struct MosSize {
    w: f64,
    l: f64,
    /// `curves[0]` is the transfer `Id(Vgs)` at `Vds` = 0.1 V; the others are `Id(Vds)` at the chosen gate voltages.
    curves: Vec<Curve>,
    /// Gate voltage and vendor on-resistance at the last point of the transfer curve (the on point).
    vgs_on: f64,
    rds_vendor: f64,
    /// Threshold (0.1 %-of-max crossing of the transfer) and on-current (top of the output bench).
    vth: f64,
    ion: f64,
    /// `Id(Vds)` curves reach |Vds| = vd_max; the transfer reaches |Vgs| = vg_max; the bench in words.
    bench: String,
    vds_cap: f64,
    ciss: f64,
    crss: f64,
    coss: f64,
    crss_low: f64,
    /// Body diode forward drop at 1 A or 0.1 A: (V, I).
    vf: Option<(f64, f64)>,
    /// Off-state breakdown (Vds at 1 mA with Vgs = 0) when reached below 60 V.
    bv: Option<f64>,
}

/// The gate / drain range of the MOS bench: power bench for VDMOS and level 1..3 cards, a low-voltage range from the
/// oxide thickness for a short-channel card (level above 3): 0.6 V per nm, clamped to 1..6 V.
fn bench_range(card: &Card, geom: &Geom, vdmos: bool) -> (f64, f64, f64, f64, f64) {
    let level = card.level();
    let power = vdmos || level.map_or(true, |l| l <= 3.5);
    if vdmos {
        (10.0, 10.0, 0.1, 0.1, 2.0)
    } else if power {
        (20.0, 10.0, 0.1, 0.1, 2.0)
    } else {
        let tox = geom.tox;
        let vg = tox.map(|t| (0.6 * t * 1e9).clamp(1.0, 6.0)).unwrap_or(3.0);
        let step = (vg / 40.0).max(0.01);
        (vg, vg, step, step, 0.2)
    }
}

/// Measure the MOS card at one size: transfer `Id(Vgs)` at Vds = 0.1 V and three output curves, the on point,
/// breakdown and body diode on the power bench, capacitances at 1 MHz.
fn measure_mos_size(cr: &mut CardRig, card: &Card, geom: &Geom, pch: bool, vdmos: bool) -> Result<MosSize, NgFail> {
    let s = if pch { -1.0 } else { 1.0 };
    let level = card.level();
    let power = vdmos || level.map_or(true, |l| l <= 3.5);
    let (vgmax, vdmax, vgstep, vdstep, min_gate) = bench_range(card, geom, vdmos);
    let t0 = std::time::Instant::now();
    let dbg = std::env::var_os("BSPICE_ACC_DEBUG").is_some();
    // transfer Id(Vgs) at Vds = 0.1 V (the kind's polarity; the catalog kind was validated with the card)
    let tr_src = vec![format!("VD d 0 DC {}", 0.1 * s), "VG g 0 DC 0".to_string()];
    let p = sweep(cr, "accurate transfer", &tr_src, "VG", 0.0, s * vgmax, s * vgstep)?;
    let id = p.get("i(vd)").ok_or_else(|| nofail("no i(vd) in the transfer sweep"))?;
    let tr: Vec<(f64, f64)> = p.x.iter().zip(id).map(|(&x, &i)| (s * x, -s * i)).filter(|q| q.0.is_finite() && q.1.is_finite()).collect();
    let imax = tr.iter().fold(0.0_f64, |m, q| m.max(q.1));
    if !(imax.is_finite() && imax > 1e-9) {
        return Err(nofail(&format!("no drain current in the transfer sweep (max {imax:.3e} A at Vds = 0.1 V, |Vgs| <= {vgmax} V)")));
    }
    let mut vth = x_at_level(&tr, 1e-3 * imax).unwrap_or(0.0);
    if tr.first().map(|q| q.1 > 1e-2 * imax).unwrap_or(false) {
        // a depletion-mode device conducts at Vgs = 0 (a real on-state, not subthreshold leakage, which is far below
        // 1 % of the transfer maximum): sweep the negative gate range to find its turn-off crossing
        let p2 = sweep(cr, "accurate transfer off", &tr_src, "VG", -s * vgmax, 0.0, s * vgstep)?;
        if let Some(id2) = p2.get("i(vd)") {
            let tr2: Vec<(f64, f64)> = p2.x.iter().zip(id2).map(|(&x, &i)| (s * x, -s * i)).collect();
            if let Some(v) = x_at_level(&tr2, 1e-3 * imax) {
                vth = v;
            }
        }
    }
    let lo = (vth + min_gate).min(vgmax);
    let raw_vhi = tr.iter().find(|q| q.1 >= 0.97 * imax).map(|q| q.0);
    let vhi = raw_vhi.map(|v| v.max(lo).min(vgmax)).unwrap_or(vgmax);
    let gates = [vth + 0.25 * (vhi - vth), vth + 0.55 * (vhi - vth), vhi];
    if dbg {
        eprintln!("[accurate] measure: power={power} vdmos={vdmos} vgmax={vgmax} vdmax={vdmax} imax={imax:.4e} vth={vth:.3} vhi={vhi:.3} gates={gates:?} transfer_ms={}", t0.elapsed().as_millis());
    }
    let mut curves = vec![Curve { fixed: 0.1, transfer: true, pts: tr.iter().cloned().filter(|q| q.0 <= vhi + 1e-9).collect(), weight: 1.5 }];
    let mut ion = 0.0;
    for (k, vg) in gates.iter().enumerate() {
        let src = vec!["VD d 0 DC 0".to_string(), format!("VG g 0 DC {}", s * vg)];
        let p = sweep(cr, &format!("accurate output {}", k + 1), &src, "VD", 0.0, s * vdmax, s * vdstep)?;
        let id = p.get("i(vd)").ok_or_else(|| nofail("no i(vd) in the output sweep"))?;
        let pts: Vec<(f64, f64)> = p.x.iter().zip(id).map(|(&x, &i)| (s * x, -s * i)).filter(|q| q.0 >= 0.0 && q.0.is_finite() && q.1.is_finite()).collect();
        if let Some(last) = pts.last() {
            ion = last.1.max(ion);
        }
        curves.push(Curve { fixed: *vg, transfer: false, pts, weight: 0.7 });
    }
    if dbg {
        eprintln!("[accurate] outputs done at {} ms", t0.elapsed().as_millis());
    }
    let last = curves[0].pts.last().copied().unwrap_or((0.0, 0.0));
    if !(last.1 > 0.0) {
        return Err(nofail("the transfer curve carries no current at the on point"));
    }
    let mut d = MosSize {
        w: 0.0,
        l: 0.0,
        curves,
        vgs_on: last.0,
        rds_vendor: 0.1 / last.1,
        vth,
        ion,
        bench: format!("Id(Vgs) at Vds 0.1 V to |Vgs| {} V and three Id(Vds) curves to |Vds| {} V", si(vgmax), si(vdmax)),
        ..Default::default()
    };
    // breakdown (power bench): off device at Vgs = 0, Vds to 60 V; 1 mA crossing
    if power {
        match sweep(cr, "accurate breakdown", &["VD d 0 DC 0".to_string(), "VG g 0 DC 0".to_string()], "VD", 0.0, s * 60.0, s * 1.0) {
            Ok(p) => {
                if let Some(id) = p.get("i(vd)") {
                    let pts: Vec<(f64, f64)> = p.x.iter().zip(id).map(|(&x, &i)| (s * x, -s * i)).collect();
                    d.bv = x_at_level(&pts, 1e-3);
                }
            }
            Err(f) if f.fatal || cr.dead => return Err(f),
            Err(_) => {}
        }
        // body diode: reverse conduction with the gate off, to 2 V
        match sweep(cr, "accurate body diode", &["VD d 0 DC 0".to_string(), "VG g 0 DC 0".to_string()], "VD", 0.0, -s * 2.0, -s * 0.01) {
            Ok(p) => {
                if let Some(id) = p.get("i(vd)") {
                    let pts: Vec<(f64, f64)> = p.x.iter().zip(id).map(|(&x, &i)| (-s * x, s * i)).collect();
                    for cur in [1.0, 0.1] {
                        if let Some(v) = x_at_level(&pts, cur) {
                            d.vf = Some((v, cur));
                            break;
                        }
                    }
                }
            }
            Err(f) if f.fatal || cr.dead => return Err(f),
            Err(_) => {}
        }
        d.vds_cap = d.bv.map_or(30.0, |b| (0.4 * b).clamp(4.0, 30.0));
    } else {
        d.vds_cap = (0.5 * vdmax).max(0.2);
    }
    if dbg {
        eprintln!("[accurate] breakdown/body done at {} ms (power={power})", t0.elapsed().as_millis());
    }
    // capacitances at 1 MHz at the high bias and at 0.1 V (low bias for the VDMOS Cgd curve)
    match measure_caps(cr, s, d.vds_cap) {
        Ok((ciss, crss, coss)) => {
            d.ciss = ciss;
            d.crss = crss;
            d.coss = coss;
        }
        Err(f) if f.fatal || cr.dead => return Err(f),
        Err(_) => {}
    }
    match measure_caps(cr, s, 0.1) {
        Ok((_, crss, _)) => d.crss_low = crss,
        Err(f) if f.fatal || cr.dead => return Err(f),
        Err(_) => {}
    }
    Ok(d)
}

/// The measured sizes of a process card, as the record's detail names them.
fn sizes_note(geom: &Geom) -> String {
    let s = geom.sizes();
    let (lmin, lmax) = (si(geom.lmin.unwrap_or(0.0)), si(geom.lmax.unwrap_or(0.0)));
    let w = match geom.bin_w {
        Some((a, b)) => format!("W = {} and {}, the limits of the bin", si(a), si(b)),
        None => "W = 10 L and 100 L".to_string(),
    };
    format!("; sizes L = {}, {} and {} with {w}; LMIN = {lmin} ({}), LMAX = {lmax}", si(s[0].1), si(s[2].1), si(s[4].1), geom.lmin_src)
}

/// `Ciss`, `Crss`, `Coss` of the card at `Vds = bias`, `Vgs = 0`, 1 MHz.
fn measure_caps(cr: &mut CardRig, s: f64, bias: f64) -> Result<(f64, f64, f64), NgFail> {
    let w = 2.0 * std::f64::consts::PI * 1e6;
    let ac = ".ac lin 1 1e6 1e6";
    let dbg = std::env::var_os("BSPICE_ACC_DEBUG").is_some();
    if dbg {
        eprintln!("[accurate] caps bias {bias} start");
    }
    let pa = cr.run("accurate ciss", &[format!("VD d 0 DC {}", s * bias), "VG g 0 DC 0 AC 1".to_string()], ac)?;
    if dbg {
        eprintln!("[accurate] caps bias {bias} ciss done");
    }
    let ig = pa.cget("i(vg)").ok_or_else(|| nofail("no i(vg) in the AC run"))?;
    let ciss = ig.first().map(|c| c.1.abs() / w).unwrap_or(0.0);
    let pb = cr.run("accurate crss", &[format!("VD d 0 DC {} AC 1", s * bias), "VG g 0 DC 0".to_string()], ac)?;
    if dbg {
        eprintln!("[accurate] caps bias {bias} crss done");
    }
    let ig = pb.cget("i(vg)").ok_or_else(|| nofail("no i(vg) in the AC run"))?;
    let crss = ig.first().map(|c| c.1.abs() / w).unwrap_or(0.0);
    let id = pb.cget("i(vd)").ok_or_else(|| nofail("no i(vd) in the AC run"))?;
    let coss = id.first().map(|c| c.1.abs() / w).unwrap_or(0.0);
    Ok((ciss, crss, coss))
}

// ------------------------------------------------------------------------------------------------------ MOS engine fit

/// Level-3 model parameters of the fit (normalised to an N-channel device: positive voltages and currents; a PMOS
/// card is fitted with the same positive form and its record negates `vto`). The geometry (`w`, `l`, `tox`, `ld`,
/// `cgso`, `cgdo`) is the real one from the card / instance; `rd` and `rs` are the series resistances at the
/// reference geometry and scale with `1/W` at the other sizes.
#[derive(Clone, Copy, Debug)]
struct M3 {
    vto: f64,
    kp: f64,
    theta: f64,
    nsub: f64,
    kappa: f64,
    vmax: f64,
    rd: f64,
    rs: f64,
}

fn m3_bounds() -> (Vec<f64>, Vec<f64>) {
    let lo = vec![(0.02f64).ln(), (1e-14f64).ln(), (0.001f64).ln(), (1e15f64).ln(), (1e-3f64).ln(), (1000.0f64).ln(), (1e-8f64).ln(), (1e-8f64).ln()];
    let hi = vec![(30.0f64).ln(), (1e3f64).ln(), (5.001f64).ln(), (1e19f64).ln(), (5.0f64).ln(), (1e7f64 + 1000.0).ln(), (1e5f64).ln(), (1e5f64).ln()];
    (lo, hi)
}

fn m3_decode(x: &[f64]) -> M3 {
    M3 { vto: x[0].exp() - 6.0, kp: x[1].exp(), theta: x[2].exp() - 0.001, nsub: x[3].exp(), kappa: x[4].exp(), vmax: x[5].exp() - 1000.0, rd: x[6].exp(), rs: x[7].exp() }
}

fn m3_encode(m: &M3) -> Vec<f64> {
    vec![
        (m.vto + 6.0).max(0.02).ln(),
        m.kp.max(1e-16).ln(),
        (m.theta + 0.001).max(1e-9).ln(),
        m.nsub.max(1e8).ln(),
        m.kappa.max(1e-9).ln(),
        (m.vmax + 1000.0).max(1.0).ln(),
        m.rd.max(1e-10).ln(),
        m.rs.max(1e-10).ln(),
    ]
}

/// The engine parameters of a level-3 part at one geometry: the fitted set (`vto`, `kp`, `theta`, `nsub`, `kappa`,
/// `vmax`, `rd`, `rs`), the real geometry (`w`, `l`, `tox`, `ld`, `cgso`, `cgdo`) and the instance parameters of the
/// size (`ad`, `as`, `pd`, `ps`, `m`, `nrd`, `nrs` when the vendor line gave them).
fn m3_params(m: &M3, set: &L3Set) -> BTreeMap<String, f64> {
    let mut p = BTreeMap::new();
    p.insert("level".into(), 3.0);
    p.insert("vto".into(), m.vto);
    p.insert("kp".into(), m.kp);
    p.insert("theta".into(), m.theta);
    p.insert("nsub".into(), m.nsub);
    p.insert("kappa".into(), m.kappa);
    p.insert("vmax".into(), m.vmax);
    p.insert("rd".into(), m.rd);
    p.insert("rs".into(), m.rs);
    p.insert("phi".into(), 0.7);
    p.insert("gamma".into(), 0.0);
    p.insert("ld".into(), set.ld);
    p.insert("cgso".into(), set.cgso);
    p.insert("cgdo".into(), set.cgdo);
    p.insert("w".into(), set.w);
    p.insert("l".into(), set.l);
    if let Some(t) = set.tox {
        p.insert("tox".into(), t);
    }
    for (k, v) in &set.extra {
        p.insert(k.clone(), *v);
    }
    p
}

/// VDMOS model parameters of the fit (normalised N-channel).
#[derive(Clone, Copy, Debug)]
struct Vd {
    vto: f64,
    kp: f64,
    mtriode: f64,
    theta: f64,
    lambda: f64,
    rd: f64,
    rs: f64,
    bv: Option<f64>,
}

fn vd_bounds() -> (Vec<f64>, Vec<f64>) {
    let lo = vec![(0.02f64).ln(), (1e-9f64).ln(), (0.05f64).ln(), (0.001f64).ln(), (1e-4f64).ln(), (1e-6f64).ln(), (1e-6f64).ln()];
    let hi = vec![(30.0f64).ln(), (1e3f64).ln(), (5.0f64).ln(), (5.001f64).ln(), (11.0f64).ln(), (1e5f64).ln(), (1e5f64).ln()];
    (lo, hi)
}

fn vd_decode(x: &[f64], bv: Option<f64>) -> Vd {
    Vd { vto: x[0].exp() - 6.0, kp: x[1].exp(), mtriode: x[2].exp(), theta: x[3].exp() - 0.001, lambda: x[4].exp() - 1e-4, rd: x[5].exp(), rs: x[6].exp(), bv }
}

fn vd_encode(v: &Vd) -> Vec<f64> {
    vec![
        (v.vto + 6.0).max(0.02).ln(),
        v.kp.max(1e-12).ln(),
        v.mtriode.max(1e-6).ln(),
        (v.theta + 0.001).max(1e-9).ln(),
        (v.lambda + 1e-4).max(1e-9).ln(),
        v.rd.max(1e-12).ln(),
        v.rs.max(1e-12).ln(),
    ]
}

fn vd_params(v: &Vd) -> BTreeMap<String, f64> {
    let mut p = BTreeMap::new();
    p.insert("vto".into(), v.vto);
    p.insert("kp".into(), v.kp);
    p.insert("mtriode".into(), v.mtriode);
    p.insert("theta".into(), v.theta);
    p.insert("lambda".into(), v.lambda);
    p.insert("rd".into(), v.rd);
    p.insert("rs".into(), v.rs);
    p.insert("subshift".into(), 0.0);
    p.insert("ksubthres".into(), 0.1);
    if let Some(bv) = v.bv.filter(|b| *b > 1.0 && b.is_finite()) {
        p.insert("bv".into(), bv);
        p.insert("ibv".into(), 1e-3);
        p.insert("nbv".into(), 1.0);
    }
    p
}

/// One DC sweep of an engine MOS part on a measured curve's own x grid; the normalised drain current
/// `Id = -I(VD)` at every measured x (interpolated when the grid differs).
fn engine_mos_curve(params: &BTreeMap<String, f64>, curve: &Curve, vdmos: bool) -> Result<Vec<f64>, FitError> {
    let n = curve.pts.len();
    if n < 2 {
        return Ok(vec![0.0; n]);
    }
    let (x0, x1) = (curve.pts[0].0, curve.pts[n - 1].0);
    let step = (x1 - x0) / (n - 1) as f64;
    let (vd, vg, src) = if curve.transfer { (0.1, 0.0, "VG") } else { (0.0, curve.fixed, "VD") };
    let bench = Bench {
        name: "accurate".into(),
        els: vec![
            El::V { name: "VD".into(), p: "d".into(), n: "0".into(), src: Src::Dc(vd) },
            El::V { name: "VG".into(), p: "g".into(), n: "0".into(), src: Src::Dc(vg) },
            El::Dut { nodes: vec!["d".into(), "g".into(), "0".into()] },
        ],
        ana: Ana::Dc { src: src.into(), start: x0, stop: x1, step },
        reltol: 1e-6,
    };
    let (xs, vals) = engine_dc(&bench, "nmos", if vdmos { Some("vdmos") } else { None }, params, &["I(VD)"])?;
    let id = &vals[0];
    let mut out = Vec::with_capacity(n);
    for &(x, _) in &curve.pts {
        let v = bench::y_at(&xs, id, on_sweep(&xs, x)).ok_or_else(|| format!("the engine sweep does not cover x = {x}"))?;
        out.push(-v);
    }
    Ok(out)
}

/// `x` on the sweep's own scale: the last point of ngspice's scale adds up its steps, so it can stand a rounding error
/// past the end of the engine's (5.472000000000002 V against 5.472).
fn on_sweep(xs: &[f64], x: f64) -> f64 {
    let (Some(&a), Some(&b)) = (xs.first(), xs.last()) else { return x };
    let (lo, hi) = (a.min(b), a.max(b));
    let eps = 1e-9 * (hi - lo);
    if x >= lo - eps && x <= hi + eps { x.clamp(lo, hi) } else { x }
}

/// Every measured curve's engine current (same shape as `curves`).
fn engine_mos_curves(params: &BTreeMap<String, f64>, curves: &[Curve], vdmos: bool) -> Result<Vec<Vec<f64>>, FitError> {
    let mut out = Vec::with_capacity(curves.len());
    for c in curves {
        out.push(engine_mos_curve(params, c, vdmos)?);
    }
    Ok(out)
}

/// One engine DC sweep: the swept scale and the named vectors (`I(VD)`, ...).
fn engine_dc(bench: &Bench, ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>, names: &[&str]) -> Result<(Vec<f64>, Vec<Vec<f64>>), FitError> {
    let json = bench.bsc(ty, variant, params, &[0, 1, 2]);
    let circ = bs_engine::load(&json.to_string()).map_err(|d| d.first().map(|x| x.message.clone()).unwrap_or_default())?;
    let Ana::Dc { src, start, stop, step } = &bench.ana else { return Err("not a DC bench".into()) };
    let o = bs_engine::analysis::SimOptions { reltol: bench.reltol, ..Default::default() };
    let w = bs_engine::analysis::dc_sweep_with(&circ, src, *start, *stop, *step, &o).map_err(|d| d.first().map(|x| x.message.clone()).unwrap_or_default())?;
    let mut vals = Vec::with_capacity(names.len());
    for n in names {
        let s = w.get(n).ok_or_else(|| format!("no {n} in the engine sweep"))?;
        vals.push(s.values.clone());
    }
    Ok((w.t.clone(), vals))
}

/// `(vto, kp_effective_at_this_size, Rds)` from the steepest part of the linear-region transfer curve (the starting
/// point of the fit). `kp` is returned as the device's beta (A/V^2) at this size; the caller divides by `W/L`.
fn mos_start(transfer: &Curve) -> Option<(f64, f64, f64)> {
    let p = &transfer.pts;
    if p.len() < 5 {
        return None;
    }
    let vds = transfer.fixed.max(1e-3);
    let (mut best, mut bk) = (0.0, 0usize);
    for k in 1..p.len() {
        let s = (p[k].1 - p[k - 1].1) / (p[k].0 - p[k - 1].0).max(1e-12);
        if s > best {
            best = s;
            bk = k;
        }
    }
    if best <= 0.0 {
        return None;
    }
    let (x, y) = (0.5 * (p[bk].0 + p[bk - 1].0), 0.5 * (p[bk].1 + p[bk - 1].1));
    let vto = x - y / best;
    let kp = best / vds;
    let last = p[p.len() - 1];
    let rds = if last.1 > 0.0 { vds / last.1 } else { 1.0 };
    Some((vto, kp, rds))
}

fn curve_scale(c: &Curve) -> f64 {
    c.pts.iter().fold(0.0_f64, |m, p| m.max(p.1.abs()))
}

/// The residual of the MOS fit: `sqrt(weight) * (Imodel - Ivendor) / (|Ivendor| + 3 % of the curve maximum)`.
fn mos_residual(engine: &[Vec<f64>], curves: &[Curve]) -> Vec<f64> {
    let mut r = Vec::new();
    for (c, e) in curves.iter().zip(engine.iter()) {
        let floor = 0.03 * curve_scale(c);
        let w = c.weight.sqrt();
        for (k, &(_, y)) in c.pts.iter().enumerate() {
            let m = e.get(k).copied().unwrap_or(f64::NAN);
            if m.is_finite() && y.is_finite() {
                r.push(w * (m - y) / (y.abs() + floor));
            } else {
                // a point ngspice could not evaluate carries no comparison; it is not a fit target either
                r.push(3.0 * w);
            }
        }
    }
    r
}

/// The bench errors of an engine part at one size: `(rms, worst, rds_err, rds_model, vth_model, ion_model)`.
fn mos_error(params: &BTreeMap<String, f64>, meas: &MosSize, vdmos: bool) -> Result<SizeErr, FitError> {
    let eng = engine_mos_curves(params, &meas.curves, vdmos)?;
    let r = mos_residual(&eng, &meas.curves);
    let wsum: f64 = meas.curves.iter().map(|c| c.weight * c.pts.len() as f64).sum();
    let rms = (r.iter().map(|v| v * v).sum::<f64>() / wsum.max(1e-30)).sqrt();
    let worst = r.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let y_on = eng[0].last().copied().filter(|y| *y > 0.0).ok_or("the fitted part carries no current at the on point")?;
    let rds_model = 0.1 / y_on;
    let rds_err = (rds_model / meas.rds_vendor - 1.0).abs();
    // the engine's threshold (the same 0.1 %-of-max crossing as the vendor bench) and on-current
    let tr_x: Vec<f64> = meas.curves[0].pts.iter().map(|q| q.0).collect();
    let tr_y: Vec<f64> = eng[0].clone();
    let imax = tr_y.iter().fold(0.0_f64, |m, v| m.max(*v));
    let mut vth_model = if imax > 0.0 { x_at_level(&tr_x.iter().copied().zip(tr_y.iter().copied()).collect::<Vec<_>>(), 1e-3 * imax).unwrap_or(0.0) } else { 0.0 };
    if imax > 0.0 && tr_y.first().is_some_and(|y| *y > 1e-2 * imax) {
        // a depletion-mode set conducts at Vgs = 0: the same negative-gate sweep as the vendor bench gives its
        // turn-off crossing (the 0.1 %-of-maximum level of the transfer maximum)
        let off: Vec<(f64, f64)> = tr_x.iter().rev().map(|x| (-*x, 0.0)).collect();
        if off.len() >= 2 {
            let c = Curve { fixed: 0.1, transfer: true, pts: off, weight: 1.5 };
            if let Ok(y) = engine_mos_curve(params, &c, vdmos) {
                if let Some(v) = x_at_level(&c.pts.iter().map(|q| q.0).zip(y).collect::<Vec<_>>(), 1e-3 * imax) {
                    vth_model = v;
                }
            }
        }
    }
    let ion_model = eng.last().and_then(|c| c.last().copied()).unwrap_or(0.0);
    Ok(SizeErr { l: meas.l, w: meas.w, rms, worst, rds_err, rds_model, rds_vendor: meas.rds_vendor, vth_model, ion_model })
}

/// A curve thinned to at most `target` points, endpoints kept: the fit runs on the thinned curves (the engine is
/// swept on the same x grid) and the error is measured on the full measured curves.
fn subsample(c: &Curve, target: usize) -> Curve {
    let n = c.pts.len();
    if n <= target || target < 2 {
        return c.clone();
    }
    let stride = (n - 1).div_ceil(target - 1);
    let mut pts: Vec<(f64, f64)> = c.pts.iter().step_by(stride).copied().collect();
    if let Some(end) = c.pts.last().filter(|e| pts.last().map(|q| q.0) != Some(e.0)) {
        pts.push(*end);
    }
    Curve { fixed: c.fixed, transfer: c.transfer, pts, weight: c.weight }
}

/// The real geometry of a level-3 set: `w`, `l` of the reference size, `tox`, `ld`, `cgso`, `cgdo` from the card, and
/// the instance parameters of the size (`ad`, `as`, `pd`, `ps`, `m`, `nrd`, `nrs`).
#[derive(Clone, Debug, Default)]
struct L3Set {
    w: f64,
    l: f64,
    tox: Option<f64>,
    ld: f64,
    cgso: f64,
    cgdo: f64,
    extra: Vec<(String, f64)>,
}

/// One size's bench error of a fitted set.
#[derive(Clone, Debug, Default)]
struct SizeErr {
    l: f64,
    w: f64,
    rms: f64,
    worst: f64,
    rds_err: f64,
    rds_model: f64,
    rds_vendor: f64,
    vth_model: f64,
    ion_model: f64,
}

/// The engine parameters of the set at a size: `rd` and `rs` are the per-width fitted values scaled by `W_ref / W`
/// (the reference width is the set's `w`), so the series resistance follows `1/W`.
fn m3_params_at(m: &M3, set: &L3Set, w: f64, l: f64, extra: &[(String, f64)], scale_series: bool) -> BTreeMap<String, f64> {
    let f = if scale_series && w > 0.0 { set.w / w } else { 1.0 };
    let mm = M3 { rd: m.rd * f, rs: m.rs * f, ..*m };
    let mut s = set.clone();
    s.w = w;
    s.l = l;
    s.extra = extra.to_vec();
    m3_params(&mm, &s)
}

/// A level-1..3 card's own `VTO`, `KP` (and `RD`, `RS`, `THETA`, `KAPPA`, `VMAX` where the card gives them) as the
/// first fit start, in the normalised N-channel form. A power card with a huge W/L is measured far from the generic
/// start (its low-Vds transfer is dominated by RD), so its own card is the right place to start.
fn card_start_m3(card: &Card, pch: bool) -> Option<M3> {
    let kp = card.param("kp")?;
    let vto = card.param("vto")?;
    let vto = if pch { -vto } else { vto };
    if !(vto.is_finite() && kp.is_finite() && kp > 0.0 && vto > -6.0 && vto < 20.0) {
        return None;
    }
    Some(M3 { vto, kp, theta: card.param("theta").unwrap_or(0.0), nsub: card.param("nsub").unwrap_or(3e16), kappa: card.param("kappa").unwrap_or(0.2), vmax: card.param("vmax").unwrap_or(0.0), rd: card.param("rd").unwrap_or(0.0), rs: card.param("rs").unwrap_or(0.0) })
}

/// Above this share of the limits [`fit_l3`] looks for a better set from other starts.
const REFIT_RATIO: f64 = 0.2;

/// Fit one level-3 set over the measured sizes. `geom` carries the real `tox`, `ld`, `cgso`, `cgdo` and the sizes
/// carry the instance parameters; `series_scaled` evaluates the set with `RD`/`RS` scaled by `1/W` (the process
/// rule) and the reference width is the first size's `W`. `card` is the card's own level-3 start when it has one
/// (`card_start_m3`), tried first and alone when it already fits the curves. Returns the rounded record set, the
/// engine parameters and the measured error of every size with that set (the series rule is the same one the fit used).
fn fit_l3(sizes: &[MosSize], geom: &Geom, extras: &[Vec<(String, f64)>], series_scaled: bool, card: Option<M3>) -> Result<(M3, L3Set, Vec<SizeErr>, f64, f64), FitError> {
    let first = sizes.first().ok_or("no size was measured")?;
    let w_ref = first.w;
    let l_ref = first.l;
    let set = L3Set { w: w_ref, l: l_ref, tox: geom.tox, ld: geom.ld, cgso: geom.cgso, cgdo: geom.cgdo, extra: extras.first().cloned().unwrap_or_default() };
    let transfer = first.curves.first().ok_or("no transfer curve")?;
    let (vto0, beta0, rds) = mos_start(transfer).ok_or("the transfer curve never rises")?;
    let fits: Vec<Vec<Curve>> = sizes
        .iter()
        .map(|s| {
            let targets = if series_scaled { (25usize, 13usize) } else { (41, 25) };
            s.curves.iter().map(|c| subsample(c, if c.transfer { targets.0 } else { targets.1 })).collect()
        })
        .collect();
    let npts: usize = fits.iter().flatten().map(|c| c.pts.len()).sum();
    let leff = (l_ref - 2.0 * set.ld).max(1e-9);
    let kp0 = (beta0 * leff / w_ref.max(1e-12)).clamp(1e-13, 1e2);
    let vto0 = vto0.clamp(-5.0, 12.0);
    let rd0 = (0.2 * rds).clamp(1e-6, 1e4);
    let rs0 = rd0;
    let (mut lo, mut hi) = m3_bounds();
    // Keep the search near the measured device. Without these bounds a very wide card (W/L = 1e6, as on a 2 m wide
    // power MOSFET card) lets the fit try a per-square KP 1000x the measured one together with a series resistance
    // 1000x the measured on-resistance: a channel current of kiloamps in the engine's DC sweep, which takes seconds
    // per residual. The threshold stays within 4 V of the measured one, KP within 100x, RD/RS within the measured
    // on-resistance (the on-resistance includes the channel, so RD and RS cannot exceed it).
    let kp_lo = (kp0 / 100.0).clamp(1e-14, 1e3);
    let kp_hi = (kp0 * 100.0).clamp(kp_lo, 1e3);
    lo[1] = lo[1].max(kp_lo.ln());
    hi[1] = hi[1].min(kp_hi.ln());
    let vto_lo = (vto0 - 4.0).clamp(-5.9, 20.0);
    let vto_hi = (vto0 + 4.0).clamp(-5.9, 20.0);
    lo[0] = lo[0].max((vto_lo + 6.0).max(0.02).ln());
    hi[0] = hi[0].min((vto_hi + 6.0).max(0.02).ln());
    let r_lo = (rds / 1000.0).clamp(1e-8, 1e5);
    let r_hi = (rds * 4.0).clamp(r_lo, 1e5);
    lo[6] = lo[6].max(r_lo.ln());
    hi[6] = hi[6].min(r_hi.ln());
    lo[7] = lo[7].max(r_lo.ln());
    hi[7] = hi[7].min(r_hi.ln());
    let starts: Vec<Vec<f64>> = vec![
        m3_encode(&M3 { vto: vto0, kp: kp0, theta: 0.05, nsub: 3e16, kappa: 0.2, vmax: 0.0, rd: rd0, rs: rs0 }),
        m3_encode(&M3 { vto: vto0 - 0.2, kp: kp0 * 0.7, theta: 0.2, nsub: 3e16, kappa: 0.5, vmax: 1e4, rd: rd0 * 2.0, rs: rs0 * 2.0 }),
    ];
    let cap_extra = extras.to_vec();
    let dbg = std::env::var_os("BSPICE_ACC_DEBUG").is_some();
    if dbg {
        eprintln!("[accurate] fit_l3: {} sizes, w_ref={:.3e} l_ref={:.3e} ld={:.2e} tox={:?} kp0={:.3e} rd0={:.3e} rds={:.3e}", sizes.len(), w_ref, l_ref, set.ld, set.tox, kp0, rd0, rds);
    }
    let resid = |x: &[f64]| -> Vec<f64> {
        let t = std::time::Instant::now();
        let m = m3_decode(x);
        let mut r = Vec::new();
        for (k, s) in sizes.iter().enumerate() {
            let p = m3_params_at(&m, &set, s.w, s.l, cap_extra.get(k).map(|v| v.as_slice()).unwrap_or(&[]), series_scaled);
            match engine_mos_curves(&p, &fits[k], false) {
                Ok(e) => r.extend(mos_residual(&e, &fits[k])),
                Err(_) => r.extend(std::iter::repeat_n(3.0, fits[k].iter().map(|c| c.pts.len()).sum::<usize>())),
            }
        }
        if dbg && t.elapsed().as_millis() > 300 {
            eprintln!("[accurate] slow residual {} ms: vto={:.2} kp={:.2e} theta={:.3} nsub={:.2e} kappa={:.2} vmax={:.0} rd={:.2} rs={:.2}", t.elapsed().as_millis(), m.vto, m.kp, m.theta, m.nsub, m.kappa, m.vmax, m.rd, m.rs);
        }
        r
    };
    let mut starts = starts;
    let mut best: Option<(Vec<f64>, f64)> = None;
    if let Some(m) = card {
        let x0: Vec<f64> = m3_encode(&m).iter().zip(lo.iter().zip(hi.iter())).map(|(v, (a, b))| v.clamp(*a, *b)).collect();
        let (x, cost) = lm(&x0, &lo, &hi, &resid, 36);
        if cost.is_finite() {
            best = Some((x, cost));
            // already within 10 % RMS on every measured curve: no other start can improve what the limits need
            if cost <= 0.01 * npts as f64 {
                starts.clear();
            }
        }
    }
    for s in starts {
        let x0: Vec<f64> = s.iter().zip(lo.iter().zip(hi.iter())).map(|(v, (a, b))| v.clamp(*a, *b)).collect();
        let (x, cost) = lm(&x0, &lo, &hi, &resid, 36);
        if cost.is_finite() && best.as_ref().is_none_or(|b| cost < b.1) {
            best = Some((x, cost));
        }
    }
    let (x, _) = best.ok_or("the fit found no finite error from any start")?;
    // the set as it is stored (rounded) and its measured error at every size: vto, kp, theta, nsub, kappa, vmax, rd, rs
    let judge = |x: &[f64]| -> Result<(M3, Vec<SizeErr>, f64), FitError> {
        let m = m3_decode(x);
        let r = M3 { vto: sig(m.vto), kp: sig(m.kp), theta: sig(m.theta), nsub: sig(m.nsub), kappa: sig(m.kappa), vmax: sig(m.vmax), rd: sig(m.rd), rs: sig(m.rs) };
        let mut per = Vec::new();
        for (k, s) in sizes.iter().enumerate() {
            let ex = cap_extra.get(k).map(|v| v.as_slice()).unwrap_or(&[]);
            let p = m3_params_at(&r, &set, s.w, s.l, ex, series_scaled);
            let mut e = mos_error(&p, s, false).map_err(|m| format!("L={} W={}: {m}", si(s.l), si(s.w)))?;
            e.l = s.l;
            e.w = s.w;
            per.push(e);
        }
        let ratio = per.iter().fold(0.0_f64, |m, e| m.max((e.rms / MAX_MOS_RMS).max(e.rds_err / MAX_RDS_ERR)));
        Ok((r, per, ratio))
    };
    let mut got = judge(&x);
    if got.as_ref().map_or(true, |g| g.2 > REFIT_RATIO) {
        // The curve residual counts the points near the threshold as much as the on state, and THETA stays where it fell to
        // zero, so a fit can end on a wrong on-resistance. Fit again with the on-resistance of every size as a target of its
        // own, from the first result and from a short-channel start, and keep the set with the smallest measured error.
        let wr = (0.2 * npts as f64 / sizes.len() as f64).sqrt();
        let resid_on = |x: &[f64]| -> Vec<f64> {
            let m = m3_decode(x);
            let mut r = Vec::new();
            for (k, s) in sizes.iter().enumerate() {
                let p = m3_params_at(&m, &set, s.w, s.l, cap_extra.get(k).map(|v| v.as_slice()).unwrap_or(&[]), series_scaled);
                let want = fits[k][0].pts.last().map_or(0.0, |q| q.1);
                match engine_mos_curves(&p, &fits[k], false) {
                    Ok(e) => {
                        r.extend(mos_residual(&e, &fits[k]));
                        let on = e[0].last().copied().unwrap_or(0.0);
                        r.push(if on > 0.0 && want > 0.0 { wr * (want / on).ln().clamp(-3.0, 3.0) } else { 3.0 * wr });
                    }
                    Err(_) => r.extend(std::iter::repeat_n(3.0, fits[k].iter().map(|c| c.pts.len()).sum::<usize>() + 1)),
                }
            }
            r
        };
        let m = m3_decode(&x);
        let again = [
            M3 { theta: m.theta.max(0.1), rd: m.rd.min(rd0), rs: m.rs.min(rs0), ..m },
            M3 { vto: vto0, kp: kp0 * 2.0, theta: 0.3, nsub: 1e17, kappa: 0.1, vmax: 1e5, rd: 0.2 * rd0, rs: 0.2 * rs0 },
        ];
        for s in again {
            let x0: Vec<f64> = m3_encode(&s).iter().zip(lo.iter().zip(hi.iter())).map(|(v, (a, b))| v.clamp(*a, *b)).collect();
            let (x, cost) = lm(&x0, &lo, &hi, &resid_on, 36);
            if !cost.is_finite() {
                continue;
            }
            if let Ok(g) = judge(&x) {
                if got.as_ref().map_or(true, |b| g.2 < b.2) {
                    got = Ok(g);
                }
            }
        }
    }
    let (r, per, worst_ratio) = got?;
    let worst_pt = per.iter().fold(0.0_f64, |m, e| m.max(e.worst));
    Ok((r, set, per, worst_ratio, worst_pt))
}

/// Fit the engine VDMOS to the measured MOS curves: Levenberg-Marquardt in log parameter space, the engine's own
/// part evaluated at every step, two starts from the measured threshold, gain and on-resistance.
fn fit_vdmos_target(meas: &MosSize) -> Option<(Vd, BTreeMap<String, f64>, SizeErr)> {
    let transfer = meas.curves.first()?;
    let (vto0, kp0, rds) = mos_start(transfer)?;
    let fit_curves: Vec<Curve> = meas.curves.iter().map(|c| subsample(c, if c.transfer { 41 } else { 25 })).collect();
    let vto0 = vto0.clamp(-5.0, 12.0);
    let kp0 = kp0.clamp(1e-8, 1e2).max(1e-8);
    let rd0 = (0.05 * rds).clamp(1e-5, 1e4);
    let rs0 = (0.05 * rds).clamp(1e-5, 1e4);
    let npts: usize = fit_curves.iter().map(|c| c.pts.len()).sum();
    let bv = meas.bv.filter(|b| *b > 1.0 && b.is_finite());
    let (lo, hi) = vd_bounds();
    let starts: Vec<Vec<f64>> = vec![
        vd_encode(&Vd { vto: vto0, kp: kp0 / 0.5, mtriode: 0.5, theta: 0.05, lambda: 0.02, rd: rd0, rs: rs0, bv }),
        vd_encode(&Vd { vto: vto0 - 0.2, kp: kp0, mtriode: 1.0, theta: 0.1, lambda: 0.01, rd: rd0 * 2.0, rs: rs0 * 2.0, bv }),
    ];
    let resid = |x: &[f64]| -> Vec<f64> {
        let v = vd_decode(x, bv);
        let params = vd_params(&v);
        match engine_mos_curves(&params, &fit_curves, true) {
            Ok(e) => mos_residual(&e, &fit_curves),
            Err(_) => vec![3.0; npts],
        }
    };
    let mut best: Option<(Vec<f64>, f64)> = None;
    for s in starts {
        let x0: Vec<f64> = s.iter().zip(lo.iter().zip(hi.iter())).map(|(v, (a, b))| v.clamp(*a, *b)).collect();
        let (x, cost) = lm(&x0, &lo, &hi, &resid, 45);
        if cost.is_finite() && best.as_ref().is_none_or(|b| cost < b.1) {
            best = Some((x, cost));
        }
    }
    let (x, _) = best?;
    let v = vd_decode(&x, bv);
    let rp = Vd { vto: sig(v.vto), kp: sig(v.kp), mtriode: sig(v.mtriode), theta: sig(v.theta), lambda: sig(v.lambda), rd: sig(v.rd), rs: sig(v.rs), bv: v.bv };
    let rparams = vd_params(&rp);
    let mut e = mos_error(&rparams, meas, true).ok()?;
    e.l = meas.l;
    e.w = meas.w;
    Some((rp, rparams, e))
}

/// `cgdmin`, `cgdmax` of the VDMOS gate-drain capacitance from `Crss` measured at a low bias (0.1 V) and at the
/// high bias, with `a` fixed at 0.5 (the VDMOS `DevCapVDMOS` curve: `Cgd = cgdmax - s (1 + atan(a Vgd))` for Vgd < 0).
fn vdmos_cgd(crss_hi: f64, crss_lo: f64, vds_hi: f64) -> (f64, f64) {
    let (a, vlo) = (0.5, 0.1);
    let d = (a * vds_hi).atan() - (a * vlo).atan();
    let s = if d > 1e-3 { ((crss_lo - crss_hi) / d).clamp(0.0, 4.0 * crss_hi.max(crss_lo).max(1e-13)) } else { 0.0 };
    let cgdmax = crss_lo + s * (1.0 + (a * vlo).atan());
    let cgdmin = cgdmax - s * (1.0 + std::f64::consts::PI / 2.0);
    (cgdmin.clamp(1e-13, 1e-7), cgdmax.clamp(1e-13, 1e-7))
}

/// Body-diode saturation current from the measured forward drop (`N` = 1, `VT` at 300.15 K).
fn diode_is(vf: Option<(f64, f64)>) -> Option<f64> {
    let (v, cur) = vf?;
    let is = cur * (-v / 0.025864186).exp();
    is.is_finite().then(|| is.clamp(1e-18, 1e-6))
}

/// Add the measured capacitances and body diode to a VDMOS record (not part of the bench limits; the sentence says so).
fn add_vdmos_extras(record: &mut BTreeMap<String, f64>, meas: &MosSize) {
    let cgs = (meas.ciss - meas.crss).max(0.0);
    let cgd = meas.crss.max(0.0);
    let is_d = diode_is(meas.vf);
    if cgs > 0.0 {
        record.insert("cgs".into(), sig(cgs));
    }
    let (cmin, cmax) = vdmos_cgd(meas.crss, meas.crss_low, meas.vds_cap);
    let (cmin, cmax) = if meas.crss_low > 0.0 { (cmin, cmax) } else { (cgd.max(1e-13), (2.0 * cgd).max(1e-13).min(1e-7)) };
    record.insert("cgdmin".into(), sig(cmin));
    record.insert("cgdmax".into(), sig(cmax));
    record.insert("a".into(), 0.5);
    let cdb = (meas.coss - meas.crss).max(0.0);
    if cdb > 0.0 {
        record.insert("cjo".into(), sig(junction_at_0(cdb, meas.vds_cap)));
        record.insert("vj".into(), JUNCTION_PB);
        record.insert("m".into(), JUNCTION_MJ);
    }
    record.insert("is".into(), sig(is_d.unwrap_or(1e-14)));
    record.insert("n".into(), 1.0);
    record.insert("tt".into(), 0.0);
    record.insert("rb".into(), 0.0);
}

/// The fitted parameters in words for `how`: the keys present in `record` that `order` names, in that order.
fn record_sentence(record: &BTreeMap<String, f64>, order: &[&str]) -> String {
    let mut parts = Vec::new();
    for k in order {
        let Some(v) = record.get(*k) else { continue };
        let name = k.to_ascii_uppercase();
        let unit = match *k {
            "vto" => "V",
            "kp" => "A/V²",
            "theta" => "1/V",
            "nsub" => "cm⁻³",
            "kappa" | "mtriode" | "lambda" => "",
            "vmax" => "m/s",
            "rd" | "rs" => "Ω",
            "rdw" | "rsw" => "Ω m",
            _ => "",
        };
        let txt = match *k {
            "nsub" | "vmax" => format!("{name} {}", si(*v)),
            _ => format!("{name} {}{}", si(*v), if unit.is_empty() { String::new() } else { format!(" {unit}") }),
        };
        parts.push(txt);
    }
    parts.join(", ")
}

// ------------------------------------------------------------------------------------------------------ user text

/// Length in words for the short user text (`W 228.7 mm`, `L 3 um`).
fn len_unit(x: f64) -> String {
    let a = x.abs();
    if a >= 1.0 {
        format!("{} m", si(x))
    } else if a >= 1e-2 {
        format!("{} mm", si(x * 1e3))
    } else if a >= 1e-6 {
        format!("{} um", si(x * 1e6))
    } else {
        format!("{} nm", si(x * 1e9))
    }
}

fn ohm_unit(x: f64) -> String {
    if x.abs() >= 1e3 {
        format!("{} kOhm", si(x / 1e3))
    } else {
        format!("{} Ohm", si(x))
    }
}

fn amp_unit(x: f64) -> String {
    let a = x.abs();
    if a < 1e-3 {
        format!("{} uA", si(x * 1e6))
    } else if a < 1.0 {
        format!("{} mA", si(x * 1e3))
    } else {
        format!("{} A", si(x))
    }
}

// ------------------------------------------------------------------------------------------------------ plausibility gate

/// The plausibility gate for a discrete transistor: the vendor `Rds(on)` and its on-current (`Ion`). A vendor
/// `Rds(on)` above 100 Ohm or an on-current below 10 mA is a flag; for a part that is not a small-signal type it is a
/// FIX (the report lists every flagged part and its class). `small_signal_evidence` reads the evidence the vendor text
/// gives (a CD4007 CMOS array note, a small-signal part, or a model-check test circuit); it does not hide the figure.
fn gate_flags(rds_on: Option<f64>, ion: f64) -> Vec<String> {
    let mut f = Vec::new();
    if let Some(r) = rds_on {
        if r > 100.0 {
            f.push(format!("Rds(on) {} Ohm > 100 Ohm", si(r)));
        }
    }
    if ion < 0.010 {
        f.push(format!("on-current {} A < 10 mA", si(ion)));
    }
    f
}

/// Evidence from the vendor text that a flagged part is a small-signal type (or a model test circuit, not a part).
fn small_signal_evidence(text: &str) -> Option<&'static str> {
    let low = text.to_ascii_lowercase();
    if low.contains("cd4007") {
        return Some("CD4007 CMOS transistor array");
    }
    if low.contains("small signal") || low.contains("small-signal") {
        return Some("small-signal part");
    }
    if low.contains("general purpose check") || low.contains("test circuit") || low.contains("test card") {
        return Some("model test instance");
    }
    None
}

fn gate_json(rds_on: Option<f64>, ion: f64, vth: Option<f64>, flags: &[String], small_signal: Option<&str>) -> Value {
    let mut m = Map::new();
    if let Some(r) = rds_on {
        m.insert("rds_on".into(), json!(sig(r)));
    }
    m.insert("ion".into(), json!(sig(ion)));
    if let Some(v) = vth {
        m.insert("vth".into(), json!(sig(v)));
    }
    m.insert("flags".into(), json!(flags));
    if let Some(s) = small_signal {
        m.insert("small_signal".into(), json!(s));
    }
    // a flagged part that is not a small-signal type (and not a model test circuit) is a FIX
    m.insert("fix".into(), json!(!flags.is_empty() && small_signal.is_none()));
    Value::Object(m)
}

/// The bench error of one size as a JSON object of the model-params record.
fn size_json(e: &SizeErr, meas: Option<&MosSize>) -> Value {
    let mut m = Map::new();
    m.insert("l".into(), json!(sig(e.l)));
    m.insert("w".into(), json!(sig(e.w)));
    m.insert("rms".into(), json!(sig(e.rms)));
    m.insert("rds_err".into(), json!(sig(e.rds_err)));
    m.insert("rds_model".into(), json!(sig(e.rds_model)));
    m.insert("rds_vendor".into(), json!(sig(e.rds_vendor)));
    m.insert("vth_model".into(), json!(sig(e.vth_model)));
    m.insert("ion_model".into(), json!(sig(e.ion_model)));
    if let Some(s) = meas {
        m.insert("vth_vendor".into(), json!(sig(s.vth)));
        m.insert("ion_vendor".into(), json!(sig(s.ion)));
        m.insert("ciss".into(), json!(sig(s.ciss)));
        m.insert("crss".into(), json!(sig(s.crss)));
        m.insert("coss".into(), json!(sig(s.coss)));
        m.insert("vgs_on".into(), json!(sig(s.vgs_on)));
    }
    Value::Object(m)
}

/// The record sentence shared by every MOS fit: the fitted parameters, geometry, bench errors and verdict.
fn mos_detail(target: &str, mtype: &str, card_is_vdmos: bool, record: &BTreeMap<String, f64>, geom: Option<&Geom>, set: Option<&L3Set>, per: &[SizeErr], meas: &[MosSize], benches: &[String], verdict: &str, extra_notes: &str) -> String {
    let mut s = format!("{target} fitted to the vendor {} card ({mtype}): {}", if card_is_vdmos { "VDMOS" } else { "MOS" }, record_sentence(record, &["vto", "kp", "theta", "nsub", "kappa", "vmax", "rdw", "rsw", "rd", "rs", "mtriode", "lambda"]));
    if let (Some(g), Some(set)) = (geom, set) {
        s.push_str(&format!("; geometry {}", g.describe()));
        s.push_str(&format!(", w {} m, l {} m", si(set.w), si(set.l)));
        if !set.extra.is_empty() {
            let ex: Vec<String> = set.extra.iter().map(|(k, v)| format!("{k}={}", si(*v))).collect();
            s.push_str(&format!(", {}", ex.join(", ")));
        }
        if per.len() > 1 {
            s.push_str("; RD/RS scale with 1/W (stored as RDW/RSW = ohms x reference W)");
        }
    }
    s.push_str(". Bench: ");
    s.push_str(&benches.join("; "));
    s.push_str(". ");
    let mut parts = Vec::new();
    for (i, e) in per.iter().enumerate() {
        let size = if per.len() == 1 && set.is_none() { String::new() } else { format!("L={} W={}: ", si(e.l), si(e.w)) };
        parts.push(format!("{size}drain-current RMS {:.1} % (limit {:.0} %), Rds(on) {:.1} % (limit {:.0} %; model {} vs vendor {} at |Vgs| {} V)", e.rms * 100.0, MAX_MOS_RMS * 100.0, e.rds_err * 100.0, MAX_RDS_ERR * 100.0, si(e.rds_model), si(e.rds_vendor), meas.get(i).map(|m| si(m.vgs_on)).unwrap_or_default()));
    }
    s.push_str(&parts.join("; "));
    if per.len() > 1 {
        let wi = per.iter().enumerate().max_by(|a, b| a.1.rms.max(a.1.rds_err).partial_cmp(&b.1.rms.max(b.1.rds_err)).unwrap_or(std::cmp::Ordering::Equal)).map(|(i, _)| i).unwrap_or(0);
        s.push_str(&format!("; worst size L={} W={}", si(per[wi].l), si(per[wi].w)));
    }
    s.push_str(&format!("; {verdict}{extra_notes}"));
    s
}

// ------------------------------------------------------------------------------------------------------ MOS records

/// A single-size MOS fit result kept for the record: the chosen target, the rounded record, and the errors.
struct MosOut {
    record: BTreeMap<String, f64>,
    target_vdmos: bool,
    err: SizeErr,
    geom: Option<Geom>,
    set: Option<L3Set>,
    /// the vendor size `(w, l)` when the fit has no level-3 set (a discrete card fitted onto the VDMOS target)
    size_geom: Option<(f64, f64)>,
    extra_notes: String,
    gate: Value,
}

/// Build the `EquivOut` of a MOS fit: the model-params record (`class: "approx"`), its headline data and the sentence.
fn mos_equiv(job: &EquivJob, pch: bool, out: MosOut, per: &[SizeErr], meas: &[MosSize], benches: &[String], card_is_vdmos: bool, mtype: &str, why: &mut Option<String>) -> EquivOut {
    let ratio = per.iter().fold(0.0_f64, |m, e| m.max((e.rms / MAX_MOS_RMS).max(e.rds_err / MAX_RDS_ERR)));
    let within = ratio <= 1.0;
    if !within {
        *why = Some(format!("accurate-over-limit: {} off the bench limits: worst size L={} W={} (drain-current RMS {:.0} % of {:.0} %, Rds(on) {:.0} % of {:.0} %)", out.target_vdmos.then_some("VDMOS").unwrap_or("level 3"), si(per[per.len() - 1].l), si(per[per.len() - 1].w), per.iter().map(|e| e.rms).fold(0.0, f64::max) * 100.0, MAX_MOS_RMS * 100.0, per.iter().map(|e| e.rds_err).fold(0.0, f64::max) * 100.0, MAX_RDS_ERR * 100.0));
    }
    let verdict = if within { "within the bench limits" } else { "over the bench limits" };
    let mut notes = out.extra_notes.clone();
    notes.push_str("; Ciss/Crss/Coss at 1 MHz at one bias per size (not in the error limit)");
    if !card_is_vdmos && !out.target_vdmos {
        notes.push_str("; breakdown not modelled in MOS level 3");
    }
    let detail = mos_detail(if out.target_vdmos { "VDMOS" } else { "MOS level 3" }, mtype, card_is_vdmos, &out.record, out.geom.as_ref(), out.set.as_ref(), per, meas, benches, verdict, &notes);
    // the short text the live view shows: source, key figures, assumed, not modelled; at most 240 characters. The long
    // version (parameters, geometry, per-size errors, limits) goes to the record's `detail`.
    let m0 = &meas[0];
    let limits = if within { "" } else { ", over the fit limits" };
    let mut text = if per.len() > 1 {
        let (l, w) = out.set.as_ref().map(|s| (s.l, s.w)).unwrap_or((0.0, 0.0));
        HowText::new(format!("Fitted to the vendor model card at L {}, W {} over six sizes{}", len_unit(l), len_unit(w), limits))
    } else if let Some(s) = out.set.as_ref() {
        HowText::new(format!("Fitted to the vendor model card at W {}, L {}{}", len_unit(s.w), len_unit(s.l), limits))
    } else if let Some((w, l)) = out.size_geom {
        HowText::new(format!("Fitted to the vendor model card at W {}, L {}{}", len_unit(w), len_unit(l), limits))
    } else {
        HowText::new(format!("Fitted to the vendor model card{}", limits))
    };
    text.figure(format!("threshold {} V", si(m0.vth)));
    text.figure(format!("on-resistance {}", ohm_unit(m0.rds_vendor)));
    text.figure(format!("on-current {}", amp_unit(m0.ion)));
    text.assumed("27 C");
    if out.target_vdmos || card_is_vdmos {
        text.not_modelled("self-heating");
    } else {
        text.not_modelled("breakdown");
        text.not_modelled("body diode");
        text.not_modelled("body effect");
        if out.set.as_ref().is_some_and(|s| s.cgso == 0.0 && s.cgdo == 0.0) {
            text.not_modelled("gate capacitance");
        }
    }
    let how = text.how();
    let long = detail.clone();
    // the model-params record: the live view applies these values to a placed `.model` part
    let mut rec = Map::new();
    rec.insert("type".into(), json!(if pch { "pmos" } else { "nmos" }));
    if out.target_vdmos {
        rec.insert("variant".into(), json!("vdmos"));
    }
    rec.insert("class".into(), json!("approx"));
    rec.insert("params".into(), json!(out.record));
    rec.insert("note".into(), json!(how));
    rec.insert("detail".into(), json!(long));
    let worst_rms = per.iter().map(|e| e.rms).fold(0.0, f64::max);
    let worst_rds = per.iter().map(|e| e.rds_err).fold(0.0, f64::max);
    rec.insert("fit_err".into(), json!({ "rms": sig(worst_rms), "rds": sig(worst_rds), "worst": sig(ratio) }));
    rec.insert("limit".into(), json!(1.0));
    rec.insert("over_limit".into(), json!(!within));
    rec.insert("sizes".into(), Value::Array(per.iter().enumerate().map(|(i, e)| { let mut v = size_json(e, meas.get(i)); if let Some(o) = v.as_object_mut() { o.insert("worst_point".into(), json!(sig(e.worst))); } v }).collect()));
    rec.insert("headline".into(), json!({
        "rds_on_model": sig(per[0].rds_model),
        "rds_on_vendor": sig(per[0].rds_vendor),
        "ion_model": sig(per[0].ion_model),
        "ion_vendor": sig(m0.ion),
        "vth_model": sig(per[0].vth_model),
        "vth_vendor": sig(m0.vth),
        "vgs_on": sig(m0.vgs_on),
        "l": sig(per[0].l),
        "w": sig(per[0].w),
    }));
    rec.insert("gate".into(), out.gate);
    let max = per.iter().map(|e| e.worst).fold(0.0, f64::max);
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "accurate".into(),
        equiv: None,
        params: Some(Value::Object(rec)),
        err: sig(ratio),
        max: sig(max),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: !within,
        class: Some("approx".into()),
        how,
        detail: long,
        ..Default::default()
    }
}

/// A VDMOS card (`fit_vdmos`): no size; measured on the power bench and fitted onto the engine VDMOS.
fn fit_vdmos(job: &EquivJob, card: &Card, geom: &Geom, rig: &mut PinRig, model: &str, pch: bool, small: Option<&str>, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let deck = augment_deck(&job.path, rig.deck);
    let mut cr = card_rig(&deck, rig.mode, model.to_string(), DeviceLine::Mos3, String::new(), rig.timeout);
    let meas = match measure_mos_size(&mut cr, card, geom, pch, true) {
        Ok(m) => m,
        Err(f) => {
            rig.dead |= cr.dead;
            if f.fatal || cr.dead {
                return Err(f);
            }
            *why = Some(format!("mos-measure: {}", f.message.chars().take(180).collect::<String>()));
            return Ok(None);
        }
    };
    rig.dead |= cr.dead;
    let Some((vp, _rparams, mut e)) = fit_vdmos_target(&meas) else {
        *why = Some("accurate-no-fit: no VDMOS fit could be started from the measured curves".into());
        return Ok(None);
    };
    e.l = meas.l;
    e.w = meas.w;
    let mut record = BTreeMap::new();
    record.insert("vto".into(), sig(vp.vto));
    record.insert("kp".into(), sig(vp.kp));
    record.insert("mtriode".into(), sig(vp.mtriode));
    record.insert("theta".into(), sig(vp.theta));
    record.insert("lambda".into(), sig(vp.lambda));
    if vp.rd > 1e-5 {
        record.insert("rd".into(), sig(vp.rd));
    }
    if vp.rs > 1e-5 {
        record.insert("rs".into(), sig(vp.rs));
    }
    record.insert("subshift".into(), 0.0);
    record.insert("ksubthres".into(), 0.1);
    if let Some(b) = vp.bv {
        record.insert("bv".into(), sig(b));
        record.insert("ibv".into(), 1e-3);
        record.insert("nbv".into(), 1.0);
    }
    add_vdmos_extras(&mut record, &meas);
    if pch {
        if let Some(v) = record.get_mut("vto") {
            *v = sig(-*v);
        }
    }
    let flags = gate_flags(Some(meas.rds_vendor), meas.ion);
    let gate = gate_json(Some(meas.rds_vendor), meas.ion, Some(meas.vth), &flags, small);
    let out = MosOut { record, target_vdmos: true, err: e, geom: None, set: None, size_geom: None, extra_notes: String::new(), gate };
    let benches = vec![meas.bench.clone()];
    let per = vec![out.err.clone()];
    Ok(Some(mos_equiv(job, pch, out, &per, &[meas], &benches, true, &card.mtype, why)))
}

/// A MOS card with no VDMOS body: measure at the size(s) and fit level 3 (and, for a discrete card whose level-3 fit
/// misses, the VDMOS target too).
fn fit_mos(job: &EquivJob, card: &Card, geom: &Geom, rig: &mut PinRig, raw: &RawFile, raw_params: &[Param], model: &str, pch: bool, small: Option<&str>, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let level = card.level();
    // 1. the size: a `.subckt` / `M` line of the vendor file, the card's own `W`/`L`, or the header text
    let card_size = || -> Option<Size> {
        let w = param_keys(raw_params, &["w"], &card.env).or_else(|| card.param("w"));
        let l = param_keys(raw_params, &["l"], &card.env).or_else(|| card.param("l"));
        let (w, l) = (w?, l?);
        if !(w > 0.0 && l > 0.0) {
            return None;
        }
        let mut extra = Vec::new();
        for k in ["ad", "as", "pd", "ps", "m", "nrd", "nrs"] {
            if let Some(v) = param_keys(raw_params, &[k], &card.env).or_else(|| card.param(k)) {
                extra.push((k.to_string(), v));
            }
        }
        Some(Size { w, l, extra, source: "card".into() })
    };
    let instance = raw.instance_size(&card.name, job.line);
    let header = raw.header_size(job.line);
    let size = instance.or_else(card_size).or_else(|| header);
    // a geometry range is evidence of a process card only when it was found in the card or the vendor text; the
    // fallback (`default`) is no evidence, so a level 1..3 part number with no size anywhere stays not live
    let has_geom_range = geom.has_range();
    let process = size.is_none() && (has_geom_range || level.map(|l| l > 3.5).unwrap_or(false));
    if size.is_none() && !process {
        // a discrete MOS card with no size anywhere (and no geometry range): never a default size
        *why = Some("the card needs W and L".into());
        return Ok(None);
    }
    let deck = augment_deck(&job.path, rig.deck);
    if process {
        // 2a. process card: six sizes, one level-3 set, real geometry, RD/RS scale with 1/W
        let sizes = geom.sizes();
        let mut meas: Vec<MosSize> = Vec::new();
        let mut extras: Vec<Vec<(String, f64)>> = Vec::new();
        let mut benches: Vec<String> = Vec::new();
        for (k, (w, l)) in sizes.iter().enumerate() {
            let sz = format!("W={:.9e} L={:.9e}", w, l);
            let mut cr = card_rig(&deck, rig.mode, model.to_string(), DeviceLine::Mos4, sz, rig.timeout);
            match measure_mos_size(&mut cr, card, geom, pch, false) {
                Ok(mut m) => {
                    m.w = *w;
                    m.l = *l;
                    meas.push(m);
                    extras.push(vec![]);
                }
                Err(f) => {
                    rig.dead |= cr.dead;
                    if k == 0 {
                        rig.dead |= cr.dead;
                        if f.fatal || cr.dead {
                            return Err(f);
                        }
                        *why = Some(format!("mos-measure: {}", f.message.chars().take(180).collect::<String>()));
                        return Ok(None);
                    }
                    // one geometry failed to run: the set cannot hold over the range
                    *why = Some(format!("accurate-no-fit: the vendor card did not measure at L={} W={}: {}", si(*l), si(*w), f.message.chars().take(120).collect::<String>()));
                    return Ok(None);
                }
            }
        }
        rig.dead |= false;
        benches.push(meas[0].bench.clone());
        let (r, set, per, _, _) = match fit_l3(&meas, geom, &extras, true, None) {
            Ok(f) => f,
            Err(m) => {
                *why = Some(format!("accurate-no-fit: no level-3 set over the measured sizes: {m}"));
                return Ok(None);
            }
        };
        let mut record = BTreeMap::new();
        record.insert("level".into(), 3.0);
        record.insert("vto".into(), if pch { sig(-r.vto) } else { r.vto });
        record.insert("kp".into(), r.kp);
        record.insert("theta".into(), r.theta);
        record.insert("nsub".into(), r.nsub);
        record.insert("kappa".into(), r.kappa);
        if r.vmax > 1.0 {
            record.insert("vmax".into(), r.vmax);
        }
        // the series resistances of a process card are stored per width (ohm x metre) at the reference width: the live
        // engine computes RD = rdw / W at the width the part runs at, so a W changed after placement follows 1/W; an
        // explicit rd/rs on the part wins. A discrete card (one size) keeps the absolute rd/rs.
        record.insert("rdw".into(), r.rd * set.w);
        record.insert("rsw".into(), r.rs * set.w);
        record.insert("phi".into(), 0.7);
        record.insert("gamma".into(), 0.0);
        record.insert("ld".into(), sig(set.ld));
        record.insert("cgso".into(), sig(set.cgso));
        record.insert("cgdo".into(), sig(set.cgdo));
        if let Some(t) = set.tox {
            record.insert("tox".into(), sig(t));
        }
        record.insert("w".into(), sig(set.w));
        record.insert("l".into(), sig(set.l));
        let out = MosOut { record, target_vdmos: false, err: per[0].clone(), geom: Some(geom.clone()), set: Some(set), size_geom: None, extra_notes: sizes_note(geom), gate: json!({ "applies": false }) };
        return Ok(Some(mos_equiv(job, pch, out, &per, &meas, &benches, false, &card.mtype, why)));
    }
    // 2b. discrete card: measure at its size and fit level 3 at that size
    let Some(size) = size else {
        *why = Some("accurate-no-size: the card has no size to measure at".into());
        return Ok(None);
    };
    let sz = size.dut();
    let mut cr = card_rig(&deck, rig.mode, model.to_string(), DeviceLine::Mos4, sz.clone(), rig.timeout);
    let mut meas = match measure_mos_size(&mut cr, card, geom, pch, false) {
        Ok(m) => m,
        Err(f) => {
            rig.dead |= cr.dead;
            if f.fatal || cr.dead {
                return Err(f);
            }
            *why = Some(format!("mos-measure: {}", f.message.chars().take(180).collect::<String>()));
            return Ok(None);
        }
    };
    rig.dead |= cr.dead;
    meas.w = size.w;
    meas.l = size.l;
    let ex: Vec<(String, f64)> = size.extra.clone();
    // level 3 at the real size; a card whose level-3 fit misses may still fit the VDMOS target (a bulk-junction
    // leakage or a power card the level-3 model lacks); the better ratio wins
    let tfit = std::time::Instant::now();
    let l3 = fit_l3(std::slice::from_ref(&meas), geom, std::slice::from_ref(&ex), false, card_start_m3(card, pch)).ok();
    if std::env::var_os("BSPICE_ACC_DEBUG").is_some() {
        eprintln!("[accurate] level-3 fit took {} ms", tfit.elapsed().as_millis());
    }
    let ratio_l3 = l3.as_ref().map(|(_, _, _per, r, _)| *r).unwrap_or(f64::INFINITY);
    let mut chosen: Option<MosOut> = None;
    let mut other: Option<MosOut> = None;
    if let Some((r, set, per, _ratio, _w)) = l3 {
        let mut record = BTreeMap::new();
        record.insert("level".into(), 3.0);
        record.insert("vto".into(), if pch { sig(-r.vto) } else { r.vto });
        record.insert("kp".into(), r.kp);
        record.insert("theta".into(), r.theta);
        record.insert("nsub".into(), r.nsub);
        record.insert("kappa".into(), r.kappa);
        if r.vmax > 1.0 {
            record.insert("vmax".into(), r.vmax);
        }
        record.insert("rd".into(), r.rd);
        record.insert("rs".into(), r.rs);
        record.insert("phi".into(), 0.7);
        record.insert("gamma".into(), 0.0);
        record.insert("ld".into(), sig(set.ld));
        record.insert("cgso".into(), sig(set.cgso));
        record.insert("cgdo".into(), sig(set.cgdo));
        if let Some(t) = set.tox {
            record.insert("tox".into(), sig(t));
        }
        for (k, v) in size.record() {
            record.insert(k, v);
        }
        // the instance parameters are not part of the level-3 model defaults unless the vendor line gave them; the
        // record carries them so the live part runs the same device
        let flags = gate_flags(Some(meas.rds_vendor), meas.ion);
        let gate = gate_json(Some(meas.rds_vendor), meas.ion, Some(meas.vth), &flags, small);
        let o = MosOut { record, target_vdmos: false, err: per[0].clone(), geom: Some(geom.clone()), set: Some(set), size_geom: None, extra_notes: format!("; size {} ({})", size.label(), size.source), gate };
        if ratio_l3 <= 1.0 {
            chosen = Some(o);
        } else {
            other = Some(o);
        }
    }
    if chosen.is_none() {
        if let Some((vp, _rp, e)) = fit_vdmos_target(&meas) {
            let mut record = BTreeMap::new();
            record.insert("vto".into(), if pch { sig(-vp.vto) } else { sig(vp.vto) });
            record.insert("kp".into(), sig(vp.kp));
            record.insert("mtriode".into(), sig(vp.mtriode));
            record.insert("theta".into(), sig(vp.theta));
            record.insert("lambda".into(), sig(vp.lambda));
            if vp.rd > 1e-5 {
                record.insert("rd".into(), sig(vp.rd));
            }
            if vp.rs > 1e-5 {
                record.insert("rs".into(), sig(vp.rs));
            }
            record.insert("subshift".into(), 0.0);
            record.insert("ksubthres".into(), 0.1);
            if let Some(b) = vp.bv {
                record.insert("bv".into(), sig(b));
                record.insert("ibv".into(), 1e-3);
                record.insert("nbv".into(), 1.0);
            }
            let mut meas2 = meas.clone();
            add_vdmos_extras(&mut record, &meas2);
            // the vendor size is kept on the record (the VDMOS device has no w/l; the sentence names the size)
            meas2.w = size.w;
            meas2.l = size.l;
            let flags = gate_flags(Some(meas.rds_vendor), meas.ion);
            let gate = gate_json(Some(meas.rds_vendor), meas.ion, Some(meas.vth), &flags, small);
            let ratio_v = (e.rms / MAX_MOS_RMS).max(e.rds_err / MAX_RDS_ERR);
            let o = MosOut { record, target_vdmos: true, err: e, geom: None, set: None, size_geom: Some((size.w, size.l)), extra_notes: format!("; size {} ({})", size.label(), size.source), gate };
            if ratio_v < ratio_l3 + 1e-12 && ratio_l3 > 1.0 {
                chosen = Some(o);
            } else {
                other = Some(o);
            }
        }
    }
    let Some(out) = chosen.or(other) else {
        *why = Some("accurate-no-fit: no level-3 or VDMOS fit could be started from the measured curves".into());
        return Ok(None);
    };
    let benches = vec![meas.bench.clone()];
    let per = vec![out.err.clone()];
    Ok(Some(mos_equiv(job, pch, out, &per, &[meas], &benches, false, &card.mtype, why)))
}

// ------------------------------------------------------------------------------------------------------ BJT

/// The three keys of the discrete BJT bench and their floors (as `ic::discrete_error`): `hfe_1m`, `vbe_1m`,
/// `ic_ib100u_5v`. The worst relative error over them must be within `MAX_MOS_RMS`, the approximate-fit limit of the
/// transistor benches; the error of each key is `|ours - vendor| / max(|vendor|, floor)`.
const BJT_KEYS: [(&str, f64); 3] = [("hfe_1m", 1.0), ("vbe_1m", 0.05), ("ic_ib100u_5v", 1e-4)];

/// The bench figures of a BJT from the normalised curves (`VBE`, `IC`, `IB` and `VCE`, `IC` all positive; NPN form).
fn bjt_keys(g: &[(f64, f64, f64)], o: &[(f64, f64)]) -> BTreeMap<&'static str, f64> {
    let mut m = BTreeMap::new();
    let vbe: Vec<f64> = g.iter().map(|q| q.0).collect();
    let ic: Vec<f64> = g.iter().map(|q| q.1).collect();
    let ib: Vec<f64> = g.iter().map(|q| q.2).collect();
    if let Some(v) = bench::y_at(&ic, &vbe, 1e-3) {
        m.insert("vbe_1m", v);
    }
    let hfe: Vec<f64> = ic.iter().zip(ib.iter()).map(|(c, b)| if b.abs() > 1e-15 { c / b } else { 0.0 }).collect();
    if let Some(v) = bench::y_at(&ic, &hfe, 1e-3) {
        m.insert("hfe_1m", v);
    }
    if let Some(v) = bench::y_at(&ic, &hfe, 1e-2) {
        m.insert("hfe_10m", v);
    }
    if let Some(v) = bench::y_at(&ic, &hfe, 1.0) {
        m.insert("hfe_1", v);
    }
    let vce: Vec<f64> = o.iter().map(|q| q.0).collect();
    let ico: Vec<f64> = o.iter().map(|q| q.1).collect();
    let i5 = bench::y_at(&vce, &ico, 5.0);
    if let Some(v) = i5 {
        m.insert("ic_ib100u_5v", v);
    }
    if let (Some(a), Some(b)) = (i5, bench::y_at(&vce, &ico, 10.0)) {
        if b > a {
            m.insert("vaf_est", a / ((b - a) / 5.0) - 5.0);
        }
    }
    m
}

/// Everything measured about one accurate-only BJT card (normalised to the NPN form: positive VBE, IC, IB).
#[derive(Clone, Debug, Default)]
struct BjtMeas {
    gummel: Vec<(f64, f64, f64)>,
    out: Vec<(f64, f64)>,
    keys: BTreeMap<&'static str, f64>,
    /// Collector current at the top of the Gummel sweep (VBE = 1.0 V, VCE = 2 V): the on-current of the bench.
    ion: f64,
}

fn measure_bjt_card(cr: &mut CardRig, pnp: bool) -> Result<BjtMeas, NgFail> {
    let s = if pnp { -1.0 } else { 1.0 };
    // Gummel sweep: VCE = 2 V, VBE 0.2..1.0 V (the discrete BJT bench)
    let gsrc = vec![format!("VCE c 0 DC {}", 2.0 * s), "VBE b 0 DC 0".to_string()];
    let gp = sweep(cr, "accurate gummel", &gsrc, "VBE", 0.2 * s, 1.0 * s, 0.005 * s)?;
    let icp = gp.get("i(vce)").ok_or_else(|| nofail("no i(vce) in the gummel sweep"))?;
    let ibp = gp.get("i(vbe)").ok_or_else(|| nofail("no i(vbe) in the gummel sweep"))?;
    let gummel: Vec<(f64, f64, f64)> = gp.x.iter().zip(icp).zip(ibp).map(|((&x, &ic), &ib)| (s * x, -s * ic, -s * ib)).collect();
    let ion = gummel.last().map(|q| q.1).unwrap_or(0.0);
    // output sweep: Ib = 100 uA, VCE 0..10 V (the discrete BJT bench)
    let mut osrc = vec!["VCE c 0 DC 0".to_string()];
    osrc.push(if pnp { "IBS b 0 DC 1e-4".to_string() } else { "IBS 0 b DC 1e-4".to_string() });
    let op = sweep(cr, "accurate out", &osrc, "VCE", 0.0, 10.0 * s, 0.05 * s)?;
    let ico = op.get("i(vce)").ok_or_else(|| nofail("no i(vce) in the output sweep"))?;
    let out: Vec<(f64, f64)> = op.x.iter().zip(ico).map(|(&x, &i)| (s * x, -s * i)).collect();
    let keys = bjt_keys(&gummel, &out);
    Ok(BjtMeas { gummel, out, keys, ion })
}

/// Gummel-Poon parameters of the fit (normalised NPN form; a PNP card uses the same positive values with type `pnp`).
#[derive(Clone, Copy, Debug)]
struct Bj {
    is: f64,
    bf: f64,
    nf: f64,
    vaf: f64,
    ise: f64,
    ne: f64,
    ikf: f64,
    rb: f64,
    re: f64,
    rc: f64,
}

fn bj_bounds() -> (Vec<f64>, Vec<f64>) {
    let lo = vec![(1e-23f64).ln(), (0.1f64).ln(), (0.7f64).ln(), (0.5f64).ln(), (1e-25f64).ln(), (0.8f64).ln(), (1e-4f64).ln(), (1e-4f64).ln(), (1e-5f64).ln(), (1e-4f64).ln()];
    let hi = vec![(1e-8f64).ln(), (1e6f64).ln(), (2.5f64).ln(), (1e5f64).ln(), (1e-3f64).ln(), (4.0f64).ln(), (1e4f64).ln(), (1e5f64).ln(), (1e4f64).ln(), (1e5f64).ln()];
    (lo, hi)
}

fn bj_decode(x: &[f64]) -> Bj {
    Bj { is: x[0].exp(), bf: x[1].exp(), nf: x[2].exp(), vaf: x[3].exp(), ise: x[4].exp(), ne: x[5].exp(), ikf: x[6].exp(), rb: x[7].exp(), re: x[8].exp(), rc: x[9].exp() }
}

fn bj_encode(b: &Bj) -> Vec<f64> {
    vec![b.is.max(1e-30).ln(), b.bf.max(1e-6).ln(), b.nf.max(1e-3).ln(), b.vaf.max(1e-3).ln(), b.ise.max(1e-30).ln(), b.ne.max(1e-3).ln(), b.ikf.max(1e-9).ln(), b.rb.max(1e-9).ln(), b.re.max(1e-9).ln(), b.rc.max(1e-9).ln()]
}

fn bj_params(b: &Bj) -> BTreeMap<String, f64> {
    let mut p = BTreeMap::new();
    p.insert("is".into(), b.is);
    p.insert("bf".into(), b.bf);
    p.insert("nf".into(), b.nf);
    p.insert("vaf".into(), b.vaf);
    p.insert("ise".into(), b.ise);
    p.insert("ne".into(), b.ne);
    p.insert("ikf".into(), b.ikf);
    p.insert("rb".into(), b.rb);
    p.insert("re".into(), b.re);
    p.insert("rc".into(), b.rc);
    p
}

/// The engine's NPN curves on the same two benches, on a grid `(first, last, count)`:
/// `(gummel (VBE, IC, IB), out (VCE, IC))`, all positive.
fn engine_bjt_curves(params: &BTreeMap<String, f64>, g: (f64, f64, usize), o: (f64, f64, usize)) -> Option<(Vec<(f64, f64, f64)>, Vec<(f64, f64)>)> {
    let gstep = (g.1 - g.0) / (g.2.max(2) - 1) as f64;
    let gb = Bench {
        name: "accurate gummel".into(),
        els: vec![
            El::V { name: "VCE".into(), p: "c".into(), n: "0".into(), src: Src::Dc(2.0) },
            El::V { name: "VBE".into(), p: "b".into(), n: "0".into(), src: Src::Dc(0.0) },
            El::Dut { nodes: vec!["c".into(), "b".into(), "0".into()] },
        ],
        ana: Ana::Dc { src: "VBE".into(), start: g.0, stop: g.1, step: gstep },
        reltol: 1e-6,
    };
    let (xs, vals) = engine_dc(&gb, "npn", None, params, &["I(VCE)", "I(VBE)"]).ok()?;
    let gummel: Vec<(f64, f64, f64)> = xs.iter().enumerate().map(|(k, &x)| (x, -vals[0][k], -vals[1][k])).collect();
    let ostep = (o.1 - o.0) / (o.2.max(2) - 1) as f64;
    let ob = Bench {
        name: "accurate out".into(),
        els: vec![
            El::V { name: "VCE".into(), p: "c".into(), n: "0".into(), src: Src::Dc(0.0) },
            El::I { name: "IBS".into(), p: "0".into(), n: "b".into(), dc: 1e-4, ac: false },
            El::Dut { nodes: vec!["c".into(), "b".into(), "0".into()] },
        ],
        ana: Ana::Dc { src: "VCE".into(), start: o.0, stop: o.1, step: ostep },
        reltol: 1e-6,
    };
    let (xs, vals) = engine_dc(&ob, "npn", None, params, &["I(VCE)"]).ok()?;
    let out: Vec<(f64, f64)> = xs.iter().enumerate().map(|(k, &x)| (x, -vals[0][k])).collect();
    Some((gummel, out))
}

/// Index grid of at most `target` points of `n`, endpoints kept.
fn thin_indices(n: usize, target: usize) -> Vec<usize> {
    if n <= target || target < 2 {
        return (0..n).collect();
    }
    let stride = (n - 1).div_ceil(target - 1);
    let mut v: Vec<usize> = (0..n).step_by(stride).collect();
    if v.last() != Some(&(n - 1)) {
        v.push(n - 1);
    }
    v
}

/// The residual of the BJT fit: log of the Gummel IC and IB and the output IC over the benches, plus the three bench
/// figures weighted towards zero.
fn bjt_residual(eg: &[(f64, f64, f64)], eo: &[(f64, f64)], vg: &[(f64, f64, f64)], vo: &[(f64, f64)], vkeys: &BTreeMap<&'static str, f64>) -> Vec<f64> {
    let mut r = Vec::new();
    let n = vg.len().max(eg.len());
    for i in 0..n {
        match (vg.get(i), eg.get(i)) {
            (Some(&(_, icv, ibv)), Some(&(_, ice, ibe))) => {
                if icv > 1e-9 {
                    r.push(if ice > 0.0 { (ice / icv).ln() } else { 6.0 });
                }
                if ibv > 1e-9 {
                    r.push(0.6 * if ibe > 0.0 { (ibe / ibv).ln() } else { 6.0 });
                }
            }
            _ => r.push(6.0),
        }
    }
    let n = vo.len().max(eo.len());
    for i in 0..n {
        match (vo.get(i), eo.get(i)) {
            (Some(&(vce, icv)), Some(&(_, ice))) => {
                if vce >= 0.5 && icv > 1e-6 {
                    r.push(if ice > 0.0 { (ice / icv).ln() } else { 6.0 });
                }
            }
            _ => r.push(6.0),
        }
    }
    let ek = bjt_keys(eg, eo);
    for (k, floor) in BJT_KEYS {
        match (ek.get(k), vkeys.get(k)) {
            (Some(&e), Some(&v)) => r.push(3.0 * (e - v) / v.abs().max(floor)),
            _ => r.push(6.0),
        }
    }
    r
}

fn fit_bjt(job: &EquivJob, card: &Card, rig: &mut PinRig, model: &str, pnp: bool, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let mut cr = CardRig { deck: rig.deck, mode: rig.mode, model: model.to_string(), device: DeviceLine::Bjt, size: String::new(), timeout: rig.timeout, dead: false };
    let meas = match measure_bjt_card(&mut cr, pnp) {
        Ok(m) => m,
        Err(f) => {
            rig.dead |= cr.dead;
            if f.fatal || cr.dead {
                return Err(f);
            }
            *why = Some(format!("bjt-run: {}", f.message.chars().take(160).collect::<String>()));
            return Ok(None);
        }
    };
    rig.dead |= cr.dead;
    let missing: Vec<&str> = BJT_KEYS.iter().filter(|(k, _)| !meas.keys.contains_key(k)).map(|(k, _)| *k).collect();
    if !missing.is_empty() {
        *why = Some(format!("bjt-bench: the vendor model's BJT bench does not give {} (the Gummel sweep does not reach 1 mA or the output sweep 5 V)", missing.join(", ")));
        return Ok(None);
    }
    let hfe = meas.keys["hfe_1m"];
    let vbe = meas.keys["vbe_1m"];
    let ic5 = meas.keys["ic_ib100u_5v"];
    let vaf = meas.keys.get("vaf_est").copied().filter(|v| *v > 1.0 && *v < 1e5).unwrap_or(80.0);
    let is0 = (1e-3 / (vbe / 0.025864186).exp()).clamp(1e-20, 1e-9);
    let bf0 = (hfe * 1.1).clamp(1.0, 1e5);
    let hfe10 = meas.keys.get("hfe_10m").copied().unwrap_or(hfe);
    let ikf0 = if hfe10 < hfe * 0.95 { (ic5 * hfe10 / (hfe - hfe10).max(1e-3)).clamp(1e-3, 1e3) } else { (ic5 * 5.0).clamp(0.01, 1e3) };
    let (lo, hi) = bj_bounds();
    let card_start: Option<Bj> = (|| {
        Some(Bj {
            is: card.param("is")?,
            bf: card.param("bf")?,
            nf: card.param("nf").unwrap_or(1.0),
            vaf: card.param("vaf").filter(|v| *v > 0.5).unwrap_or(100.0),
            ise: card.param("ise").unwrap_or(1e-20).max(1e-25),
            ne: card.param("ne").unwrap_or(1.5),
            ikf: card.param("ikf").filter(|v| *v > 1e-4).unwrap_or(10.0),
            rb: card.param("rb").unwrap_or(1.0).max(1e-3),
            re: card.param("re").unwrap_or(0.01).max(1e-5),
            rc: card.param("rc").unwrap_or(0.1).max(1e-4),
        })
    })();
    let gi = thin_indices(meas.gummel.len(), 41);
    let oi = thin_indices(meas.out.len(), 25);
    let fit_g: Vec<(f64, f64, f64)> = gi.iter().map(|&i| meas.gummel[i]).collect();
    let fit_o: Vec<(f64, f64)> = oi.iter().map(|&i| meas.out[i]).collect();
    let ggrid = (fit_g[0].0, fit_g[fit_g.len() - 1].0, fit_g.len());
    let ogrid = (fit_o[0].0, fit_o[fit_o.len() - 1].0, fit_o.len());
    let full_g = (meas.gummel[0].0, meas.gummel[meas.gummel.len() - 1].0, meas.gummel.len());
    let full_o = (meas.out[0].0, meas.out[meas.out.len() - 1].0, meas.out.len());
    let mut starts: Vec<Vec<f64>> = Vec::new();
    if let Some(b) = card_start {
        starts.push(bj_encode(&b));
    }
    starts.push(bj_encode(&Bj { is: is0, bf: bf0, nf: 1.0, vaf, ise: is0 * 0.01, ne: 1.5, ikf: ikf0, rb: 10.0, re: 0.05, rc: 0.5 }));
    starts.push(bj_encode(&Bj { is: is0 * 0.8, bf: bf0 * 1.3, nf: 1.05, vaf: vaf * 1.3, ise: is0 * 0.1, ne: 1.8, ikf: ikf0 * 0.2, rb: 50.0, re: 0.01, rc: 2.0 }));
    let resid = |x: &[f64]| -> Vec<f64> {
        let b = bj_decode(x);
        let params = bj_params(&b);
        match engine_bjt_curves(&params, ggrid, ogrid) {
            Some((eg, eo)) => bjt_residual(&eg, &eo, &fit_g, &fit_o, &meas.keys),
            None => vec![5.0; 200],
        }
    };
    let mut best: Option<(Vec<f64>, f64)> = None;
    for s in starts {
        let x0: Vec<f64> = s.iter().zip(lo.iter().zip(hi.iter())).map(|(v, (a, b))| v.clamp(*a, *b)).collect();
        let (x, cost) = lm(&x0, &lo, &hi, &resid, 45);
        if cost.is_finite() && best.as_ref().is_none_or(|b| cost < b.1) {
            best = Some((x, cost));
        }
    }
    let Some((x, _)) = best else {
        *why = Some("bjt-no-fit: no Gummel-Poon fit could be started from the measured curves".into());
        return Ok(None);
    };
    let b = bj_decode(&x);
    let mut record: BTreeMap<String, f64> = BTreeMap::new();
    for (k, v) in [("is", b.is), ("bf", b.bf), ("nf", b.nf), ("vaf", b.vaf), ("ise", b.ise), ("ne", b.ne), ("ikf", b.ikf), ("rb", b.rb), ("re", b.re), ("rc", b.rc)] {
        record.insert(k.into(), sig(v));
    }
    // the error of the record as stored (rounded parameters) on the engine's own benches
    let rp = bj_params(&Bj { is: record["is"], bf: record["bf"], nf: record["nf"], vaf: record["vaf"], ise: record["ise"], ne: record["ne"], ikf: record["ikf"], rb: record["rb"], re: record["re"], rc: record["rc"] });
    let Some((eg, eo)) = engine_bjt_curves(&rp, full_g, full_o) else {
        *why = Some("bjt-no-run: the fitted Gummel-Poon part does not run on the BJT benches".into());
        return Ok(None);
    };
    let ek = bjt_keys(&eg, &eo);
    let mut per_key: BTreeMap<&'static str, f64> = BTreeMap::new();
    let mut model_key: BTreeMap<&'static str, f64> = BTreeMap::new();
    for (k, floor) in BJT_KEYS {
        let e = ek.get(k).copied();
        let v = meas.keys[k];
        let err = e.map(|e| (e - v).abs() / v.abs().max(floor));
        per_key.insert(k, err.unwrap_or(f64::INFINITY));
        if let Some(x) = e {
            model_key.insert(k, x);
        }
    }
    let worst = per_key.values().cloned().fold(0.0_f64, f64::max);
    let ratio = worst / MAX_MOS_RMS;
    let within = ratio <= 1.0;
    if !within {
        *why = Some(format!("accurate-over-limit: BJT off the bench limits (worst bench relative error {:.1} % of {:.0} %)", worst * 100.0, MAX_MOS_RMS * 100.0));
    }
    let pct = |k: &str| format!("{:.1}", per_key.get(k).copied().unwrap_or(f64::NAN) * 100.0);
    let verdict = if within { "within the bench limits".to_string() } else { "over the bench limits".to_string() };
    let flags = gate_flags(None, meas.ion);
    let gate = gate_json(None, meas.ion, None, &flags, None);
    let detail = format!(
        "Gummel-Poon BJT fitted to the vendor {} card: IS {} A, BF {}, NF {}, VAF {} V, ISE {} A, NE {}, IKF {} A, RB {} Ω, RE {} Ω, RC {} Ω. Bench (Gummel VBE 0.2..1.0 V at VCE 2 V; output VCE 0..10 V at Ib 100 µA): hFE at 1 mA {} % (floor 1), VBE at 1 mA {} % (floor 50 mV), IC at Ib 100 µA / Vce 5 V {} % (floor 0.1 mA); worst {:.1} % (limit {:.0} %); {}. DC only: capacitances and transit times are not measured",
        card.mtype,
        si(record["is"]),
        si(record["bf"]),
        si(record["nf"]),
        si(record["vaf"]),
        si(record["ise"]),
        si(record["ne"]),
        si(record["ikf"]),
        si(record["rb"]),
        si(record["re"]),
        si(record["rc"]),
        pct("hfe_1m"),
        pct("vbe_1m"),
        pct("ic_ib100u_5v"),
        worst * 100.0,
        MAX_MOS_RMS * 100.0,
        verdict
    );
    // the short text the live view shows: source, key figures, assumed, not modelled; the long version is `detail`
    let mut text = HowText::new(format!("Fitted to the vendor model card{}", if within { "" } else { ", over the fit limits" }));
    text.figure(format!("current gain {} at 1 mA", si(hfe)));
    text.figure(format!("VBE {} V", si(vbe)));
    text.figure(format!("collector current {} at 5 V", amp_unit(ic5)));
    text.assumed("27 C");
    text.not_modelled("breakdown");
    text.not_modelled("capacitances");
    text.not_modelled("transit times");
    let how = text.how();
    let long = detail.clone();
    let mut rec = Map::new();
    rec.insert("type".into(), json!(if pnp { "pnp" } else { "npn" }));
    rec.insert("class".into(), json!("approx"));
    rec.insert("params".into(), json!(record));
    rec.insert("note".into(), json!(how));
    rec.insert("detail".into(), json!(long));
    rec.insert("fit_err".into(), json!({ "hfe_1m": sig(per_key["hfe_1m"]), "vbe_1m": sig(per_key["vbe_1m"]), "ic_ib100u_5v": sig(per_key["ic_ib100u_5v"]), "worst": sig(ratio) }));
    rec.insert("limit".into(), json!(1.0));
    rec.insert("over_limit".into(), json!(!within));
    rec.insert("gate".into(), gate);
    rec.insert("headline".into(), json!({ "hfe_1m_model": sig(model_key.get("hfe_1m").copied().unwrap_or(0.0)), "hfe_1m_vendor": sig(hfe), "vbe_1m_model": sig(model_key.get("vbe_1m").copied().unwrap_or(0.0)), "vbe_1m_vendor": sig(vbe), "ic_ib100u_5v_model": sig(model_key.get("ic_ib100u_5v").copied().unwrap_or(0.0)), "ic_ib100u_5v_vendor": sig(ic5), "ion_vendor": sig(meas.ion) }));
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "accurate".into(),
        equiv: None,
        params: Some(Value::Object(rec)),
        err: sig(ratio),
        max: sig(worst),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: !within,
        class: Some("approx".into()),
        how,
        detail: long,
        ..Default::default()
    }))
}

// ------------------------------------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vendor_note_may_spell_a_leading_zero_as_the_letter_o() {
        let a = scan_assignments("*Note: Properties L=10u W=360u AD=18000p AS=18000p PD=820u PS=820u NRS=O.54 NRD=0.54", &["w", "l", "ad", "as", "pd", "ps", "m", "nrd", "nrs"]);
        let get = |k: &str| a.iter().find(|(x, _)| x == k).map(|(_, v)| *v);
        assert!((get("nrs").unwrap() - 0.54).abs() < 1e-12, "the letter O is a leading zero: {a:?}");
        assert!((get("nrd").unwrap() - 0.54).abs() < 1e-12, "{a:?}");
        assert!((get("w").unwrap() - 360e-6).abs() < 1e-12, "{a:?}");
    }

    #[test]
    fn model_cards_join_continuations_across_comments_and_blanks() {
        let lines: Vec<String> = [".param a=1", ".model M1 NMOS level=8", "* comment", "+ vto=1", "", "+ kp=2e-3", ".model M2 NPN(is=1e-15", "+ bf=100)", ".end"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let cards = logical_model_cards(&lines);
        assert_eq!(cards.len(), 2, "{cards:?}");
        assert!(cards[0].starts_with(".model M1 NMOS level=8") && cards[0].contains("vto=1") && cards[0].contains("kp=2e-3"), "{cards:?}");
        assert!(cards[1].contains("is=1e-15") && cards[1].contains("bf=100"), "{cards:?}");
        let env = deck_env(&lines);
        assert_eq!(env.get("a"), Some(&1.0));
    }

    #[test]
    fn vdmos_cgd_maps_the_measured_crss_curve() {
        let (cmin, cmax) = vdmos_cgd(1e-10, 1e-9, 30.0);
        assert!(cmin > 0.0 && cmin < cmax && cmax < 1e-7, "{cmin} {cmax}");
        let s = (cmax - cmin) / (1.0 + std::f64::consts::PI / 2.0);
        let y = cmax - s;
        let at = |vds: f64| s * (0.5 * vds).atan() * -1.0 + y;
        assert!((at(30.0) - 1e-10).abs() < 1e-11, "{}", at(30.0));
        assert!((at(0.1) - 1e-9).abs() < 1e-10, "{}", at(0.1));
    }

    #[test]
    fn bjt_keys_read_the_bench_figures() {
        let vt = 0.025864186;
        let mut g = Vec::new();
        for k in 0..=160 {
            let vbe = 0.2 + 0.005 * k as f64;
            let ic = 1e-14 * (vbe / vt).exp();
            g.push((vbe, ic, ic / 100.0));
        }
        let mut o = Vec::new();
        for k in 0..=200 {
            let vce = 0.05 * k as f64;
            o.push((vce, 0.01));
        }
        let k = bjt_keys(&g, &o);
        assert!((k["hfe_1m"] - 100.0).abs() < 0.5, "{k:?}");
        let vbe_exp = vt * (1e-3f64 / 1e-14).ln();
        assert!((k["vbe_1m"] - vbe_exp).abs() < 5e-3, "{k:?}");
        assert!((k["ic_ib100u_5v"] - 0.01).abs() < 1e-6, "{k:?}");
    }

    #[test]
    fn fits_are_normalised_to_the_n_channel_form() {
        let m = M3 { vto: -0.7, kp: 2.0, theta: 0.05, nsub: 3e16, kappa: 0.3, vmax: 0.0, rd: 1.0, rs: 0.1 };
        let x = m3_encode(&m);
        let d = m3_decode(&x);
        assert!((d.vto - m.vto).abs() < 1e-9 && (d.kp - m.kp).abs() < 1e-6 && (d.theta - m.theta).abs() < 1e-9, "{d:?}");
        let v = Vd { vto: 1.7, kp: 3.0, mtriode: 0.5, theta: 0.1, lambda: 0.02, rd: 1.0, rs: 0.1, bv: Some(60.0) };
        let x = vd_encode(&v);
        let d = vd_decode(&x, v.bv);
        assert!((d.vto - v.vto).abs() < 1e-9 && (d.mtriode - v.mtriode).abs() < 1e-9 && (d.lambda - v.lambda).abs() < 1e-9, "{d:?}");
    }

    #[test]
    fn a_size_is_read_from_an_instance_line_the_card_or_the_header() {
        // `W = 228740 E-6 m`, `L = 3.0 E-6 m` in the Sanyo header
        fn qty(s: &str) -> f64 {
            let low = s.to_ascii_lowercase();
            let b = low.as_bytes();
            for i in 0..b.len() {
                if b[i].is_ascii_digit() {
                    if let Some((v, _)) = quantity_at(&low, i) {
                        return v;
                    }
                }
            }
            panic!("no quantity in {s}");
        }
        assert!((qty("W = 228740 E-6 m") - 0.22874).abs() < 1e-9);
        assert!((qty("L = 3.0 E-6 m") - 3e-6).abs() < 1e-12);
        assert!((qty("W = 889.0um L = 0.5um") - 889e-6).abs() < 1e-12);
        assert!((qty("W=170u L=10u") - 170e-6).abs() < 1e-12);
        let inst = "M1 1 g 3 b 2SK3747 W=228740u L=3u AD=228740p";
        let a = scan_assignments(inst, &["w", "l", "ad", "as", "pd", "ps", "m", "nrd", "nrs"]);
        let g = |k: &str| a.iter().find(|(x, _)| x == k).map(|(_, v)| *v);
        assert!((g("w").unwrap() - 228740e-6).abs() < 1e-12 && (g("l").unwrap() - 3e-6).abs() < 1e-12 && (g("ad").unwrap() - 228740e-12).abs() < 1e-18, "{a:?}");
        let note = "*Note: Properties L=10u W=170u Ad=8500p As=8500p Pd=440u Ps=440u NRD=0.1 NRS=0.1";
        let a = scan_assignments(note, &["w", "l", "ad", "as", "pd", "ps", "m", "nrd", "nrs"]);
        let g = |k: &str| a.iter().find(|(x, _)| x == k).map(|(_, v)| *v);
        assert!((g("w").unwrap() - 170e-6).abs() < 1e-12 && (g("l").unwrap() - 10e-6).abs() < 1e-12 && (g("ad").unwrap() - 8500e-12).abs() < 1e-18 && (g("nrd").unwrap() - 0.1).abs() < 1e-12, "{a:?}");
        // `W=20.8177M L=2U` as on a Micro-Cap card: SPICE numbers (M is milli)
        assert!((crate::text::spice_num("20.8177M").unwrap() - 20.8177e-3).abs() < 1e-9);
        assert!((crate::text::spice_num("2U").unwrap() - 2e-6).abs() < 1e-12);
    }

    #[test]
    fn process_geometry_reads_lmin_from_the_header_or_the_node() {
        assert!((header_lmin("* Lmin= .35 Lmax= 20 Wmin= .6 Wmax= 20", "lmin").unwrap() - 0.35e-6).abs() < 1e-12);
        assert!((header_lmin("** Lmin=0.12 Lmax=10", "lmax").unwrap() - 10e-6).abs() < 1e-12);
        assert!((header_node("* PTM 130nm NMOS").unwrap() - 130e-9).abs() < 1e-12);
        assert!((header_node("* 0.35u CMOS process").unwrap() - 0.35e-6).abs() < 1e-12);
        assert!((header_node("* 0.18 micron process").unwrap() - 0.18e-6).abs() < 1e-12);
        assert!((header_node("* Level 4 (BSIM) SPICE model for CMOS14TB 0.5 um").unwrap() - 0.5e-6).abs() < 1e-12);
        assert!((header_node("* 90nm NMOS SPICE Parameters").unwrap() - 90e-9).abs() < 1e-12);
        assert!(header_node("* no technology here").is_none());
        // L = Lmin, 2 Lmin, min(10 Lmin, Lmax); W = 10 L and 100 L
        let g = Geom { lmin: Some(1.8e-7), lmax: Some(1.8e-7), ..Default::default() };
        let s = g.sizes();
        assert_eq!(s.len(), 6, "{s:?}");
        // L = 0.18 um (LMIN = LMAX, so 10 LMIN = 1.8 um), 0.36 um and 1.8 um; W = 10 L and 100 L
        assert!((s[0].0 - 1.8e-6).abs() < 1e-12 && (s[0].1 - 1.8e-7).abs() < 1e-12 && (s[4].0 - 1.8e-5).abs() < 1e-12 && (s[5].0 - 1.8e-4).abs() < 1e-12 && (s[5].1 - 1.8e-6).abs() < 1e-12, "{s:?}");
        let g = Geom { lmin: Some(1.197e-6), lmax: Some(20.01e-6), ..Default::default() };
        let s = g.sizes();
        assert!((s[4].1 - 11.97e-6).abs() < 1e-9 && (s[5].0 - 1.197e-3).abs() < 1e-9, "{s:?}");
        let g = Geom { lmin: Some(0.35e-6), lmax: Some(0.797e-6), ..Default::default() };
        let s = g.sizes();
        assert!((s[4].1 - 0.797e-6).abs() < 1e-12 && (s[5].0 - 79.7e-6).abs() < 1e-12, "{s:?}");
    }

    #[test]
    fn a_sweep_end_off_by_a_rounding_error_is_covered() {
        // the last point of the vendor sweep of a level-4 card: "the engine sweep does not cover x = 5.472000000000002"
        let xs = [0.0, 2.736, 5.472];
        assert_eq!(on_sweep(&xs, 5.472000000000002), 5.472);
        assert_eq!(bench::y_at(&xs, &[0.0, 1.0, 2.0], on_sweep(&xs, 5.472000000000002)), Some(2.0));
        assert_eq!(bench::y_at(&xs, &[0.0, 1.0, 2.0], on_sweep(&xs, 5.48)), None);
        assert_eq!(on_sweep(&[0.0, -2.0], -2.0000000000000004), -2.0);
    }

    #[test]
    fn a_bin_is_measured_inside_its_own_limits() {
        // nch5v.3 of a 0.35 um set: L 0.5 to 0.796 um, W 1.17 to 19.97 um. W = 100 L = 50 um lay outside, where the card's
        // PCLM is negative and ngspice stops.
        let card = |name: &str| Card {
            body: Body::Mos { pch: false, vdmos: false },
            mtype: "NMOS".into(),
            name: name.into(),
            params: crate::parse::parse_model_card(".model x nmos level=49 lmin=5e-7 lmax=7.96e-7 wmin=1.17e-6 wmax=1.997e-5 tox=1.3e-8").unwrap().3,
            env: HashMap::new(),
        };
        let raw = RawFile::load(std::path::Path::new("no such file"));
        let g = Geom::read(&raw, &card("nch5v.3"), &[], &HashMap::new(), 1);
        for (w, l) in g.sizes() {
            assert!((1.17e-6..=1.997e-5).contains(&w) && l >= 5e-7 && l <= 7.96e-7 * (1.0 + 1e-12), "W {w} L {l}");
        }
        assert_eq!(g.sizes().len(), 6);
        // a process card with one range keeps the rule of 10 L and 100 L
        let g = Geom::read(&raw, &card("nch"), &[], &HashMap::new(), 1);
        assert!((g.sizes()[1].0 / 5e-5 - 1.0).abs() < 1e-12, "{:?}", g.sizes());
    }

    #[test]
    fn a_mos_card_without_a_size_is_not_live_and_never_takes_a_default() {
        // a level-1 NMOS card with no W/L and no geometry range: a discrete part number without a size
        let body = Body::Mos { pch: false, vdmos: false };
        let card = Card { body, mtype: "NMOS".into(), name: "2SK9999".into(), params: vec![Param { key: "level".into(), value: Some("1".into()) }, Param { key: "vto".into(), value: Some("2".into()) }], env: HashMap::new() };
        let geom = Geom::default();
        let raw = RawFile { lines: vec![".model 2SK9999 NMOS (level=1 vto=2)".into()] };
        let size = raw.instance_size(&card.name, 1).or_else(|| raw.header_size(1));
        assert!(size.is_none());
        let process = size.is_none() && (geom.has_range() || card.level().map(|l| l > 3.5).unwrap_or(false));
        assert!(!process, "a level-1 card with no geometry range is a discrete part, not a process card");
        assert!(geom.lmin.is_none() && card.param("w").is_none() && card.param("l").is_none());
        // the `default` fallback (`10 x TOX` etc.) is no geometry range either; a card or header range is
        assert!(!Geom { lmin: Some(1e-7), lmin_src: "default".into(), ..Default::default() }.has_range());
        assert!(Geom { lmin: Some(1e-7), lmin_src: "card".into(), ..Default::default() }.has_range());
        assert!(Geom { lmin: Some(1e-7), lmin_src: "header node".into(), ..Default::default() }.has_range());
        // the gate itself: 2SK3747's real size is a few ohms and half an ampere; the old default size was 2.1e5 Ohm
        assert!(gate_flags(Some(10.6), 0.566).is_empty());
        assert!(!gate_flags(Some(2.11e5), 9.4e-7).is_empty());
        assert_eq!(gate_flags(None, 0.006), vec!["on-current 6.00e-3 A < 10 mA".to_string()]);
    }

    #[test]
    fn the_engine_set_scales_rd_and_rs_with_one_over_w() {
        let m = M3 { vto: 0.5, kp: 1e-3, theta: 0.05, nsub: 3e16, kappa: 0.2, vmax: 0.0, rd: 100.0, rs: 50.0 };
        let set = L3Set { w: 2e-6, l: 2e-7, tox: Some(4e-9), ld: 4e-8, cgso: 1e-10, cgdo: 1e-10, extra: vec![] };
        let a = m3_params_at(&m, &set, 2e-6, 2e-7, &[], true);
        let b = m3_params_at(&m, &set, 2e-5, 2e-7, &[], true);
        assert!((a["rd"] - 100.0).abs() < 1e-9 && (a["rs"] - 50.0).abs() < 1e-9, "{a:?}");
        assert!((b["rd"] - 10.0).abs() < 1e-9 && (b["rs"] - 5.0).abs() < 1e-9, "{b:?}");
        assert!((a["w"] - 2e-6).abs() < 1e-15 && (b["w"] - 2e-5).abs() < 1e-15);
        assert!((a["ld"] - 4e-8).abs() < 1e-18 && (a["cgso"] - 1e-10).abs() < 1e-18 && a.get("tox") == Some(&4e-9));
    }

    #[test]
    fn the_short_user_text_follows_the_rule_and_the_long_text_is_detail() {
        let mut t = HowText::new("Fitted to the vendor model card at W 229 mm, L 3 um");
        t.figure("threshold 3.73 V").figure("on-resistance 10.9 Ohm").figure("on-current 129 mA");
        t.assumed("27 C");
        t.not_modelled("breakdown").not_modelled("body diode").not_modelled("body effect");
        let how = t.how();
        assert_eq!(
            how,
            "Fitted to the vendor model card at W 229 mm, L 3 um. Threshold 3.73 V, on-resistance 10.9 Ohm, on-current 129 mA. Assumed: 27 C. Not modelled: breakdown, body diode, body effect."
        );
        assert!(how.chars().count() <= 240, "{} chars: {how}", how.chars().count());
        assert!(crate::equiv_multi::how_problems(&how).is_empty(), "{:?}: {how}", crate::equiv_multi::how_problems(&how));
        // a text over 240 characters leaves the trailing parts out; the source stays
        let mut big = HowText::new("Fitted to the vendor model card at L 0.18 um, W 1.8 um over six sizes, over the fit limits");
        for k in 0..5 {
            big.figure(format!("threshold {} V", k + 1));
        }
        big.assumed("27 C, 1 MHz capacitance").not_modelled("short-channel effects").not_modelled("breakdown").not_modelled("body diode").not_modelled("body effect").not_modelled("gate capacitance");
        let long = big.how();
        assert!(long.chars().count() <= 240, "{}", long);
        assert!(crate::equiv_multi::how_problems(&long).is_empty(), "{:?}: {long}", crate::equiv_multi::how_problems(&long));
        assert!(long.starts_with("Fitted to the vendor model card at L 0.18 um, W 1.8 um over six sizes, over the fit limits."), "{long}");
    }
}
