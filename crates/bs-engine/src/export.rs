//! ngspice netlist export for the exact device class (verification).
//!
//! Every exact-class part is written with all of its parameters explicit,
//! so ngspice defaults never differ from ours. Parts of the approximate
//! class without an ngspice form (power blocks, controllers) are written as comments; op-amps, references and logic
//! go out as behavioural sources and XSPICE digital primitives.

use crate::math::CrMath as _;
use crate::circuit::{Circuit, Part};

// the logic parts as XSPICE digital primitives
#[path = "export_logic.rs"]
mod logic;
// the comparator, the 555 timers, the power blocks reg and ldo
#[path = "export_ics.rs"]
mod ics;
// the extension parts that are plain networks (supercapacitor, feed-through capacitor, ferrite, crystal, varistor)
#[path = "export_ext.rs"]
mod ext_net;

/// SPICE node name of a net: "0" for ground, else a sanitized net name.
pub fn spice_net_name(c: &Circuit, n: usize) -> String {
    spice_net_names(c).swap_remove(n)
}

/// `spice_net_name` of every net at once (linear time; a board has thousands of nets and
/// tens of thousands of pins, so a scan per pin would be quadratic). Nets are unique by
/// construction, but names can collide after sanitizing, and ngspice node names are
/// case-insensitive ("Out" and "OUT" would silently be one node): colliding nets get `_<id>`.
pub fn spice_net_names(c: &Circuit) -> Vec<String> {
    use std::collections::HashMap;
    let clean = |raw: &str| -> String { raw.chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect() };
    let cleaned: Vec<String> = c.nets.iter().map(|n| clean(&n.name)).collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for s in cleaned.iter().skip(1) {
        *count.entry(s.to_ascii_lowercase()).or_insert(0) += 1;
    }
    (0..c.nets.len())
        .map(|n| {
            if n == 0 {
                return "0".to_string();
            }
            let mut s = cleaned[n].clone();
            if s.is_empty() || s == "0" || s.eq_ignore_ascii_case("gnd") {
                s = format!("n{n}");
            }
            if count.get(&cleaned[n].to_ascii_lowercase()).copied().unwrap_or(0) > 1 {
                s = format!("{s}_{n}");
            }
            s
        })
        .collect()
}

pub(crate) fn num(x: f64) -> String {
    if x == 0.0 {
        "0".into()
    } else {
        format!("{x:e}")
    }
}

/// Text for a `* ...` comment line: a line break in a circuit's name or a part's id would start a new card, so that
/// the circuit file could add anything to the deck.
pub fn comment_text(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// " KF=… AF=…" for a model card when the part sets its flicker-noise parameters (crate::noise), else "".
fn noise_params(p: &Part) -> String {
    let (kf, af) = crate::noise::kf_af(p);
    let mut s = String::new();
    if kf != 0.0 {
        s.push_str(&format!(" KF={}", num(kf)));
    }
    if af != 1.0 {
        s.push_str(&format!(" AF={}", num(af)));
    }
    if matches!(p.kind.as_str(), "nmos" | "pmos") {
        let [_, _, nlev, gdsnoi] = crate::noise::mos_noise_params(p);
        if nlev != 2.0 {
            s.push_str(&format!(" NLEV={}", num(nlev)));
        }
        if gdsnoi != 1.0 {
            s.push_str(&format!(" GDSNOI={}", num(gdsnoi)));
        }
    }
    s
}

/// The SPICE element name of a part: its id upper-cased with `prefix` in front unless it already starts with it.
pub fn elem(id: &str, prefix: char) -> String {
    let up = id.to_ascii_uppercase();
    let clean: String = up.chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect();
    if clean.starts_with(prefix) {
        clean
    } else {
        format!("{prefix}{clean}")
    }
}

/// Write an ngspice netlist (no analysis lines; append `.op`, `.tran`, ... and `.end`).
pub fn to_spice(c: &Circuit) -> String {
    to_spice_ac(c, None)
}

/// The names a deck's text defines, lower case (ngspice's names are case-insensitive): element cards, `.model` and
/// `.subckt` definitions; what is inside a `.subckt` is local to it.
pub fn card_names(text: &str) -> Vec<String> {
    let (mut out, mut depth) = (vec![], 0usize);
    for l in text.lines() {
        let low = l.trim().to_ascii_lowercase();
        let mut w = low.split_whitespace();
        let Some(first) = w.next() else { continue };
        if first.starts_with(['*', '+']) {
            continue;
        }
        match first {
            ".ends" => depth = depth.saturating_sub(1),
            ".subckt" | ".model" => {
                if depth == 0 {
                    out.push(format!("{first} {}", w.next().unwrap_or("")));
                }
                depth += usize::from(first == ".subckt");
            }
            _ if first.starts_with('.') || depth > 0 => {}
            _ => out.push(first.to_string()),
        }
    }
    out
}

/// The id each part of `c` goes under in the deck, in part order: its own, unless a card it would write has the name of
/// an earlier part's. Part ids may differ only by case (`R1`, `r1`), clean up to one name (`S1/R1` in a sheet and
/// `S1_R1`), or gain the same letter (`R1`, `1`), and ngspice stops at the second card with "device already exists":
/// such a part becomes `<id>_2` (`ui/src/panels/analysis/spiceNames.ts` `spiceElems` has the same rule, for its current).
pub fn spice_ids(c: &Circuit) -> Vec<String> {
    let names = spice_net_names(c);
    let mut taken = std::collections::HashSet::new();
    c.parts
        .iter()
        .map(|p| {
            let mut q = p.clone();
            for k in 2.. {
                let (mut out, mut models) = (String::new(), String::new());
                part_lines(&names, &q, &mut out, &mut models, false);
                let cards = [card_names(&out), card_names(&models)].concat();
                if !cards.iter().any(|n| taken.contains(n)) {
                    taken.extend(cards);
                    break;
                }
                q.id = format!("{}_{k}", p.id);
            }
            q.id
        })
        .collect()
}

/// The id part `id` of `c` goes under in the deck ([`spice_ids`]); `id` itself when it is not in the circuit.
pub fn spice_id(c: &Circuit, id: &str) -> String {
    match c.part_index(id) {
        Some(i) => spice_ids(c).swap_remove(i),
        None => id.to_string(),
    }
}

/// Like `to_spice`, with `AC 1` on the source `ac_source` (for `.ac`).
pub fn to_spice_ac(c: &Circuit, ac_source: Option<&str>) -> String {
    to_spice_ac_ids(c, ac_source).0
}

/// [`to_spice_ac`], with the id each part went under in the deck ([`spice_ids`]) from the same export pass: the accurate
/// run's `.save` filter needs exactly this mapping and would otherwise export the circuit a second time.
pub fn to_spice_ac_ids(c: &Circuit, ac_source: Option<&str>) -> (String, Vec<String>) {
    let mut out = String::new();
    let title = if c.file.name.is_empty() { "BetterSPICE export".to_string() } else { comment_text(&c.file.name) };
    out.push_str(&format!("* {title}\n* exported by bs-engine for ngspice\n"));
    out.push_str(loss_note(&c.parts));
    // bypassed parts are not in the netlist: an open one is left out, a shorted one is a wire (its two nets are one)
    for b in &c.bypassed {
        let how = if b.mode == crate::circuit::BYPASS_SHORT { "short: its pins are joined, no element" } else { "open: left out" };
        out.push_str(&format!("* {} bypassed ({how})\n", comment_text(&b.id)));
    }
    // the circuit temperature (sim.temp): the parts that depend on it carry it as their own `temp` (temperature.rs);
    // `.temp` sets it for everything else, vendor models included
    let ctemp = crate::temperature::circuit_temp(&c.file);
    if let Some(t) = ctemp {
        out.push_str(&format!(".temp {}\n", num(t)));
    }
    let mut models = String::new();
    let names = spice_net_names(c);
    let ids = spice_ids(c);
    for (p, id) in c.parts.iter().zip(&ids) {
        let ac = ac_source == Some(p.id.as_str());
        if *id == p.id {
            part_lines(&names, p, &mut out, &mut models, ac);
        } else {
            part_lines(&names, &Part { id: id.clone(), ..p.clone() }, &mut out, &mut models, ac);
        }
    }
    logic::open_input_ties(c, &names, &mut out);
    out.push_str(&models);
    if ctemp.is_some() {
        out = noise_gens_at_27(&out);
    }
    (out, ids)
}

/// The 1 kohm resistors of [`sp_noise_gen`] stand for a datasheet noise density, which does not follow the circuit
/// temperature: at a `.temp` other than 27 degC they keep 27 degC as their own `temp` (ngspice scales a resistor's
/// thermal noise with its temperature). Also used by `export_hier`, which applies it to the whole hierarchical deck.
pub(crate) fn noise_gens_at_27(deck: &str) -> String {
    deck.lines()
        .map(|l| {
            let mut w = l.split_whitespace();
            let gen = matches!((w.next(), w.next(), w.next(), w.next(), w.next()), (Some(e), Some(n), Some("0"), Some("1000"), None) if e.starts_with('R') && e.contains("_nz") && n.contains("_nz"));
            if gen {
                format!("{l} temp=27\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect()
}

/// Netlist with analysis lines and `.end`, e.g. `to_spice_deck(c, &[".op"])`.
pub fn to_spice_deck(c: &Circuit, analyses: &[&str]) -> String {
    let mut s = to_spice(c);
    let uic = crate::analysis::needs_uic(c);
    for a in analyses {
        s.push_str(a);
        // the engine starts a transient with ic like ngspice's uic
        if uic && a.trim_start().to_ascii_lowercase().starts_with(".tran") && !a.to_ascii_lowercase().contains("uic") {
            s.push_str(" uic");
        }
        s.push('\n');
    }
    s.push_str(".end\n");
    s
}

/// `y0 * min(x, x0) + the straight pieces + y_last * max(x - x_last, 0)`: the integral from 0 to `x` of the
/// piecewise-linear curve through `pts` (flat before the first and after the last point), as an expression in `x`.
fn pwl_integral_expr(pts: &[(f64, f64)], x: &str) -> String {
    let f = |v: f64| format!("{v:e}");
    let mut s = format!("{}*min({x},{})", f(pts[0].1), f(pts[0].0));
    for w in pts.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        let t = format!("min(max({x}-{},0),{})", f(x0), f(x1 - x0));
        s.push_str(&format!("+{}*{t}+{}*{t}*{t}", f(y0), f((y1 - y0) / (x1 - x0) / 2.0)));
    }
    let l = pts[pts.len() - 1];
    s.push_str(&format!("+{}*max({x}-{},0)", f(l.1), f(l.0)));
    s
}

/// The piecewise-linear curve through `pts` as an expression in `x` (flat before the first and after the last point).
fn pwl_expr(pts: &[(f64, f64)], x: &str) -> String {
    let f = |v: f64| format!("{v:e}");
    let mut s = f(pts[0].1);
    for w in pts.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        s.push_str(&format!("+{}*min(max({x}-{},0),{})", f((y1 - y0) / (x1 - x0)), f(x0), f(x1 - x0)));
    }
    s
}

/// The temperature coefficient of R, C or L as card parameters, and a model carrying `tnom` (ngspice has `tnom` on
/// the model only): the card text after the value, and the model name to place after the value.
fn tc_card(p: &Part, id: &str, kind: char, models: &mut String) -> (String, String) {
    if crate::devices::passive_x::tempco(p).is_none() {
        return (String::new(), String::new());
    }
    let (tnom, temp) = (p.num("tnom", 27.0), p.num("temp", 27.0));
    let m = format!("{}_M", elem(id, kind));
    models.push_str(&format!(".model {m} {kind}(tnom={})\n", num(tnom)));
    (format!(" tc1={} tc2={} temp={}", num(p.num("tc1", 0.0)), num(p.num("tc2", 0.0)), num(temp)), format!(" {m}"))
}

fn passive_x_res(p: &Part, id: &str, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let (esl, cp) = (p.num("esl", 0.0), p.num("cp", 0.0));
    let mut top = n(0);
    if esl > 0.0 {
        let mid = format!("{}_esl", elem(id, 'R'));
        out.push_str(&format!("{}_ESL {} {} {}\n", elem(id, 'L'), top, mid, num(esl)));
        top = mid;
    }
    let r = p.num("r", 1000.0);
    let (vc1, vc2) = (p.num("vc1", 0.0), p.num("vc2", 0.0));
    if vc1 != 0.0 || vc2 != 0.0 {
        // a behavioural resistor; the temperature factor is folded into the value
        let r = r * crate::devices::passive_x::tempco(p).unwrap_or(1.0);
        let v = format!("v({top},{})", n(1));
        out.push_str(&format!("{} {} {} r='{}*(1+{}*{v}+{}*{v}*{v})'\n", elem(id, 'R'), top, n(1), num(r), num(vc1), num(vc2)));
    } else {
        let (tc, m) = tc_card(p, id, 'R', models);
        out.push_str(&format!("{} {} {} {}{}{}\n", elem(id, 'R'), top, n(1), num(r), m, tc));
    }
    if cp > 0.0 {
        out.push_str(&format!("{}_CP {} {} {}\n", elem(id, 'C'), n(0), n(1), num(cp)));
    }
}

fn passive_x_cap(p: &Part, id: &str, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let (esr, esl) = (p.num("esr", 0.0), p.num("esl", 0.0));
    let mut top = n(0);
    if esl > 0.0 {
        let mid = format!("{}_esl", elem(id, 'C'));
        out.push_str(&format!("{}_ESL {} {} {}\n", elem(id, 'L'), top, mid, num(esl)));
        top = mid;
    }
    if esr > 0.0 {
        let mid = format!("{}_esr", elem(id, 'C'));
        out.push_str(&format!("{}_ESR {} {} {}\n", elem(id, 'R'), top, mid, num(esr)));
        top = mid;
    }
    let rleak = p.num("rleak", 0.0);
    if rleak > 0.0 {
        out.push_str(&format!("{}_LEAK {} {} {}\n", elem(id, 'R'), top, n(1), num(rleak)));
    }
    let ic = if p.has("ic") { format!(" IC={}", num(p.num("ic", 0.0))) } else { String::new() };
    let c = crate::devices::passive_x::cap_value(p);
    let bias = crate::devices::curve::points(p, "cbias");
    if let (true, Some(crate::devices::passive_x::Ratio::DcBias { k, vr })) = (bias.is_empty(), crate::devices::passive_x::cap_ratio(p)) {
        // ceramic DC bias (DEVICES_EXT B1): C(v) = c (1 - k (v / vr)^2) up to |v| = vr, held beyond, so with u = min(|v|, vr)
        // q = c sgn(v) (u - k u^3 / (3 vr^2) + (1 - k) (|v| - u)), the integral the engine uses (passive_x::Ratio)
        let c = c * crate::devices::passive_x::tempco(p).unwrap_or(1.0);
        let v = format!("v({top},{})", n(1));
        let u = format!("min(abs({v}),{})", num(vr));
        out.push_str(&format!(
            "{} {} {} q='{}*sgn({v})*({u}-{}*{u}*{u}*{u}+{}*(abs({v})-{u}))'{}\n",
            elem(id, 'C'),
            top,
            n(1),
            num(c),
            num(k / (3.0 * vr * vr)),
            num(1.0 - k),
            ic
        ));
    } else if !bias.is_empty() {
        // charge q(v) = c sgn(v) integral of the ratio over |v| (the curve is the small-signal ratio at a DC bias)
        let c = c * crate::devices::passive_x::tempco(p).unwrap_or(1.0);
        let v = format!("v({top},{})", n(1));
        out.push_str(&format!("{} {} {} q='{}*sgn({v})*({})'{}\n", elem(id, 'C'), top, n(1), num(c), pwl_integral_expr(&bias, &format!("abs({v})")), ic));
    } else {
        let (tc, m) = tc_card(p, id, 'C', models);
        // (ngspice reads the model name of a capacitor before its value)
        out.push_str(&format!("{} {} {}{} {}{}{}\n", elem(id, 'C'), top, n(1), m, num(c), tc, ic));
    }
}

fn passive_x_ind(p: &Part, id: &str, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let dcr = crate::devices::passive_x::dcr_of(p);
    let bot = if dcr > 0.0 {
        let mid = format!("{}_dcr", elem(id, 'L'));
        out.push_str(&format!("{}_DCR {} {} {}\n", elem(id, 'R'), mid, n(1), num(dcr)));
        mid
    } else {
        n(1)
    };
    let ic = if p.has("ic") { format!(" IC={}", num(p.num("ic", 0.0))) } else { String::new() };
    let l = p.num("l", 1e-3);
    let sat = crate::devices::curve::points(p, "lisat");
    if let (true, Some(crate::devices::passive_x::Ratio::Isat(is))) = (sat.is_empty(), crate::devices::passive_x::ind_ratio(p)) {
        // saturation from `isat` (DEVICES_EXT B1): L(i) = l / (1 + (i / isat)^2), the engine's flux is its integral
        let l = l * crate::devices::passive_x::tempco(p).unwrap_or(1.0);
        let i = format!("i({})", elem(id, 'L'));
        out.push_str(&format!("{} {} {} L='{}/(1+({i}/{})*({i}/{}))'{}\n", elem(id, 'L'), n(0), bot, num(l), num(is), num(is), ic));
    } else if !sat.is_empty() {
        // v = L(i) di/dt with L(i) = l ratio(|i|): the flux of the engine is the integral of this
        let l = l * crate::devices::passive_x::tempco(p).unwrap_or(1.0);
        let i = format!("i({})", elem(id, 'L'));
        out.push_str(&format!("{} {} {} L='{}*({})'{}\n", elem(id, 'L'), n(0), bot, num(l), pwl_expr(&sat, &format!("abs({i})")), ic));
    } else {
        let (tc, m) = tc_card(p, id, 'L', models);
        out.push_str(&format!("{} {} {}{} {}{}{}\n", elem(id, 'L'), n(0), bot, m, num(l), tc, ic));
    }
    let (rp, cp) = (p.num("rp", f64::INFINITY), crate::devices::passive_x::ind_cp(p));
    if rp.is_finite() && rp > 0.0 {
        out.push_str(&format!("{}_RP {} {} {}\n", elem(id, 'R'), n(0), n(1), num(rp)));
    }
    if cp > 0.0 {
        out.push_str(&format!("{}_CP {} {} {}\n", elem(id, 'C'), n(0), n(1), num(cp)));
    }
}

/// One part of a deck: its card set in `out`, its `.model` cards in `models`, `ac` puts `AC 1` on the source (the
/// caller writes the title, bypass notes, `.temp` and any open-input ties). Also used by `export_hier` for the body
/// of a `.subckt`, so it writes cards only and never changes what `to_spice_ac` writes on the flat path.
pub(crate) fn part_lines(names: &[String], p: &Part, out: &mut String, models: &mut String, ac: bool) {
    let n = |k: usize| names[p.nets[k]].clone();
    let id = &comment_text(&p.id);
    match p.kind.as_str() {
        // the first symbol of an isolated ground domain carries the barrier to the main ground
        "gnd" if p.has("_iso") => {
            out.push_str(&format!("{}_ISO {} 0 {}\n", elem(id, 'R'), n(0), num(p.num("r_iso", crate::circuit::ISO_R_DEFAULT))));
            let c = p.num("c_iso", crate::circuit::ISO_C_DEFAULT);
            if c > 0.0 {
                out.push_str(&format!("{}_ISO {} 0 {}\n", elem(id, 'C'), n(0), num(c)));
            }
        }
        "gnd" => {}
        _ if ext_net::is_ext_network(p) => ext_net::export(p, &n, out),
        "res" if crate::devices::passive_x::res_wants(p) => passive_x_res(p, id, &n, out, models),
        "res" => out.push_str(&format!("{} {} {} {}\n", elem(id, 'R'), n(0), n(1), num(p.num("r", 1000.0)))),
        "pot" => {
            let (ra, rb) = crate::devices::passive::pot_split(p.variant.as_deref(), p.num("r", 1e4), p.num("pos", 0.5), p.num("r_end", 0.005 * p.num("r", 1e4)).max(0.0));
            out.push_str(&format!("{}A {} {} {}\n", elem(id, 'R'), n(0), n(2), num(ra)));
            out.push_str(&format!("{}B {} {} {}\n", elem(id, 'R'), n(2), n(1), num(rb)));
        }
        "cap" if crate::devices::passive_x::cap_wants(p) => passive_x_cap(p, id, &n, out, models),
        "cap" => {
            // pin a - ESL - ESR - C - pin b
            let (esr, esl) = (p.num("esr", 0.0), p.num("esl", 0.0));
            let mut top = n(0);
            if esl > 0.0 {
                let mid = format!("{}_esl", elem(id, 'C'));
                out.push_str(&format!("{}_ESL {} {} {}
", elem(id, 'L'), top, mid, num(esl)));
                top = mid;
            }
            if esr > 0.0 {
                let mid = format!("{}_esr", elem(id, 'C'));
                out.push_str(&format!("{}_ESR {} {} {}
", elem(id, 'R'), top, mid, num(esr)));
                top = mid;
            }
            let ic = if p.has("ic") { format!(" IC={}", num(p.num("ic", 0.0))) } else { String::new() };
            out.push_str(&format!("{} {} {} {}{}
", elem(id, 'C'), top, n(1), num(crate::devices::passive_x::cap_value(p)), ic));
        }
        "wireseg" => match crate::devices::wireseg::as_ind(p) {
            // a plain wire is its series resistance and self-inductance (devices/wireseg.rs)
            Ok(q) => {
                let mid = format!("{}_dcr", elem(id, 'L'));
                out.push_str(&format!("{}_DCR {} {} {}
", elem(id, 'R'), mid, n(1), num(q.num("dcr", 0.0))));
                out.push_str(&format!("{} {} {} {}
", elem(id, 'L'), n(0), mid, num(q.num("l", 1e-6))));
            }
            Err(d) => out.push_str(&format!("* {} (wireseg): {}
", id, d.message)),
        },
        "ind" if crate::devices::passive_x::ind_wants(p) => passive_x_ind(p, id, &n, out, models),
        "ind" => {
            let dcr = p.num("dcr", 0.0);
            let bot = if dcr > 0.0 {
                let mid = format!("{}_dcr", elem(id, 'L'));
                out.push_str(&format!("{}_DCR {} {} {}\n", elem(id, 'R'), mid, n(1), num(dcr)));
                mid
            } else {
                n(1)
            };
            let ic = if p.has("ic") { format!(" IC={}", num(p.num("ic", 0.0))) } else { String::new() };
            out.push_str(&format!("{} {} {} {}{}\n", elem(id, 'L'), n(0), bot, num(p.num("l", 1e-3)), ic));
            // the engine's Z = (DCR + sL) || 1/(s Cp) || Rp (devices/passive.rs): both across the whole part, pin to pin
            let (rp, cp) = (p.num("rp", f64::INFINITY), p.num("cp", 0.0));
            if rp.is_finite() && rp > 0.0 {
                out.push_str(&format!("{}_RP {} {} {}\n", elem(id, 'R'), n(0), n(1), num(rp)));
            }
            if cp > 0.0 {
                out.push_str(&format!("{}_CP {} {} {}\n", elem(id, 'C'), n(0), n(1), num(cp)));
            }
        }
        "xfmr" => {
            let lp = p.num("lp", 1e-3);
            let ratio = p.num("ratio", 1.0);
            let k = p.num("k", 0.999).clamp(0.0, 0.999999);
            let (l1, l2) = (format!("{}_P", elem(id, 'L')), format!("{}_S", elem(id, 'L')));
            // the engine's windings carry 1 uOhm (keeps a source across a winding well posed): export it
            let (m1, m2) = (format!("{}_p", elem(id, 'X')), format!("{}_s", elem(id, 'X')));
            out.push_str(&format!("{}_RP {} {} 1e-6\n", elem(id, 'R'), n(0), m1));
            out.push_str(&format!("{}_RS {} {} 1e-6\n", elem(id, 'R'), n(2), m2));
            out.push_str(&format!("{} {} {} {}\n", l1, m1, n(1), num(lp)));
            out.push_str(&format!("{} {} {} {}\n", l2, m2, n(3), num(lp * ratio * ratio)));
            out.push_str(&format!("{} {} {} {}\n", elem(id, 'K'), l1, l2, num(k)));
        }
        "cmc" => {
            let base: String = elem(id, 'X');
            crate::devices::ext::cmc_curve::spice_lines(p, &base, &|k| n(k), out);
        }
        "xfmr_wdg" => {
            let base: String = elem(id, 'T');
            crate::devices::xfmr_wdg::spice_lines(p, &base, &|k| n(k), out);
        }
        "switch" => {
            let r = if p.num("closed", 1.0) != 0.0 { p.num("ron", 0.01) } else { p.num("roff", 1e9) };
            out.push_str(&format!("{} {} {} {}\n", elem(id, 'R'), n(0), n(1), num(r)));
        }
        // a panel switch (spst ... dip8, rotary, reed) at the lever position the file holds: one resistor per contact,
        // ron closed and roff open (it was left out before 1.3.0, so the nets it joined floated in ngspice). The deck
        // does not move the lever during the run: clicking it does, in the live view.
        "sw" => {
            let (ron, roff) = (p.num("ron", 0.02), p.num("roff", 1e9));
            for (k, (a, b, on)) in crate::devices::ext::switch::contact_states(p).into_iter().enumerate() {
                out.push_str(&format!("{}_{} {} {} {}\n", elem(id, 'R'), k + 1, n(a), n(b), num(if on { ron } else { roff })));
            }
        }
        // the engine's voltage-controlled switch (devices/passive.rs VSwitch): no hysteresis, ln g moves from ln(1/roff) to
        // ln(1/ron) along smoothstep(u) = 3u^2 - 2u^3, u = (vc - voff) / (von - voff) clamped to 0..1. ngspice's S element
        // switches hard (VH < 0 only reverses its hysteresis band, checked on ngspice 47), so the same law goes out as a B
        // source. ngspice continues exp() linearly above 14, so the exponent is shifted to stay at or below 0: g = gk exp(a)
        "vswitch" => {
            let (ron, roff) = (p.num("ron", 0.01), p.num("roff", 1e9));
            let (von, voff) = (p.num("von", 1.0), p.num("voff", 0.0));
            if p.num("hold", 0.0) != 0.0 {
                // ngspice's own switch: on above VT + VH, off below VT - VH
                let m = format!("{}_sw", elem(id, 'S'));
                out.push_str(&format!(
                    "{} {} {} {} {} {m} {}\n.model {m} sw(vt={} vh={} ron={} roff={})\n",
                    elem(id, 'S'),
                    n(0),
                    n(1),
                    n(2),
                    n(3),
                    if p.num("ic", 0.0) != 0.0 { "on" } else { "off" },
                    num(0.5 * (von + voff)),
                    num(0.5 * (von - voff)),
                    num(ron),
                    num(roff)
                ));
                return;
            }
            let span = von - voff;
            let span = if span.abs() < 1e-9 { 1e-9_f64.copysign(span + 1e-30) } else { span };
            let (lgon, lgoff) = (-ron.cr_ln(), -roff.cr_ln());
            let k = lgon.max(lgoff);
            let u = format!("min(max((V({},{})-({}))/({}),0),1)", n(2), n(3), num(voff), num(span));
            out.push_str(&format!(
                "{} {} {} I=V({},{})*{}*exp(({})+({})*{u}*{u}*(3-2*{u}))\n",
                elem(id, 'B'),
                n(0),
                n(1),
                n(0),
                n(1),
                num(k.cr_exp()),
                num(lgoff - k),
                num(lgon - lgoff)
            ));
        }
        // a fuse / PPTC as the resistance it starts with (0.6.1: it was left out, which opened the circuit in ngspice);
        // the deck cannot blow or trip it: the built-in engine's run does (devices/ext/thermal.rs)
        "fuse" => {
            let thermal = matches!(p.variant.as_deref(), Some("thermal" | "thermostat"));
            let open = p.num("blown", 0.0) >= 0.5 || (thermal && p.num("t_amb", 25.0) >= p.num("t_open", if p.variant.as_deref() == Some("thermostat") { 70.0 } else { 98.0 }));
            let cold = p.num("r", if p.variant.is_none() { 0.01 } else { 0.1 / p.num("irated", 1.0).cr_powf(1.3) });
            out.push_str(&format!("* {} ({}): exported at its {} resistance, ngspice does not blow it\n", id, p.kind, if open { "open" } else { "cold" }));
            out.push_str(&format!("{} {} {} {}\n", elem(id, 'R'), n(0), n(1), num(if open { p.num("roff", 1e9) } else { cold })));
        }
        "pptc" => {
            let rmin = p.num("r_min", 0.15);
            let r = 0.5 * (rmin + p.num("rmax", (1.8 * rmin).min(p.num("r1max", 0.6))));
            out.push_str(&format!("* {} (pptc): exported at its untripped resistance, ngspice does not trip it\n", id));
            out.push_str(&format!("{} {} {} {}\n", elem(id, 'R'), n(0), n(1), num(r)));
        }
        "vsin" | "isin" if behavioural_wave(p).is_some() => {
            // SFFM and AM as the SPICE formulas in a behavioural B source (ngspice-47's own SFFM gives 0 at t = 0 instead of
            // VO, and its AM gives about VA at every time point: checked on the dll, verification/gen/p1_signals.json);
            // `time` is the simulation time. The source's own element (0 V in series, 0 A in parallel) carries the AC drive
            // and, for a voltage source, the branch current I(V<id>); `rs` / `rp` as for the other sources (V7: the B source
            // alone had no AC, no I(V<id>) and lost rs / rp)
            let e = behavioural_wave(p).unwrap();
            let ac = ac_spec(p, ac);
            if p.kind == "vsin" {
                let name = elem(id, 'V');
                let mut top = n(0);
                if p.num("rs", 0.0) > 0.0 {
                    let mid = format!("{}_int", name);
                    out.push_str(&format!("{}_RS {} {} {}\n", elem(id, 'R'), top, mid, num(p.num("rs", 0.0))));
                    top = mid;
                }
                let b = format!("{}_b", name);
                out.push_str(&format!("{} {} {} V='{}'\n", elem(id, 'B'), top, b, e));
                out.push_str(&format!("{} {} {} DC 0{}\n", name, b, n(1), ac));
            } else {
                out.push_str(&format!("{} {} {} I='{}'\n", elem(id, 'B'), n(1), n(0), e));
                if !ac.is_empty() {
                    out.push_str(&format!("{} {} {} DC 0{}\n", elem(id, 'I'), n(1), n(0), ac));
                }
                let rp = p.num("rp", 0.0);
                if rp.is_finite() && rp > 0.0 {
                    out.push_str(&format!("{}_RP {} {} {}\n", elem(id, 'R'), n(0), n(1), num(rp)));
                }
            }
        }
        "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "battery" => {
            // a battery with a chemistry variant (the engine's Battery) writes its open-circuit voltage at its own state of
            // charge (the chemistry table or `ocv` curve times `cells`; it used to write the default `v` of 3.7 V for
            // every chemistry) behind `r` and the polarisation network `r1` || `c1`; a plain battery is `v` behind `r`
            let chem = p.kind == "battery" && p.variant.is_some();
            let spec = match crate::devices::ext::board::Battery::export_ocv(p).filter(|_| chem) {
                Some(v) => {
                    let mut q = p.clone();
                    q.p.insert("v".into(), serde_json::json!(v));
                    source_spec(&q, ac)
                }
                None => source_spec(p, ac),
            };
            let name = elem(id, 'V');
            // a CR2032 coin cell has 15 ohm inside unless `r` says otherwise (the engine's default)
            let r_bat = p.num("r", if chem && p.variant.as_deref() == Some("coin") { 15.0 } else { 0.05 });
            if p.kind == "battery" && r_bat > 0.0 {
                let mid = format!("{}_int", name);
                out.push_str(&format!("{} {} {} {}
", name, mid, n(1), spec));
                let (r1, c1) = (p.num("r1", 0.02).max(0.0), p.num("c1", 2000.0).max(0.0));
                let mut top = n(0);
                if chem && r1 > 0.0 {
                    let pol = format!("{}_pol", name);
                    out.push_str(&format!("{}_P {} {} {}
", elem(id, 'R'), top, pol, num(r1)));
                    if c1 > 0.0 {
                        out.push_str(&format!("{}_P {} {} {}
", elem(id, 'C'), top, pol, num(c1)));
                    }
                    top = pol;
                }
                out.push_str(&format!("{}_R {} {} {}
", elem(id, 'R'), top, mid, num(r_bat)));
            } else if p.num("rs", 0.0) > 0.0 {
                // a real source: the series resistance `rs` in the + lead
                let mid = format!("{}_int", name);
                out.push_str(&format!("{} {} {} {}\n", name, mid, n(1), spec));
                out.push_str(&format!("{}_RS {} {} {}\n", elem(id, 'R'), n(0), mid, num(p.num("rs", 0.0))));
            } else {
                out.push_str(&format!("{} {} {} {}\n", name, n(0), n(1), spec));
            }
        }
        "idc" | "isin" | "ifunc" => {
            // ours: current leaves + into the circuit; SPICE: it leaves n-
            out.push_str(&format!("{} {} {} {}\n", elem(id, 'I'), n(1), n(0), source_spec(p, ac)));
            // a real source: the parallel resistance `rp` across it
            let rp = p.num("rp", 0.0);
            if rp.is_finite() && rp > 0.0 {
                out.push_str(&format!("{}_RP {} {} {}\n", elem(id, 'R'), n(0), n(1), num(rp)));
            }
        }
        // POLY(n) source: E / G with the n control pairs, F / H with a 0 V sense source per control
        "vcvs" | "vccs" | "ccvs" | "cccs" if crate::devices::poly::wants(p) => {
            let dim = crate::devices::poly::dim_of(p.nets.len());
            let coef = crate::devices::poly::parse_coef(&p.p["poly"]).unwrap_or_default();
            let pre = match p.kind.as_str() {
                "vcvs" => 'E',
                "vccs" => 'G',
                "ccvs" => 'H',
                _ => 'F',
            };
            let mut ctl = String::new();
            for k in 0..dim {
                if matches!(p.kind.as_str(), "ccvs" | "cccs") {
                    let vs = elem(&format!("{id}_sense{}", k + 1), 'V');
                    out.push_str(&format!("{} {} {} 0
", vs, n(2 + 2 * k), n(3 + 2 * k)));
                    ctl.push_str(&format!(" {vs}"));
                } else {
                    ctl.push_str(&format!(" {} {}", n(2 + 2 * k), n(3 + 2 * k)));
                }
            }
            let cs: Vec<String> = coef.iter().map(|c| num(*c)).collect();
            out.push_str(&format!("{} {} {} POLY({}){} {}
", elem(id, pre), n(0), n(1), dim, ctl, cs.join(" ")));
        }
        "vcvs" | "vccs" if crate::devices::sources::out_limits(p, if p.kind == "vcvs" { "vmin" } else { "imin" }, if p.kind == "vcvs" { "vmax" } else { "imax" }).is_some() => {
            // a limited controlled source: limit(gain v(c), lo, hi) as a behavioural expression
            let e = p.kind == "vcvs";
            let (lo, hi) = crate::devices::sources::out_limits(p, if e { "vmin" } else { "imin" }, if e { "vmax" } else { "imax" }).unwrap();
            let big = |x: f64| if x.is_finite() { num(x) } else if x > 0.0 { "1e30".to_string() } else { "-1e30".to_string() };
            let v = format!("v({},{})", n(2), n(3));
            let gain = num(p.num(if e { "gain" } else { "gm" }, if e { 1.0 } else { 1e-3 }));
            out.push_str(&format!("{} {} {} {}='limit({}*{}, {}, {})'\n", elem(id, if e { 'E' } else { 'G' }), n(0), n(1), if e { "vol" } else { "cur" }, gain, v, big(lo), big(hi)));
        }
        "vcvs" => out.push_str(&format!("{} {} {} {} {} {}\n", elem(id, 'E'), n(0), n(1), n(2), n(3), num(p.num("gain", 1.0)))),
        "vccs" => out.push_str(&format!("{} {} {} {} {} {}\n", elem(id, 'G'), n(0), n(1), n(2), n(3), num(p.num("gm", 1e-3)))),
        // H / F name a voltage source: the sense port becomes a 0 V source from s+ to s- (current into s+ is positive)
        "ccvs" | "cccs" => {
            let vs = elem(&format!("{id}_sense"), 'V');
            out.push_str(&format!("{} {} {} 0\n", vs, n(2), n(3)));
            let (pre, val) = if p.kind == "ccvs" { ('H', p.num("rt", 1000.0)) } else { ('F', p.num("gain", 1.0)) };
            out.push_str(&format!("{} {} {} {} {}\n", elem(id, pre), n(0), n(1), vs, num(val)));
        }
        "diode" if p.variant.as_deref() == Some("tvs_bi") => {
            // bidirectional TVS (devices/ext/prot.rs Clamp): breakdown at +-bv with rdyn, no forward region, cj0 across;
            // i = (w sp((v - bv) / w) - w sp((-v - bv) / w)) / rdyn + 1e-12 v, w = 0.02 V
            let (bv, r) = (p.num("bv", 6.8), p.num("rdyn", 0.5).max(1e-6));
            let v = format!("({} - {})", sp_v(&n(0)), sp_v(&n(1)));
            let side = |x: String| format!("0.02*{}", sp_softplus(&format!("({x})/0.02")));
            out.push_str(&format!(
                "{} {} {} I = ({} - {})/{} + 1e-12*{v}\n",
                elem(id, 'B'),
                n(0),
                n(1),
                side(format!("{v} - {}", num(bv))),
                side(format!("-{v} - {}", num(bv))),
                num(r)
            ));
            let cj = p.num("cj0", 100e-12);
            if cj > 0.0 {
                out.push_str(&format!("{} {} {} {}\n", elem(&format!("{id}_cj"), 'C'), n(0), n(1), num(cj)));
            }
        }
        // the ideal switch of a loss model: the losses are added up in this engine only (devices/loss.rs)
        _ if crate::devices::loss::wants(p) => export_loss(p, id, &n, out, models),
        "diode" | "led" => {
            let md = crate::devices::semi::DiodeModel::from_part(p, p.kind == "led");
            let mname = format!("DM_{}", elem(id, 'D'));
            out.push_str(&format!("{} {} {} {}{}
", elem(id, 'D'), n(0), n(1), mname, md.spice_instance()));
            models.push_str(&format!(".model {} D({}{})
", mname, md.spice_params(), noise_params(p)));
        }
        "npn" | "pnp" => {
            let md = crate::devices::semi::BjtModel::from_part(p);
            let mname = format!("QM_{}", elem(id, 'Q'));
            // prebias: R1 in series with the base, R2 from the inner base to the emitter (devices/semi/bjt.rs PreBias)
            let base = if p.variant.as_deref() == Some("prebias") {
                let bi = format!("{}_bi", elem(id, 'Q'));
                out.push_str(&format!("{}_R1 {} {} {}\n", elem(id, 'R'), n(1), bi, num(p.num("r1", 10e3).max(1e-3))));
                let r2 = p.num("r2", 10e3);
                if r2 > 0.0 {
                    out.push_str(&format!("{}_R2 {} {} {}\n", elem(id, 'R'), bi, n(2), num(r2)));
                }
                bi
            } else {
                n(1)
            };
            out.push_str(&format!("{} {} {} {} {}{}
", elem(id, 'Q'), n(0), base, n(2), mname, md.spice_instance()));
            models.push_str(&format!(".model {} {}({}{})
", mname, p.kind.to_ascii_uppercase(), md.spice_params(), noise_params(p)));
        }
        "nmos" | "pmos" if crate::devices::semi::is_vdmos(p) => {
            let mut md = crate::devices::semi::VdmosModel::from_part(p);
            let mname = format!("MV_{}", elem(id, 'M'));
            if let Some((rth, cth, ta)) = crate::devices::selfheat::thermal(p) {
                // self-heating: ngspice's VDMOS thermal network (junction and case nodes; the case node is the ambient, a
                // source of Ta volts = Ta deg C); Rthjc / Cthj carry the part's total thermal resistance and capacitance
                md.temp = None;
                md.dtemp = 0.0;
                let (tj, tc) = (format!("TJ_{}", elem(id, 'M')), format!("TC_{}", elem(id, 'M')));
                out.push_str(&format!("{} {} {} {} {} {} {} THERMAL
", elem(id, 'M'), n(0), n(1), n(2), tj, tc, mname));
                out.push_str(&format!("VTA_{} {} 0 DC {}
", elem(id, 'M'), tc, num(ta)));
                md.rthjc = Some((rth, cth.max(1e-12)));
            } else {
            out.push_str(&format!("{} {} {} {} {}{}
", elem(id, 'M'), n(0), n(1), n(2), mname, md.spice_instance()));
            }
            if md.pmos && md.rb > 0.0 && md.bv.is_some() {
                // ngspice's own VDMOS body diode fails a P-channel part with both RB and BV ("Timestep too small" at the
                // first steps; the same values on an N-channel part, without RB or without BV, run). Its body diode is the
                // ngspice diode (same equations, RB = the diode's RS), so it goes out as a D element from the drain to the
                // source (P-channel: anode on the drain) and the VDMOS card keeps none of it.
                let f = num;
                let mut d = format!(
                    "IS={} N={} RS={} CJO={} VJ={} M={} FC={} TT={} BV={} IBV={} NBV={} EG={} XTI={}",
                    f(md.is), f(md.n), f(md.rb), f(md.cjo), f(md.vj), f(md.mj), f(md.fc), f(md.tt), f(md.bv.unwrap().abs()), f(md.ibv), f(md.nbv), f(md.eg), f(md.xti)
                );
                for (k, v) in [("TRS1", md.trb1), ("TRS2", md.trb2), ("TM1", md.tm1), ("TM2", md.tm2), ("TTT1", md.ttt1), ("TTT2", md.ttt2)] {
                    if v != 0.0 {
                        d.push_str(&format!(" {k}={}", f(v)));
                    }
                }
                if let Some(t) = md.tnom {
                    d.push_str(&format!(" TNOM={}", f(t - crate::devices::semi::CTOK)));
                }
                out.push_str(&format!("{}_BODY {} {} DB_{}{}
", elem(id, 'D'), n(0), n(2), elem(id, 'M'), md.spice_instance()));
                models.push_str(&format!(".model DB_{} D({})
", elem(id, 'M'), d));
                md.is = 1e-30;
                md.rb = 0.0;
                md.cjo = 0.0;
                md.tt = 0.0;
                md.bv = None;
            }
            models.push_str(&format!(".model {} VDMOS({})
", mname, md.spice_params()));
        }
        "nmos" | "pmos" if crate::devices::semi::bsim3::is_bsim3(p) => {
            let md = crate::devices::semi::bsim3::Bsim3Model::from_part(p);
            let b = if p.nets.len() >= 4 { n(3) } else { n(2) };
            let mname = format!("MB_{}", elem(id, 'M'));
            out.push_str(&format!("{} {} {} {} {} {}{}\n", elem(id, 'M'), n(0), n(1), n(2), b, mname, md.spice_instance()));
            models.push_str(&format!(".model {} {}({})\n", mname, if md.pmos { "PMOS" } else { "NMOS" }, md.spice_params()));
        }
        "nmos" | "pmos" => {
            let md = crate::devices::semi::MosModel::from_part(p);
            let pm = md.pmos;
            let b = if p.nets.len() >= 4 { n(3) } else { n(2) };
            let mname = format!("MM_{}", elem(id, 'M'));
            // the node behind the gate resistance
            let g = if md.rg > 0.0 { format!("{}_g", elem(id, 'M')) } else { n(1) };
            if md.rg > 0.0 {
                out.push_str(&format!("{}_RG {} {} {}\n", elem(id, 'R'), n(1), g, num(md.rg)));
            }
            out.push_str(&format!("{} {} {} {} {} {}{}
", elem(id, 'M'), n(0), g, n(2), b, mname, md.spice_instance()));
            models.push_str(&format!(".model {} {}({}{})
", mname, if pm { "PMOS" } else { "NMOS" }, md.spice_params(), noise_params(p)));
            if md.body {
                let (a, k) = if pm { (n(0), n(2)) } else { (n(2), n(0)) };
                out.push_str(&format!("{}_BODY {} {} DBODY_{}
", elem(id, 'D'), a, k, elem(id, 'M')));
                models.push_str(&format!(".model DBODY_{} D(IS=1e-12 N=1)
", elem(id, 'M')));
            }
            if md.cgs_ext > 0.0 {
                out.push_str(&format!("{}_GS {} {} {}
", elem(id, 'C'), g, n(2), num(md.cgs_ext)));
            }
            if md.cgd_ext > 0.0 {
                out.push_str(&format!("{}_GD {} {} {}
", elem(id, 'C'), g, n(0), num(md.cgd_ext)));
            }
            if let Some(c) = md.cgd_curve {
                // the engine's charge of the VDMOS gate-drain curve (CgdCurve::charge), as a behavioural capacitor
                let s = (c.cmax - c.cmin) / (1.0 + std::f64::consts::FRAC_PI_2);
                let (y, a, sa) = (num(c.cmax - s), num(c.a), num(s / c.a));
                let (v, sign) = if pm { (format!("v({},{})", n(0), g), "-") } else { (format!("v({},{})", g, n(0)), "") };
                let x = format!("({a}*{v})");
                out.push_str(&format!(
                    "{}_GD {} {} Q='{sign}({y}*{v}+{sa}*({v}<=0 ? {x}*atan({x})-ln(1+{x}*{x})/2 : {x}+ln(1+exp(-2*abs({x})))-{}))'\n",
                    elem(id, 'C'),
                    g,
                    n(0),
                    num(std::f64::consts::LN_2)
                ));
            }
        }
        "igbt" => {
            // the engine's IGBT (devices/semi.rs Igbt): the collector diode to an inner node, then the level-1 NMOS
            let q = crate::devices::semi::igbt_mos_part(p);
            let md = crate::devices::semi::MosModel::from_part(&q);
            let dm = crate::devices::semi::igbt_diode(p);
            let (m, mid) = (elem(id, 'M'), format!("{}_ci", elem(id, 'Q')));
            // a part with its own `temp` (or the circuit temperature the engine gave it) runs its diodes at it too, as the engine does
            let itemp = if p.has("temp") { format!(" TEMP={}", num(p.num("temp", 27.0))) } else { String::new() };
            out.push_str(&format!("{}_C {} {} DC_{}{}\n", elem(id, 'D'), n(0), mid, m, itemp));
            models.push_str(&format!(".model DC_{} D({})\n", m, dm.spice_params()));
            // the tail needs the channel current: a 0 V sense source in the drain lead
            let tf = p.num("tf", 0.0);
            let drain = if tf > 0.0 { format!("{}_dr", elem(id, 'Q')) } else { mid.clone() };
            if tf > 0.0 {
                out.push_str(&format!("{}_SNS {} {} 0\n", elem(id, 'V'), mid, drain));
            }
            out.push_str(&format!("{} {} {} {} {} MM_{}{}\n", m, drain, n(1), n(2), n(2), m, md.spice_instance()));
            models.push_str(&format!(".model MM_{} NMOS({})\n", m, md.spice_params()));
            if md.cgs_ext > 0.0 {
                out.push_str(&format!("{}_GS {} {} {}\n", elem(id, 'C'), n(1), n(2), num(md.cgs_ext)));
            }
            // Cres from the gate to the outer collector (igbt_mos_part leaves it out of the MOSFET)
            let (_, cgd, cce) = crate::devices::semi::igbt_caps(p);
            if cgd > 0.0 {
                out.push_str(&format!("{}_GD {} {} {}\n", elem(id, 'C'), n(1), n(0), num(cgd)));
            }
            // Coes less Cres between collector and emitter
            if cce > 0.0 {
                out.push_str(&format!("{}_CE {} {} {}\n", elem(id, 'C'), n(0), n(2), num(cce)));
            }
            // co-packed freewheel diode, emitter to collector
            if let Some(df) = crate::devices::semi::igbt_fwd_diode(p) {
                out.push_str(&format!("{}_FWD {} {} DF_{}{}\n", elem(id, 'D'), n(2), n(0), m, itemp));
                models.push_str(&format!(".model DF_{} D({})\n", m, df.spice_params()));
            }
            // tail: s' = (i - s) / tf (a 1 ohm and tf farad node), tail current frac max(s - i, 0) collector to emitter
            if tf > 0.0 {
                let tl = format!("{}_tl", elem(id, 'Q'));
                let sns = format!("i({}_SNS)", elem(id, 'V'));
                out.push_str(&format!("{}_INJ 0 {} I='{}'\n", elem(id, 'B'), tl, sns));
                out.push_str(&format!("{}_T {} 0 1\n", elem(id, 'R'), tl));
                out.push_str(&format!("{}_T {} 0 {}\n", elem(id, 'C'), tl, num(tf)));
                out.push_str(&format!("{}_TAIL {} {} I='{}*max(v({})-{},0)'\n", elem(id, 'B'), n(0), n(2), num(p.num("tail_frac", 0.2).clamp(0.0, 1.0)), tl, sns));
            }
        }
        "njf" | "pjf" => {
            let md = crate::devices::semi::JfetModel::from_part(p);
            let mname = format!("JM_{}", elem(id, 'J'));
            out.push_str(&format!("{} {} {} {} {}{}
", elem(id, 'J'), n(0), n(1), n(2), mname, md.spice_instance()));
            models.push_str(&format!(".model {} {}({}{})
", mname, if md.pjf { "PJF" } else { "NJF" }, md.spice_params(), noise_params(p)));
        }
        "tline" | "tline_diff" => {
            let nets: Vec<String> = (0..p.nets.len()).map(n).collect();
            crate::devices::ext::tline::spice(p, &elem(id, 'X'), &nets, out, models);
        }
        "opamp" => export_opamp(p, &n, out),
        "comparator" => ics::export_comparator(p, &n, out, models),
        "timer555" => ics::export_timer555(p, &n, out, models),
        "timer556" => ics::export_timer556(p, &n, out, models),
        "reg" => ics::export_reg(p, &n, out),
        "ldo" => ics::export_ldo(p, &n, out),
        "vref" => export_vref(p, &n, out),
        "pwmgen" => export_pwmgen(p, &n, out),
        "deadtime" => export_deadtime(p, &n, out, models),
        k if logic::is_logic(k) => logic::export(p, &n, out, models),
        other => {
            let nets: Vec<String> = (0..p.nets.len()).map(n).collect();
            out.push_str(&format!("* {} ({}) on {}: approximate-class model, not exported\n", id, other, nets.join(" ")));
        }
    }
}

/// ngspice text of the smooth helpers the behavioural exports below share (devices/num.rs).
fn sp_pos(x: &str, w: f64) -> String {
    // pos(x, w): 0 for x <= 0, x^2 / 2w up to w, then x - w/2
    format!("(({x}) > 0 ? (({x}) < {w} ? ({x})*({x})/(2*{w}) : ({x}) - 0.5*{w}) : 0)", w = num(w))
}

/// num.rs `sourced(x, w)`: 0 for x <= 0, x u (2 - u) with u = x / w up to w, then x.
fn sp_sourced(x: &str, w: f64) -> String {
    format!("(({x}) > 0 ? (({x}) < {w} ? ({x})*(({x})/{w})*(2 - ({x})/{w}) : ({x})) : 0)", w = num(w))
}

/// A loss-model part (devices/loss.rs) as ngspice's voltage-controlled switch with hysteresis for the channel and one B
/// source for the knees: the same equations, without the bookkeeping of the losses.
fn export_loss(p: &Part, id: &str, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    use crate::devices::loss;
    let m = loss::Model::new(p);
    let (b, r) = (elem(id, 'B'), elem(id, 'R'));
    // current from `a` to `k` of a knee: g w ln(1 + exp((v - v0) / w))
    let knee = |k: &loss::Knee, a: &str, b: &str| format!("{}*{}", num(k.g * loss::KNEE_W), sp_softplus(&format!("(({} - {}) - ({}))/{}", sp_v(a), sp_v(b), num(k.v0), num(loss::KNEE_W))));
    let (d, s) = if m.gate.is_none() { (n(1), n(0)) } else { (n(0), n(2)) };
    // P-channel: the same part with drain and source exchanged
    let (hi, lo) = if m.pol < 0.0 { (s.clone(), d.clone()) } else { (d.clone(), s.clone()) };
    if let Some((von, voff)) = m.gate {
        let g = n(1);
        let ctrl = if m.pol < 0.0 { format!("{s} {g}") } else { format!("{g} {s}") };
        // an IGBT's switch is a thousandth of its slope, in series with the knee
        let (end, ron) = match &m.fwd {
            Some(k) => (format!("{}_on", elem(id, 'Q')), 1e-3 / k.g),
            None => (lo.clone(), m.fig.ron),
        };
        out.push_str(&format!("{}_CH {hi} {end} {ctrl} SW_{}\n", elem(id, 'S'), elem(id, 'S')));
        models.push_str(&format!(
            ".model SW_{} SW(VT={} VH={} RON={} ROFF={})\n",
            elem(id, 'S'),
            num(0.5 * (von + voff)),
            num(0.5 * (von - voff)),
            num(ron),
            num(1.0 / loss::GOFF)
        ));
        if let Some(k) = &m.fwd {
            out.push_str(&format!("{b}_ON {end} {lo} I='{}'\n", knee(k, &end, &lo)));
        }
        out.push_str(&format!("{r}_G {g} {s} {}\n", num(1.0 / loss::GOFF)));
        if p.nets.len() >= 4 {
            out.push_str(&format!("{r}_B {} {s} {}\n", n(3), num(1.0 / loss::GOFF)));
        }
    } else {
        out.push_str(&format!("{r}_OFF {hi} {lo} {}\n", num(1.0 / loss::GOFF)));
    }
    if let Some(k) = &m.rev {
        out.push_str(&format!("{b}_D {lo} {hi} I='{}'\n", knee(k, &lo, &hi)));
    }
    if let Some(k) = &m.bv {
        out.push_str(&format!("{b}_BV {hi} {lo} I='{}'\n", knee(k, &hi, &lo)));
    }
}

/// The line a deck with loss-model parts carries once.
pub(crate) fn loss_note(parts: &[Part]) -> &'static str {
    if parts.iter().any(crate::devices::loss::wants) {
        "* loss models: ideal switches, no losses\n"
    } else {
        ""
    }
}

/// `V(node)` of a net in a B-source expression; ngspice's ground is plain 0.
fn sp_v(net: &str) -> String {
    if net == "0" {
        "0".to_string()
    } else {
        format!("V({net})")
    }
}

/// ln(1 + e^x) without overflow (devices/num.rs softplus), as max(x, 0) + ln(1 + e^-|x|): ngspice's exp() is
/// exact only up to an argument of 14 and linear above it (exp(25) gives 1.6e7, not 7.2e10), so the exponent is
/// kept at or below 0
fn sp_softplus(x: &str) -> String {
    format!("(max({x}, 0) + ln(1 + exp(-abs({x}))))")
}

/// num.rs sigmoid as a tanh (ngspice's exp() is linear above an argument of 14, so 1 / (1 + exp(-x)) is wrong
/// below x = -14)
fn sp_sigmoid(x: &str) -> String {
    format!("(0.5*(1 + tanh(0.5*({x}))))")
}

/// e^min(x, cap) for cap <= 112: ngspice's exp() is linear above an argument of 14, so it is written as
/// (e^(min(x, cap)/8))^8, exact to a few ulps
pub(crate) fn sp_exp_capped(x: &str, cap: f64) -> String {
    format!("(exp(min({x}, {})/8)**8)", num(cap))
}

/// Behavioural op-amp (devices/ics.rs `Opamp`): a slew-limited transconductance (tanh) into a one-ohm pole node with
/// the gain-bandwidth capacitor, an anti-windup clamp past the rails, and a soft-clamped output behind `rout`; the
/// supply pins carry `iq` and the load current when the part has them. Written as B sources, so it is the same
/// equations the live engine solves.
fn export_opamp(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String) {
    let id = &comment_text(&p.id);
    let two_pi = 2.0 * std::f64::consts::PI;
    let gain = p.num("gain", 1e5);
    let gbw = p.num("gbw", 1e6);
    let slew = p.num("slew", 1e6);
    let cpole = gain / (two_pi * gbw);
    let ilim = slew * cpole;
    let mut vos = p.num("vos", 0.0);
    if p.has("vos_tc") {
        vos += p.num("vos_tc", 0.0) * 1e-6 * (p.num("temp", 25.0) - p.num("tnom", 25.0));
    }
    let (rail, iq) = (p.num("rail", 0.0), p.num("iq", 1e-3));
    let (rail_hi, rail_lo) = (if p.has("rail_hi") { p.num("rail_hi", rail) } else { rail }, if p.has("rail_lo") { p.num("rail_lo", rail) } else { rail });
    let rail_mid = 0.5 * (rail_hi + rail_lo);
    // datasheet extras (devices/ics.rs OpampX): bias currents, CMRR / PSRR offsets, input range, short-circuit current
    let (ib, ios) = (p.num("ib", 0.0), p.num("ios", 0.0));
    let (ibp, ibn) = (ib + 0.5 * ios, ib - 0.5 * ios);
    let db = |k: &str| if p.has(k) { 10f64.cr_powf(-p.num(k, 0.0) / 20.0) } else { 0.0 };
    let (cm, ps, vs_nom) = (db("cmrr_db"), db("psrr_db"), p.num("vs_nom", 5.0));
    let isc = if p.has("isc") { Some(p.num("isc", f64::INFINITY).max(1e-9)) } else { None };
    let (two, fp2, z2) = crate::devices::ics::opamp_pole2(p, gbw);
    let rout = p.num("rout", 50.0).max(1e-3);
    let rails_internal = p.nets.len() < 5;
    let sd = p.variant.as_deref() == Some("sd") && p.nets.len() >= 6;
    let node = |s: &str| format!("{}_{}", elem(id, 'X').to_ascii_lowercase(), s);
    let (pole, hi, lo, w, vt, io) = (node("pole"), node("hi"), node("lo"), node("w"), node("vt"), node("io"));
    let (inp, inn, outp) = (n(0), n(1), n(2));
    let (vpos, vneg) = if rails_internal { ("15".to_string(), "-15".to_string()) } else { (sp_v(&n(3)), sp_v(&n(4))) };
    out.push_str(&format!("* {id} (opamp): behavioural op-amp, gain {} gbw {} slew {} rail {}\n", num(gain), num(gbw), num(slew), num(rail)));
    // input stage into the pole node
    // the stage's current limit is also the pole node's swing limit (R = 1 ohm): like devices/ics.rs it is raised to
    // 1.05 times the larger supply, so a low gain beside a small slew / gbw still reaches the rails
    let il = format!("max({}, 1.05*max(abs({vpos}), abs({vneg})))", num(ilim));
    let mut vd = format!("{vp} - {vn} + {vos}", vos = num(vos), vp = sp_v(&inp), vn = sp_v(&inn));
    if cm != 0.0 {
        vd.push_str(&format!(" + (0.5*({} + {}) - 0.5*({vpos} + {vneg}))*{}", sp_v(&inp), sp_v(&inn), num(cm)));
    }
    if ps != 0.0 && !rails_internal {
        vd.push_str(&format!(" + ({vpos} - {vneg} - {})*{}", num(vs_nom), num(ps)));
    }
    // the input stage out of its common-mode range: the gain collapses
    let sig = |x: String| sp_sigmoid(&format!("({x})/0.05"));
    let mut gate = String::new();
    let vcm = format!("(0.5*({} + {}))", sp_v(&inp), sp_v(&inn));
    if p.has("icmr_hi") {
        gate.push_str(&format!("*{}", sig(format!("{vpos} - {} - {vcm}", num(p.num("icmr_hi", 0.0))))));
    }
    if p.has("icmr_lo") {
        gate.push_str(&format!("*{}", sig(format!("{vcm} - {vneg} - {}", num(p.num("icmr_lo", 0.0))))));
    }
    out.push_str(&format!("{} 0 {pole} I = (({il})*tanh({g}*({vd})/({il}))){gate}\n", elem(&format!("{id}_drv"), 'B'), g = num(gain)));
    let en = p.num("en", 0.0).abs() * 1e-9;
    if en > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
        // gain times the input noise, as a current into the one-ohm pole node (the engine's noise source)
        let (nz, k) = sp_noise_gen(id, "e", gain * en, out);
        out.push_str(&format!("{} 0 {pole} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), num(k)));
    }
    let inn_d = p.num("inoise", 0.0).abs() * 1e-12;
    if inn_d > 0.0 {
        for (tag, pin) in [("p", &inp), ("n", &inn)] {
            if pin != "0" {
                let (nz, k) = sp_noise_gen(id, &format!("i{tag}"), inn_d, out);
                out.push_str(&format!("{} {pin} 0 {nz} 0 {}\n", elem(&format!("{id}_i{tag}"), 'G'), num(k)));
            }
        }
    }
    out.push_str(&format!("{} {pole} 0 1\n", elem(&format!("{id}_pole"), 'R')));
    out.push_str(&format!("{} {pole} 0 {}\n", elem(&format!("{id}_pole"), 'C'), num(cpole)));
    // output range and its soft clamp
    out.push_str(&format!("{} {hi} 0 V = {vpos} - {r}\n", elem(&format!("{id}_hi"), 'B'), r = num(rail_hi)));
    out.push_str(&format!("{} {lo} 0 V = {vneg} + {r}\n", elem(&format!("{id}_lo"), 'B'), r = num(rail_lo)));
    // anti-windup: strong soft clamp 0.2 V beyond the output range, 10 mV knee
    let s = 0.01;
    let over = format!(
        "{s}*{a} - {s}*{b}",
        s = num(s),
        a = sp_softplus(&format!("(V({pole}) - (V({hi}) + 0.2))/{}", num(s))),
        b = sp_softplus(&format!("((V({lo}) - 0.2) - V({pole}))/{}", num(s)))
    );
    out.push_str(&format!("{} {pole} 0 I = ({il})/{}*({over})\n", elem(&format!("{id}_wnd"), 'B'), num(s)));
    out.push_str(&format!("{} {w} 0 V = min(max(0.5*{r}, 1e-3), 0.02*max(abs(V({hi}) - V({lo})), 0.1))\n", elem(&format!("{id}_w"), 'B'), r = num(rail_mid)));
    // the second pole of the phase margin: a unity-gain buffer of 1 ohm and a capacitor, the output stage follows it
    let pole_o = if two { format!("{}_pole2", elem(id, 'X').to_ascii_lowercase()) } else { pole.clone() };
    if two {
        out.push_str(&format!("{} {pole_o} 0 1\n", elem(&format!("{id}_pole2"), 'R')));
        out.push_str(&format!("{} {pole_o} 0 {}\n", elem(&format!("{id}_pole2"), 'C'), num(1.0 / (2.0 * std::f64::consts::PI * fp2))));
        out.push_str(&format!("{} 0 {pole_o} I = V({pole})\n", elem(&format!("{id}_buf2"), 'B')));
    }
    // sclamp(pole, lo, hi, w): smooth max with lo, smooth min with hi, corner width w limited to a quarter of the span
    let ww = format!("min(V({w}), 0.25*(V({hi}) - V({lo})))");
    // a zero beside the second pole: p/z of the first pole node and the rest of the second drive the output stage
    let pole_o = if two && z2 != 0.0 {
        let mix = node("pole2z");
        out.push_str(&format!("{} {mix} 0 V = {}*V({pole}) + {}*V({pole_o})\n", elem(&format!("{id}_z2"), 'B'), num(z2), num(1.0 - z2)));
        mix
    } else {
        pole_o
    };
    let smax = format!("0.5*(V({pole_o}) + V({lo}) + sqrt((V({pole_o}) - V({lo}))*(V({pole_o}) - V({lo})) + {ww}*{ww}))");
    let smin = format!("0.5*(({smax}) + V({hi}) - sqrt((({smax}) - V({hi}))*(({smax}) - V({hi})) + {ww}*{ww}))");
    out.push_str(&format!("{} {vt} 0 V = (V({hi}) - V({lo})) > 0 ? ({smin}) : 0.5*(V({lo}) + V({hi}))\n", elem(&format!("{id}_vt"), 'B')));
    // output stage: current into the out pin
    let g = if sd { format!("({}*{} + 1e-9)", num(1.0 / rout), sp_sigmoid(&format!("({} - ({vneg} + 0.8))/0.05", sp_v(&n(5))))) } else { num(1.0 / rout) };
    match isc {
        Some(l) => {
            let ior = node("ior");
            out.push_str(&format!("{} {ior} 0 V = {g}*({vo} - V({vt}))\n", elem(&format!("{id}_ior"), 'B'), vo = sp_v(&outp)));
            let x = format!("V({ior})");
            let l = num(l);
            out.push_str(&format!("{} {io} 0 V = ({x})/sqrt(sqrt(1 + (({x})/{l})*(({x})/{l})*(({x})/{l})*(({x})/{l})))\n", elem(&format!("{id}_io"), 'B')));
        }
        None => out.push_str(&format!("{} {io} 0 V = {g}*({vo} - V({vt}))\n", elem(&format!("{id}_io"), 'B'), vo = sp_v(&outp))),
    }
    // input bias currents (into each input pin) and input capacitors to the negative rail
    if ibp != 0.0 && inp != "0" {
        out.push_str(&format!("{} {inp} 0 I = {}\n", elem(&format!("{id}_ibp"), 'B'), num(ibp)));
    }
    if ibn != 0.0 && inn != "0" {
        out.push_str(&format!("{} {inn} 0 I = {}\n", elem(&format!("{id}_ibn"), 'B'), num(ibn)));
    }
    if p.has("cin") && p.num("cin", 0.0) > 0.0 {
        let neg = if rails_internal { "0".to_string() } else { n(4) };
        out.push_str(&format!("{} {inp} {neg} {}\n", elem(&format!("{id}_cip"), 'C'), num(p.num("cin", 0.0))));
        out.push_str(&format!("{} {inn} {neg} {}\n", elem(&format!("{id}_cin"), 'C'), num(p.num("cin", 0.0))));
    }
    if outp != "0" {
        out.push_str(&format!("{} {outp} 0 I = V({io})\n", elem(&format!("{id}_out"), 'B')));
    }
    if !rails_internal {
        // quiescent current while the rails are up, plus the load current from the rail that sources it
        let sp = format!("max(min({} - {} - 0.5, 1), 0)", sp_v(&n(3)), sp_v(&n(4)));
        let pw = format!("(({sp})*({sp})*(3 - 2*({sp})))");
        let up = sp_sourced(&format!("-V({io})"), 1e-6);
        // a rail that is the ground net needs no source: its current goes to ground anyway
        if n(3) != "0" {
            out.push_str(&format!("{} {} 0 I = {}*{pw} + {up}\n", elem(&format!("{id}_vp"), 'B'), n(3), num(iq)));
        }
        if n(4) != "0" {
            let ibx = if ibp + ibn != 0.0 { format!(" - {}", num(ibp + ibn)) } else { String::new() };
            out.push_str(&format!("{} {} 0 I = -({}*{pw} + {up} + V({io})){ibx}\n", elem(&format!("{id}_vn"), 'B'), n(4), num(iq)));
        }
    }
}

/// A white noise generator for ngspice's noise analysis: a 1 kohm resistor on a node of its own (its thermal noise is the
/// only noise ngspice finds in a behavioural netlist); the returned gain turns that node's voltage into `density` (V or A
/// per rtHz) when a controlled source reads it. Returns the node name and the gain (units per volt of the node).
fn sp_noise_gen(id: &str, tag: &str, density: f64, out: &mut String) -> (String, f64) {
    let node = format!("{}_nz{tag}", elem(id, 'X').to_ascii_lowercase());
    out.push_str(&format!("{} {node} 0 1000\n", elem(&format!("{id}_nz{tag}"), 'R')));
    (node, density / (4.0 * crate::noise::K_BOLTZ * crate::noise::T_NOM * 1000.0).sqrt())
}

/// Voltage reference (devices/ics.rs `Vref`): a source `v` (times the temperature factor) behind `rout` between out and
/// gnd, with an output current limit and the buffer loop of a capacitive-load-stable part when the part sets them; the
/// shunt variant (TL431 style: cathode, anode, ref) is the same transconductance curve the live engine uses, with its
/// ref-pin current, headroom, limit and loop poles. Noise (`en`) is not exported: ngspice B sources are noiseless.
fn export_vref(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String) {
    let id = &p.id;
    let tp = 2.0 * std::f64::consts::PI;
    let v = p.num("v", 2.5);
    let (tc, tc2) = (p.num("tc", 0.0), p.num("tc2", 0.0));
    let dt = p.num("temp", 25.0) - p.num("tnom", 25.0);
    let veff = if tc == 0.0 && tc2 == 0.0 { v } else { v * (1.0 + 1e-6 * (tc * dt + tc2 * dt * dt)) };
    // the voltage-against-temperature curve scales it by curve(temp) / curve(tnom) (devices/ics.rs Vref::read)
    let veff = match crate::devices::curve::Curve::read(p, "vt_curve") {
        Some(c) => {
            let (a, b) = (c.at(p.num("temp", 25.0)), c.at(p.num("tnom", 25.0)));
            if b != 0.0 && a.is_finite() && b.is_finite() { veff * (a / b) } else { veff }
        }
        None => veff,
    };
    let ilim = if p.has("ilim") { Some(p.num("ilim", f64::INFINITY).max(1e-12)) } else { None };
    let limit = |x: &str, l: f64| format!("({x})/sqrt(sqrt(1 + (({x})/{l})*(({x})/{l})*(({x})/{l})*(({x})/{l})))", l = num(l));
    if p.variant.as_deref() == Some("shunt") {
        let (k, a, r) = (n(0), n(1), n(2));
        let gm = if p.has("zka") { 1.0 / p.num("zka", 0.02).max(1e-9) } else { 50.0 };
        let vkmin = p.num("vkmin", 1.0);
        let iref = p.num("iref", 0.0);
        let w = format!("V({r}) - {a} - {}", num(veff), a = sp_v(&a));
        let base = if p.has("fgm") {
            // the gain stage's two poles: unity-gain buffers of 1 ohm and a capacitor each, referred to the anode
            let (fgm, fp2) = (p.num("fgm", 1e6).max(1.0), p.num("fp2", 1e7).max(1.0));
            let (p1, p2) = (format!("{}_p1", elem(id, 'X').to_ascii_lowercase()), format!("{}_p2", elem(id, 'X').to_ascii_lowercase()));
            out.push_str(&format!("{} {p1} {a} 1\n", elem(&format!("{id}_p1"), 'R')));
            out.push_str(&format!("{} {p1} {a} {}\n", elem(&format!("{id}_p1"), 'C'), num(1.0 / (tp * fgm))));
            out.push_str(&format!("{} {a} {p1} I = {w}\n", elem(&format!("{id}_w1"), 'B')));
            out.push_str(&format!("{} {p2} {a} 1\n", elem(&format!("{id}_p2"), 'R')));
            out.push_str(&format!("{} {p2} {a} {}\n", elem(&format!("{id}_p2"), 'C'), num(1.0 / (tp * fp2))));
            out.push_str(&format!("{} {a} {p2} I = V({p1}) - {va}\n", elem(&format!("{id}_w2"), 'B'), va = sp_v(&a)));
            format!("{}*(V({p2}) - {a})", num(gm), a = sp_v(&a))
        } else {
            format!("{}*({w})", num(gm))
        };
        let (vk, va) = (sp_v(&k), sp_v(&a));
        let head = sp_sigmoid(&format!("({vk} - {va} - {})/0.1", num(vkmin)));
        let rev = format!("1e-12*({} - 1)", sp_exp_capped(&format!("({va} - {vk})/0.0259"), 80.0));
        let mut ika = format!("{}*{head}", sp_pos(&base, p.num("ikmin", 1e-5).max(1e-12)));
        if let Some(l) = ilim {
            ika = limit(&ika, l);
        }
        // the element's nodes are the net names, the expression reads V(net) (ngspice's ground is plain 0)
        out.push_str(&format!("{} {k} {a} I = {ika} + 1e-9*({vk} - {va}) - {rev}\n", elem(&format!("{id}_k"), 'B')));
        if iref != 0.0 {
            out.push_str(&format!("{} {r} {a} I = {}\n", elem(&format!("{id}_r"), 'B'), num(iref)));
        }
    } else if p.has("fu") {
        let rout = p.num("rout", 0.1).max(1e-6);
        let rol = p.num("rol", 100.0).max(rout * 1.0001);
        let a0 = (rol / rout - 1.0).max(1e-3);
        let fu = p.num("fu", 1e6).max(1.0);
        let (fp1, fp2) = (fu / a0, p.num("fp2", 10.0 * fu).max(1.0));
        let (o, g) = (n(0), n(1));
        let base = elem(id, 'X').to_ascii_lowercase();
        let (p1, p2, raw) = (format!("{base}_p1"), format!("{base}_p2"), format!("{base}_raw"));
        out.push_str(&format!("* {id} (vref): series reference with its buffer loop, a0 {} fu {} Hz second pole {} Hz open-loop output {} ohm\n", num(a0), num(fu), num(fp2), num(rol)));
        out.push_str(&format!("{} {p1} {g} 1\n", elem(&format!("{id}_p1"), 'R')));
        out.push_str(&format!("{} {p1} {g} {}\n", elem(&format!("{id}_p1"), 'C'), num(1.0 / (tp * fp1))));
        out.push_str(&format!("{} {g} {p1} I = {a0}*({vs}*(1 + 1/{a0}) - ({vo} - {vg}))\n", elem(&format!("{id}_w1"), 'B'), a0 = num(a0), vs = num(veff), vo = sp_v(&o), vg = sp_v(&g)));
        let en = p.num("en", 0.0).abs() * 1e-9;
        if en > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            // the error amplifier's input noise as a current into pole 1 (the engine's noise source)
            let (nz, k) = sp_noise_gen(id, "e", en * a0, out);
            out.push_str(&format!("{} {g} {p1} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), num(k)));
        }
        out.push_str(&format!("{} {p2} {g} 1\n", elem(&format!("{id}_p2"), 'R')));
        out.push_str(&format!("{} {p2} {g} {}\n", elem(&format!("{id}_p2"), 'C'), num(1.0 / (tp * fp2))));
        out.push_str(&format!("{} {g} {p2} I = V({p1}) - {vg}\n", elem(&format!("{id}_w2"), 'B'), vg = sp_v(&g)));
        let x = format!("(V({p2}) - {vo})/{rol}", vo = sp_v(&o), rol = num(rol));
        let x = match ilim {
            Some(l) => {
                out.push_str(&format!("{} {raw} 0 V = {x}\n", elem(&format!("{id}_raw"), 'B')));
                limit(&format!("V({raw})"), l)
            }
            None => x,
        };
        out.push_str(&format!("{} {g} {o} I = {x}\n", elem(&format!("{id}_out"), 'B')));
    } else if let Some(l) = ilim {
        let (o, g) = (n(0), n(1));
        let raw = format!("{}_raw", elem(id, 'X').to_ascii_lowercase());
        out.push_str(&format!("{} {raw} 0 V = ({} - ({} - {}))/{}\n", elem(&format!("{id}_raw"), 'B'), num(veff), sp_v(&o), sp_v(&g), num(p.num("rout", 0.1).max(1e-6))));
        out.push_str(&format!("{} {g} {o} I = {}\n", elem(&format!("{id}_out"), 'B'), limit(&format!("V({raw})"), l)));
        let en = p.num("en", 0.0).abs() * 1e-9;
        if en > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            let (nz, k) = sp_noise_gen(id, "e", en / p.num("rout", 0.1).max(1e-6), out);
            out.push_str(&format!("{} {g} {o} {nz} 0 {}\n", elem(&format!("{id}_en"), 'G'), num(k)));
        }
    } else {
        let mid = format!("{}_int", elem(id, 'X').to_ascii_lowercase());
        let en = p.num("en", 0.0).abs() * 1e-9;
        if en > 0.0 && p.num("en_fc", 0.0) <= 0.0 {
            // white output noise: a controlled source in series with the reference, driven by a noisy resistor
            let mid0 = format!("{}_int0", elem(id, 'X').to_ascii_lowercase());
            out.push_str(&format!("{} {mid0} {} DC {}\n", elem(&format!("{id}_ref"), 'V'), n(1), num(veff)));
            let (nz, k) = sp_noise_gen(id, "e", en, out);
            out.push_str(&format!("{} {mid} {mid0} {nz} 0 {}\n", elem(&format!("{id}_en"), 'E'), num(k)));
        } else {
            out.push_str(&format!("{} {mid} {} DC {}\n", elem(&format!("{id}_ref"), 'V'), n(1), num(veff)));
        }
        out.push_str(&format!("{} {} {mid} {}\n", elem(&format!("{id}_out"), 'R'), n(0), num(p.num("rout", 0.1).max(1e-6))));
    }
}

/// The engine's `Edge` (a smoothstep over `tr` from wherever it is) on a 0..1 logic node `x`: a slew-limited follower
/// (1 pF charged at 1/tr volts per second outside a 0.1 % band, so every change of `x` ramps linearly over tr) and the
/// smoothstep of the follower. Returns the expression of the shaped 0..1 value.
fn edge_shape(out: &mut String, id: &str, tag: &str, x: &str, tr: f64) -> String {
    let f = format!("{}_e{tag}", elem(id, 'X').to_ascii_lowercase());
    out.push_str(&format!("{} 0 {f} I = {}*min(max((V({x}) - V({f}))/1e-3, -1), 1)\n", elem(&format!("{id}_e{tag}"), 'B'), num(1e-12 / tr)));
    out.push_str(&format!("{} {f} 0 1e-12\n", elem(&format!("{id}_e{tag}"), 'C')));
    let u = format!("min(max(V({f}),0),1)");
    format!("{u}*{u}*(3-2*{u})")
}

/// PWM generator (devices/mixed.rs `PwmGen`): a sawtooth from `vramp_lo` to `vramp_hi` at `freq` (a PULSE source whose
/// flyback takes tr / 1000, so ngspice lands a step on every period start) compared with the control input gives the
/// logic level (high while the control is above the ramp, below it when the ramp runs downwards: the engine's
/// phase < duty), shaped by the engine's edge of `tr` (`edge_shape`), `vhi` behind `rout`. Beta W1-06: the flyback was
/// `tr` long and ended at the period start, so the output rose about 7 ns before the engine's.
fn export_pwmgen(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String) {
    let id = &comment_text(&p.id);
    let freq = p.num("freq", 1e5).max(1e-3);
    let (lo, hi) = (p.num("vramp_lo", 0.0), p.num("vramp_hi", 1.0));
    let (vhi, rout) = (p.num("vhi", 5.0), p.num("rout", 10.0).max(1e-6));
    let tr = p.num("tr", 1e-8).max(1e-12);
    let per = 1.0 / freq;
    let base = elem(id, 'X').to_ascii_lowercase();
    let (saw, lvl, mid) = (format!("{base}_saw"), format!("{base}_lvl"), format!("{base}_int"));
    let span = hi - lo;
    let sign = if span < 0.0 { -1.0 } else { 1.0 };
    let band = span.abs().max(1e-9) * 1e-6;
    let tf = (1e-3 * tr).min(1e-3 * per);
    let gnd = n(2);
    let gnd_term = if gnd == "0" { String::new() } else { format!(" - V({gnd})") };
    out.push_str(&format!("* {id} (pwmgen): sawtooth {} to {} at {} Hz against the control input\n", num(lo), num(hi), num(freq)));
    out.push_str(&format!("{} {saw} 0 DC {} PULSE({} {} 0 {} {} 0 {})\n", elem(&format!("{id}_saw"), 'V'), num(lo), num(lo), num(hi), num(per - tf), num(tf), num(per)));
    out.push_str(&format!("{} {lvl} 0 V = min(max({}*({}{gnd_term} - V({saw}))/{}, 0), 1)\n", elem(&format!("{id}_lvl"), 'B'), num(sign), sp_v(&n(0)), num(band)));
    let e = edge_shape(out, id, "", &lvl, tr);
    out.push_str(&format!("{} {mid} {gnd} V = {}*{e}\n", elem(&format!("{id}_pwm"), 'B'), num(vhi)));
    out.push_str(&format!("{} {} {mid} {}\n", elem(&format!("{id}_out"), 'R'), n(1), num(rout)));
}

/// Dead-time generator (devices/blocks.rs `Deadtime`): a Schmitt input (voltage-controlled switch with the same
/// thresholds) gives the state s; outA = vhi * min(s, s delayed by td) and outB = vhi * min(1 - s, 1 - s delayed), so
/// every rising edge waits `td` and every falling edge is immediate, as in the live engine. The delay is an ideal
/// matched transmission line, the edges are the engine's (`edge_shape`: a smoothstep over `tr`), and each output sits
/// behind `rout`.
fn export_deadtime(p: &Part, n: &dyn Fn(usize) -> String, out: &mut String, models: &mut String) {
    let id = &comment_text(&p.id);
    let vhi = p.num("vhi", 5.0);
    let vth = p.num("vth", 0.5 * vhi);
    let hyst = p.num("hyst", 0.02 * vhi.abs()).max(0.0);
    let rout = p.num("rout", 50.0).max(1e-6);
    let tr = p.num("tr", 1e-8).max(1e-12);
    let td = p.num("td", 1e-7).max(0.0);
    let base = elem(id, 'X').to_ascii_lowercase();
    let node = |s: &str| format!("{base}_{s}");
    let (vs, st, sd, gnd) = (node("vs"), node("s"), node("sd"), n(3));
    let mname = format!("SW_{}", elem(id, 'S'));
    out.push_str(&format!("* {id} (deadtime): Schmitt input, outA/outB complementary with {} dead time\n", num(td)));
    out.push_str(&format!("{} {} {gnd} 1e9\n", elem(&format!("{id}_in"), 'R'), n(0)));
    out.push_str(&format!("{} {vs} 0 DC 1\n", elem(&format!("{id}_vs"), 'V')));
    out.push_str(&format!("{} {vs} {st} {} {gnd} {mname}\n", elem(&format!("{id}_sw"), 'S'), n(0)));
    out.push_str(&format!("{} {st} 0 1e3\n", elem(&format!("{id}_pd"), 'R')));
    models.push_str(&format!(".model {mname} SW(VT={} VH={} RON=1e-3 ROFF=1e12)\n", num(vth), num((0.5 * hyst).max(1e-9))));
    let delayed = if td > 0.0 {
        out.push_str(&format!("{} {st} 0 {sd} 0 Z0=1e3 TD={}\n", elem(&format!("{id}_dly"), 'T'), num(td)));
        out.push_str(&format!("{} {sd} 0 1e3\n", elem(&format!("{id}_ld"), 'R')));
        sd
    } else {
        st.clone()
    };
    for (tag, pin, expr) in [("a", 1, format!("min(V({st}), V({delayed}))")), ("b", 2, format!("min(1 - V({st}), 1 - V({delayed}))"))] {
        let (t, o) = (node(&format!("t{tag}")), node(&format!("o{tag}")));
        out.push_str(&format!("{} {t} 0 V = {expr}\n", elem(&format!("{id}_t{tag}"), 'B')));
        let e = edge_shape(out, id, tag, &t, tr);
        out.push_str(&format!("{} {o} {gnd} V = {}*{e}\n", elem(&format!("{id}_o{tag}"), 'B'), num(vhi)));
        out.push_str(&format!("{} {} {o} {}\n", elem(&format!("{id}_r{tag}"), 'R'), n(pin), num(rout)));
    }
}


/// The PWL list (and its repeat time) of a pulse whose `delay` is negative, i.e. that is part-way through its period
/// at t = 0: the rest of the first period, then full periods from `r` on. Same values as `Wave::Pulse::value`.
pub(crate) fn shifted_pulse_pwl(v1: f64, v2: f64, delay: f64, rise: f64, fall: f64, width: f64, period: f64) -> (Vec<(f64, f64)>, f64) {
    use crate::devices::sources::Wave;
    let w = Wave::Pulse { v1, v2, delay, rise, fall, width, period };
    let s0 = (-delay).rem_euclid(period);
    let r = if s0 == 0.0 { 0.0 } else { period - s0 };
    let corners = [rise, rise + width, rise + width + fall, period];
    let mut times = vec![0.0];
    if s0 > 0.0 {
        // corners of the first (partial) period; its end, at period - s0, is r
        times.extend(corners.iter().filter(|&&c| c > s0).map(|&c| c - s0));
    }
    times.extend(corners.iter().map(|&c| r + c));
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for t in times {
        if pts.last().map_or(true, |p| t > p.0) {
            pts.push((t, w.value(t)));
        }
    }
    // the repeat section r .. last point is one whole period
    (pts, r)
}

/// The expression in `time` of an SFFM or AM source, None for every other waveform.
fn behavioural_wave(p: &Part) -> Option<String> {
    use crate::devices::sources::Wave;
    match Wave::from_part(p) {
        Wave::Sffm { vo, va, fc, mdi, fs } => Some(format!("{}+{}*sin(2*pi*{}*time+{}*sin(2*pi*{}*time))", num(vo), num(va), num(fc), num(mdi), num(fs))),
        Wave::Am { va, oc, fm, fc, td } => Some(format!("u(time-{td})*{va}*({oc}+sin(2*pi*{fm}*(time-{td})))*sin(2*pi*{fc}*(time-{td}))", td = num(td), va = num(va), oc = num(oc), fm = num(fm), fc = num(fc))),
        _ => None,
    }
}

/// ` AC mag phase` of the source an AC analysis sweeps (` AC 1` at the defaults), "" for every other source.
fn ac_spec(p: &Part, ac_on: bool) -> String {
    if !ac_on {
        String::new()
    } else if p.num("ac_mag", 1.0) == 1.0 && p.num("ac_phase", 0.0) == 0.0 {
        " AC 1".to_string()
    } else {
        format!(" AC {} {}", num(p.num("ac_mag", 1.0)), num(p.num("ac_phase", 0.0)))
    }
}

fn source_spec(p: &Part, ac_on: bool) -> String {
    use crate::devices::sources::Wave;
    let ac = ac_spec(p, ac_on);
    let ac = ac.as_str();
    match Wave::from_part(p) {
        Wave::Dc(v) => format!("DC {}{}", num(v), ac),
        Wave::Sin { amp, freq, offset, phase, delay, theta } => {
            // SPICE wants TD >= 0: a negative delay (a phase-shifted function generator) is a phase
            let (td, phase) = if delay < 0.0 { (0.0, (phase - 360.0 * freq * delay).rem_euclid(360.0)) } else { (delay, phase) };
            if freq == 0.0 {
                // ngspice reads SIN FREQ 0 as "not given" and runs 1 / TSTOP; the engine's 0 Hz sine is the constant
                // offset + amp sin(phase), decaying towards the offset with theta (an EXP from td)
                let v0 = offset + amp * (phase.to_radians()).cr_sin();
                return if theta == 0.0 || v0 == offset {
                    format!("DC {}{}", num(v0), ac)
                } else {
                    format!("DC {}{} EXP({} {} {} {} 1e30 1)", num(v0), ac, num(v0), num(offset), num(td), num(1.0 / theta))
                };
            }
            format!("DC {}{} SIN({} {} {} {} {} {})", num(offset + amp * (phase.to_radians()).cr_sin()), ac, num(offset), num(amp), num(freq), num(td), num(theta), num(phase))
        }
        Wave::Pulse { v1, v2, delay, rise, fall, width, period } => {
            // SPICE wants TD >= 0, and a PULSE holds v1 until TD. A phase-shifted function generator (negative delay)
            // is already part-way through its period at t = 0, so it is written as the PWL of that first partial
            // period followed by a repeated full period (a PULSE with a shifted TD differs from it for t < TD)
            if delay < 0.0 && period > 0.0 && rise + width + fall <= period {
                let (pts, r) = shifted_pulse_pwl(v1, v2, delay, rise, fall, width, period);
                let s: Vec<String> = pts.iter().map(|(t, v)| format!("{} {}", num(*t), num(*v))).collect();
                return format!("DC {}{} PWL({}) r={}", num(pts[0].1), ac, s.join(" "), num(r));
            }
            let delay = if delay < 0.0 { delay.rem_euclid(period) } else { delay };
            format!("DC {}{} PULSE({} {} {} {} {} {} {})", num(v1), ac, num(v1), num(v2), num(delay), num(rise), num(fall), num(width), num(period))
        }
        Wave::Exp { v1, v2, td1, tau1, td2, tau2 } => format!("DC {}{} EXP({} {} {} {} {} {})", num(v1), ac, num(v1), num(v2), num(td1), num(tau1), num(td2), num(tau2)),
        Wave::Sffm { vo, va, fc, mdi, fs } => format!("DC {}{} SFFM({} {} {} {} {})", num(vo), ac, num(vo), num(va), num(fc), num(mdi), num(fs)),
        Wave::Am { va, oc, fm, fc, td } => format!("DC 0{} AM({} {} {} {} {})", ac, num(va), num(oc), num(fm), num(fc), num(td)),
        Wave::Pwl { pts, td, rep } => {
            let s: Vec<String> = pts.iter().map(|(t, v)| format!("{} {}", num(*t), num(*v))).collect();
            let r = rep.map_or(String::new(), |r| format!(" r={}", num(r)));
            let d = if td != 0.0 { format!(" td={}", num(td)) } else { String::new() };
            format!("DC {}{} PWL({}){}{}", num(pts[0].1), ac, s.join(" "), r, d)
        }
    }
}

#[cfg(test)]
mod tests {
    /// V14: a BSIM3v3 MOSFET went to Simulate as a level 1 card with BSIM3's VTH0 and TOX in it. It keeps its own card, on the
    /// level number that is BSIM3v3 in every mode of ngspice, and its bulk pin.
    #[test]
    fn exports_a_bsim3_mosfet_on_its_own_card() {
        let json = r#"{"bsc":1,"name":"t","parts":[
          {"id":"M1","type":"pmos","pins":[[1,0],[0,2],[1,4],[2,2]],"p":{"level":8,"vth0":-0.45,"tox":4.1e-9,"u0":118,"w":2e-6,"l":1.8e-7}},
          {"id":"G","type":"gnd","pins":[[1,4]]}],"wires":[],"labels":[]}"#;
        let t = crate::export::to_spice(&crate::parse(json).unwrap()).to_ascii_lowercase();
        let m = t.lines().find(|l| l.starts_with(".model mb_")).unwrap_or_else(|| panic!("no BSIM3 card in\n{t}"));
        assert!(m.contains("pmos(level=49 ") && m.contains("vth0=-") && m.contains("u0="), "{m}");
        let i = t.lines().find(|l| l.starts_with("m1 ")).unwrap();
        assert!(i.contains("w=") && i.contains("l=") && i.split_whitespace().nth(5).is_some_and(|x| x.starts_with("mb_")), "{i}");
        assert!(!t.contains("level=1 "), "{t}");
    }

    /// Hunt HC (0.7.0): a chemistry battery was exported as the default 3.7 V behind `r` for every chemistry. It is the
    /// open-circuit voltage at its own state of charge (lifepo4 at 80 %: 3.33 V, three lipo cells at 50 %: 3 x 3.79 V), behind
    /// `r` and the `r1` || `c1` network; a plain battery stays `v` behind `r`.
    #[test]
    fn exports_a_chemistry_battery_at_its_own_voltage() {
        let deck = |v: &str, p: &str| {
            let json = format!(r#"{{"bsc":1,"name":"t","parts":[
              {{"id":"B1","type":"battery"{v},"pins":[[0,0],[0,4]],"p":{{{p}}}}},
              {{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{{"r":10}}}},
              {{"id":"G","type":"gnd","pins":[[0,4]]}},{{"id":"G2","type":"gnd","pins":[[4,0]]}}],
              "wires":[],"labels":[]}}"#);
            crate::export::to_spice(&crate::parse(&json).unwrap())
        };
        let s = deck(r#","variant":"lifepo4""#, "");
        assert!(s.contains("VB1 VB1_int 0 DC 3.33e0"), "{s}");
        assert!(s.contains("RB1_P ") && s.contains("CB1_P ") && s.contains("RB1_R VB1_pol VB1_int 5e-2"), "{s}");
        let s = deck(r#","variant":"lipo_pack""#, r#""soc":0.5"#);
        assert!(s.contains("DC 1.137"), "{s}"); // 3 cells x 3.79 V at 50 %
        // a coin cell has 15 ohm inside by default (engine: `r` 15)
        assert!(deck(r#","variant":"coin""#, "").contains("RB1_R VB1_pol VB1_int 1.5e1"), "coin r");
        // `v` set pins the voltage, as in the engine
        assert!(deck(r#","variant":"nimh""#, r#""v":1.5"#).contains("DC 1.5e0"));
        // no variant: v behind r, nothing else
        let s = deck("", r#""v":3.7"#);
        assert!(s.contains("VB1 VB1_int 0 DC 3.7e0") && !s.contains("RB1_P"), "{s}");
    }
    /// HG-1: a 0 Hz sine is the engine's constant offset + amp sin(phase); ngspice would read SIN FREQ 0 as 1 / TSTOP.
    #[test]
    fn zero_hz_sine_exports_as_its_constant() {
        let deck = |p: &str| {
            let json = format!(r#"{{"bsc":1,"name":"t","parts":[
              {{"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{{{p}}}}},
              {{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{{"r":10}}}},
              {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[],"labels":[]}}"#);
            crate::export::to_spice(&crate::parse(&json).unwrap())
        };
        let s = deck(r#""amp":1,"freq":0"#);
        assert!(s.contains("V1 N_0_0 0 DC 0\n"), "{s}");
        let s = deck(r#""amp":2,"freq":0,"phase":90,"offset":0.5"#);
        assert!(s.contains("V1 N_0_0 0 DC 2.5e0\n"), "{s}");
        let s = deck(r#""amp":2,"freq":0,"phase":90,"theta":1000,"delay":1e-3"#);
        assert!(s.contains("V1 N_0_0 0 DC 2e0 EXP(2e0 0 1e-3 1e-3 1e30 1)"), "{s}");
        // a sine with a frequency is unchanged
        assert!(deck(r#""amp":1,"freq":1000"#).contains("V1 N_0_0 0 DC 0 SIN(0 1e0 1e3 0 0 0)"));
    }
    /// HG-3: a bidirectional TVS is exported as the engine's symmetric clamp (B source + cj0), not as a one-way zener.
    #[test]
    fn bidirectional_tvs_exports_its_symmetric_clamp() {
        let json = r#"{"bsc":1,"name":"t","parts":[
          {"id":"D1","type":"diode","variant":"tvs_bi","pins":[[0,0],[0,4]],"p":{"bv":6.8,"rdyn":0.5,"cj0":1e-10}},
          {"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":10}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#;
        let s = crate::export::to_spice(&crate::parse(json).unwrap());
        assert!(!s.contains(".model DM_D1"), "{s}");
        assert!(s.contains("BD1 N_0_0 0 I = ") && s.contains("6.8e0") && s.contains("/5e-1 + 1e-12*"), "{s}");
        assert!(s.contains("CD1_CJ N_0_0 0 1e-10"), "{s}");
    }
    #[test]
    fn exports_exact_devices() {
        let json = r#"{"bsc":1,"name":"t","parts":[
          {"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":1,"freq":1000}},
          {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
          {"id":"D1","type":"diode","pins":[[4,0],[4,4]],"p":{"bv":5.1}},
          {"id":"I1","type":"idc","pins":[[4,0],[4,4]],"p":{"i":1e-3}},
          {"id":"U1","type":"opamp","pins":[[4,0],[4,4],[6,0]]},
          {"id":"G","type":"gnd","pins":[[0,4]]}],
          "wires":[[0,4,4,4]],"labels":[{"name":"OUT","at":[4,0]}]}"#;
        let c = crate::parse(json).unwrap();
        let s = crate::export::to_spice_deck(&c, &[".op"]);
        assert!(s.contains("R1 N_0_0 OUT 1e3"), "{s}");
        assert!(s.contains("V1 N_0_0 0 DC 0 SIN(0 1e0 1e3 0 0 0)"), "{s}");
        assert!(s.contains("D1 OUT 0 DM_D1"), "{s}");
        assert!(s.contains("BV=5.1e0"), "{s}");
        assert!(s.contains("I1 0 OUT DC 1e-3"), "{s}");
        assert!(s.contains("BU1_DRV"), "{s}");
        assert!(s.trim_end().ends_with(".end"));
    }
    /// The analog-pwm-loop parts (op-amp, voltage reference, PWM generator) and the dead-time block used to be
    /// comments in the deck ("approximate-class model, not exported"), so a vendor model driven from them floated.
    #[test]
    fn exports_the_igbt_and_a_p_channel_vdmos_with_rb_and_bv() {
        let json = r#"{"bsc":1,"name":"t","parts":[
          {"id":"Q1","type":"igbt","pins":[[0,0],[2,2],[0,4]],"p":{"vth":5,"kp":1,"cgs":9e-10,"cgd":2e-10}},
          {"id":"M1","type":"pmos","variant":"power","pins":[[6,0],[4,2],[6,4]],"p":{"vdmos":1,"rb":0.01,"bv":60}},
          {"id":"M2","type":"nmos","variant":"power","pins":[[10,0],[8,2],[10,4]],"p":{"vdmos":1,"rb":0.01,"bv":60}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],
          "wires":[],"labels":[{"name":"C","at":[0,0]}]}"#;
        let c = crate::parse(json).unwrap();
        let s = crate::export::to_spice_deck(&c, &[".op"]);
        // the IGBT as the engine builds it: collector diode to an inner node, then the level-1 NMOS and its gate caps
        assert!(!s.contains("not exported"), "{s}");
        assert!(s.contains("DQ1_C C Q1_ci DC_MQ1") && s.contains("MQ1 Q1_ci ") && s.contains("CQ1_GD ") && s.contains(".model MM_MQ1 NMOS(LEVEL=1 VTO=5e0 KP=1e0"), "{s}");
        // the P-channel VDMOS with RB and BV: its body diode is a D element (anode on the drain), none left in the card
        assert!(s.contains("DM1_BODY ") && s.contains(".model DB_M1 D(IS=1e-14") && s.contains("RS=1e-2") && s.contains("BV=6e1"), "{s}");
        let card = s.lines().find(|l| l.starts_with(".model MV_M1 ")).unwrap();
        assert!(card.contains("RB=0") && card.contains("CJO=0") && !card.contains(" BV="), "{card}");
        // the N-channel one runs in ngspice as it is
        assert!(!s.contains("DM2_BODY") && s.lines().find(|l| l.starts_with(".model MV_M2 ")).unwrap().contains("BV=6e1"), "{s}");
    }

    #[test]
    fn exports_behavioural_blocks_for_ngspice() {
        let json = r#"{"bsc":1,"name":"loop","parts":[
          {"id":"V5","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
          {"id":"U1","type":"opamp","variant":"5pin","pins":[[4,0],[4,4],[6,0],[8,0],[8,4]],"p":{"gain":1e5,"gbw":1e6,"slew":5e5,"rail":0.1}},
          {"id":"VR","type":"vref","pins":[[10,0],[10,4]],"p":{"v":1.25,"rout":0.1}},
          {"id":"U2","type":"pwmgen","pins":[[12,0],[14,0],[12,4]],"p":{"freq":1e5,"vramp_lo":0,"vramp_hi":3,"vhi":3.3,"rout":10}},
          {"id":"U3","type":"deadtime","pins":[[16,0],[18,0],[18,4],[16,4]],"p":{"td":2e-7,"vhi":5}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],
          "wires":[],"labels":[]}"#;
        let c = crate::parse(json).unwrap();
        let s = crate::export::to_spice_deck(&c, &[".op"]);
        assert!(!s.contains("not exported"), "{s}");
        // op-amp: slew-limited tanh drive into the pole node with the gain-bandwidth capacitor, rail-limited output
        assert!(s.contains("BU1_DRV 0 xu1_pole I = ") && s.contains("tanh(") && s.contains("CU1_POLE xu1_pole 0 "), "{s}");
        assert!(s.contains("BU1_VT ") && s.contains("BU1_OUT "), "{s}");
        // reference: a source behind rout
        assert!(s.contains("VR_REF xvr_int ") && s.contains("RVR_OUT "), "{s}");
        // pwm generator: a sawtooth PULSE source at the frequency, a comparator B source, the output resistor
        assert!(s.contains("VU2_SAW xu2_saw 0 DC 0 PULSE(0 3e0 0 ") && s.contains("1e-5)"), "{s}");
        assert!(s.contains("BU2_PWM xu2_int ") && s.contains("RU2_OUT "), "{s}");
        // dead time: Schmitt switch, delay line of td, complementary outputs
        assert!(s.contains("SU3_SW ") && s.contains("TU3_DLY ") && s.contains("TD=2e-7"), "{s}");
        assert!(s.contains("BU3_TA ") && s.contains("BU3_TB ") && s.contains(".model SW_SU3 SW("), "{s}");
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    fn deck(a: &str, b: &str) -> (Circuit, String) {
        let doc = serde_json::json!({"bsc": 1, "name": "t", "parts": [
            {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 8]], "p": {"v": 10}},
            {"id": a, "type": "res", "pins": [[0, 0], [4, 0]], "p": {"r": 1000}},
            {"id": b, "type": "res", "pins": [[4, 0], [0, 8]], "p": {"r": 3000}},
            {"id": "G", "type": "gnd", "pins": [[0, 8]]}], "wires": [], "labels": []});
        let c = crate::load(&doc.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        let s = to_spice(&c);
        (c, s)
    }

    /// Each pair wrote two cards of one name, and ngspice stopped with "device already exists".
    #[test]
    fn ids_that_clean_up_to_one_name_get_their_own_cards() {
        for (a, b, second) in [("R1", "r1", "R1_2"), ("R-1", "R_1", "R_1_2"), ("R1", "1", "R1_2"), ("S1/R1", "S1_R1", "RS1_R1_2"), ("R 1", "R_1", "R_1_2")] {
            let (c, s) = deck(a, b);
            let names = card_names(&s);
            let mut u = names.clone();
            u.sort();
            u.dedup();
            assert_eq!(u.len(), names.len(), "{a} {b}: {s}");
            assert!(s.lines().any(|l| l.starts_with(&format!("{second} "))), "{a} {b}: {s}");
            assert_eq!(spice_ids(&c)[1], a, "the first part keeps its id");
            assert_ne!(spice_id(&c, b), b);
        }
        // a third of the same name, and a name already taken by a renamed part
        let doc = serde_json::json!({"bsc": 1, "name": "t", "parts": [
            {"id": "R1", "type": "res", "pins": [[0, 0], [4, 0]], "p": {"r": 1}},
            {"id": "r1", "type": "res", "pins": [[4, 0], [8, 0]], "p": {"r": 2}},
            {"id": "R-1", "type": "res", "pins": [[8, 0], [12, 0]], "p": {"r": 3}},
            {"id": "1", "type": "res", "pins": [[12, 0], [0, 0]], "p": {"r": 4}},
            {"id": "G", "type": "gnd", "pins": [[0, 0]]}], "wires": [], "labels": []});
        let c = crate::load(&doc.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        assert_eq!(spice_ids(&c)[..4], ["R1", "r1_2", "R-1", "1_3"], "{}", to_spice(&c));
        // the same id under another letter is no collision, and an AC source stays the source after a rename
        let (c, s) = deck("R1", "C1");
        assert!(spice_ids(&c).iter().zip(&c.parts).all(|(i, p)| *i == p.id), "{s}");
    }

    #[test]
    fn card_names_skip_comments_and_subcircuit_bodies() {
        let n = card_names("* c\nR1 a b 1\n+ x\n.model DX D()\n.subckt S a\nR1 a 0 1\n.ends\n.tran 1 2\nV1 a 0 1\n");
        assert_eq!(n, ["r1", ".model dx", ".subckt s", "v1"]);
    }
}

#[cfg(test)]
mod injection_tests {
    use super::*;

    /// A line break in a circuit's name or a part's id must not start a card: `.control` runs commands in ngspice.
    #[test]
    fn names_and_ids_stay_on_their_comment_line() {
        let bad = "x\n.control\nshell calc\n.endc\n";
        let doc = serde_json::json!({"bsc": 1, "name": bad, "parts": [
            {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": {"v": 1}},
            {"id": format!("U{bad}"), "type": "pwmgen", "pins": [[0, 0], [8, 0], [0, 4]], "p": {}},
            {"id": "G", "type": "gnd", "pins": [[0, 4]]}], "wires": [], "labels": []});
        let c = crate::load(&doc.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        let deck = to_spice(&c);
        assert!(deck.lines().next().is_some_and(|l| l.starts_with("* x .control shell calc .endc")), "{deck}");
        assert!(!deck.lines().any(|l| l.trim().eq_ignore_ascii_case(".control") || l.trim() == "shell calc"), "{deck}");
    }
}

#[cfg(test)]
mod shifted_pulse_tests {
    use super::*;
    use crate::devices::sources::Wave;

    /// A phase-shifted function generator is part-way through its period at t = 0; the exported PWL (first partial
    /// period, then the repeated full one) must have the engine's value at every time (a PULSE with a shifted TD
    /// held v1 until TD instead).
    #[test]
    fn shifted_pulse_pwl_matches_the_engine_wave() {
        let cases = [
            // triangle advanced by 232 degrees of 10 us: the tail of the period is mid-ramp
            (0.0, 2.86, -(1.0 - 232.87 / 360.0) * 1e-5 + 1e-5 - 1e-5, 1.46e-7, 1e-5 - 1.46e-7, 0.0, 1e-5),
            (-1.0, 3.0, -2.5e-6, 1e-7, 2e-7, 4e-6, 1e-5),
            (0.0, 5.0, -9.99e-6, 1e-9, 1e-9, 5e-6, 1e-5),
            (0.0, 5.0, -1e-5, 1e-9, 1e-9, 5e-6, 1e-5),
            (0.0, 5.0, -3.2e-5, 2e-6, 1e-6, 3e-6, 1e-5),
        ];
        for (v1, v2, delay, rise, fall, width, period) in cases {
            let w = Wave::Pulse { v1, v2, delay, rise, fall, width, period };
            let (pts, r) = shifted_pulse_pwl(v1, v2, delay, rise, fall, width, period);
            let pw = Wave::Pwl { pts, td: 0.0, rep: Some(r) };
            let mut worst = 0.0f64;
            for k in 0..4000 {
                let t = k as f64 * 2.5e-8;
                worst = worst.max((w.value(t) - pw.value(t)).abs());
            }
            assert!(worst < 1e-6 * (v2 - v1).abs().max(1.0), "delay {delay}: worst difference {worst}");
        }
    }
}

#[cfg(test)]
mod inductor_parallel_tests {
    use super::*;

    /// An inductor's parallel R and C (Z = (DCR + sL) || 1/(s Cp) || Rp) go into the netlist across its pins; they
    /// were missing, so ngspice and verify ran a plain L (4.5 % off on an LC ladder).
    #[test]
    fn rp_and_cp_are_exported_across_the_pins() {
        let doc = serde_json::json!({"bsc": 1, "name": "t", "parts": [
            {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": {"v": 1}},
            {"id": "L1", "type": "ind", "pins": [[0, 0], [8, 0]], "p": {"l": 8.2e-6, "dcr": 0.1, "rp": 4544.3, "cp": 3.767e-12}},
            {"id": "L2", "type": "ind", "pins": [[8, 0], [8, 4]], "p": {"l": 1e-6}},
            {"id": "G", "type": "gnd", "pins": [[0, 4]]}], "wires": [[0, 4, 8, 4]], "labels": []});
        let c = crate::load(&doc.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        let deck = to_spice(&c);
        let card = |name: &str| deck.lines().find(|l| l.split_whitespace().next() == Some(name)).map(|l| l.split_whitespace().collect::<Vec<_>>());
        let l1 = card("L1").unwrap_or_else(|| panic!("{deck}"));
        let rp = card("RL1_RP").unwrap_or_else(|| panic!("no RL1_RP:\n{deck}"));
        let cp = card("CL1_CP").unwrap_or_else(|| panic!("no CL1_CP:\n{deck}"));
        let dcr = card("RL1_DCR").unwrap_or_else(|| panic!("{deck}"));
        // L1 runs from pin a to the DCR node; Rp and Cp span pin a to pin b (the DCR's far end)
        assert_eq!((rp[1], rp[2]), (l1[1], dcr[2]), "{deck}");
        assert_eq!((cp[1], cp[2]), (l1[1], dcr[2]), "{deck}");
        assert_eq!(rp[3].parse::<f64>().unwrap(), 4544.3);
        assert_eq!(cp[3].parse::<f64>().unwrap(), 3.767e-12);
        assert!(card("RL2_RP").is_none() && card("CL2_CP").is_none(), "a plain inductor gets no extra elements:\n{deck}");
    }
}

#[cfg(test)]
mod logic_tests {
    use super::*;

    /// One logic part of `kind` with its pins on nets P0, P1, ... (each held by a 1k resistor to ground, so no net is
    /// open) and params `p`: the deck and its model lines.
    fn deck(kind: &str, pins: usize, p: serde_json::Value) -> (String, String) {
        let mut parts = vec![serde_json::json!({"id": "U1", "type": kind, "pins": (0..pins).map(|k| [2 * k as i64 + 2, 0]).collect::<Vec<_>>(), "p": p})];
        for k in 0..pins {
            parts.push(serde_json::json!({"id": format!("R{k}"), "type": "res", "pins": [[2 * k as i64 + 2, 0], [2 * k as i64 + 2, 4]]}));
            parts.push(serde_json::json!({"id": format!("G{k}"), "type": "gnd", "pins": [[2 * k as i64 + 2, 4]]}));
        }
        let labels: Vec<serde_json::Value> = (0..pins).map(|k| serde_json::json!({"name": format!("P{k}"), "at": [2 * k as i64 + 2, 0]})).collect();
        let doc = serde_json::json!({"bsc": 1, "name": "t", "parts": parts, "wires": [], "labels": labels});
        let c = crate::load(&doc.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        let s = to_spice(&c);
        assert!(!s.contains("not exported") && !s.contains("R_LOGIC_OPEN"), "{s}");
        let models = s.lines().filter(|l| l.starts_with(".model")).collect::<Vec<_>>().join("\n");
        (s, models)
    }

    fn card<'a>(s: &'a str, name: &str) -> &'a str {
        s.lines().find(|l| l.split_whitespace().next() == Some(name)).unwrap_or_else(|| panic!("no {name}:\n{s}"))
    }

    /// Inputs: the adc_bridge at vdd/2 and a crossing sentinel per input net. Outputs: the 0..1 dac ramp over tpd
    /// through the engine's smoothstep to 0..vdd, behind rout to the pin.
    fn bridges(s: &str, ni: usize, no: usize, vdd: &str, vth: &str, rout: &str) {
        let ins: Vec<String> = (0..ni).map(|k| format!("P{k}")).collect();
        let dins: Vec<String> = (0..ni).map(|k| format!("au1_i{k}")).collect();
        assert_eq!(card(s, "AU1_ADC"), format!("AU1_ADC [{}] [{}] AU1_adc", ins.join(" "), dins.join(" ")));
        let adc = s.lines().find(|l| l.starts_with(".model AU1_adc adc_bridge(")).unwrap_or_else(|| panic!("{s}"));
        assert!(adc.contains(&format!("(in_low={vth} in_high=")) && adc.ends_with(" rise_delay=1e-12 fall_delay=1e-12)"), "{adc}");
        // in_high one part in 1e12 above vdd/2: an input exactly at vdd/2 reads low, like the engine's
        let hi: f64 = adc.split("in_high=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        let lo: f64 = vth.parse().unwrap();
        assert!(hi > lo && hi - lo <= 2e-12 * lo, "{adc}");
        for k in 0..ni {
            assert!(card(s, &format!("BU1_S{k}")).starts_with(&format!("BU1_S{k} au1_s{k} 0 V = tanh((V(P{k}) - {vth})/")), "{s}");
            assert_eq!(card(s, &format!("CU1_S{k}")), format!("CU1_S{k} au1_s{k} 0 1e-12"));
        }
        let douts: Vec<String> = (0..no).map(|k| format!("au1_o{k}")).collect();
        let us: Vec<String> = (0..no).map(|k| format!("au1_u{k}")).collect();
        assert_eq!(card(s, "AU1_DAC"), format!("AU1_DAC [{}] [{}] AU1_dac", douts.join(" "), us.join(" ")));
        for k in 0..no {
            let b = card(s, &format!("BU1_O{k}"));
            let u = format!("min(max(V(au1_u{k}), 0), 1)");
            assert_eq!(b, format!("BU1_O{k} au1_v{k} 0 V = {vdd}*({u})*({u})*(3 - 2*({u}))"));
            assert_eq!(card(s, &format!("RU1_O{k}")), format!("RU1_O{k} au1_v{k} P{} {rout}", ni + k));
        }
    }

    #[test]
    fn gates_export_as_xspice_primitives_with_the_engine_timing() {
        for (kind, prim) in [("and", "d_and"), ("or", "d_or"), ("nand", "d_nand"), ("nor", "d_nor"), ("xor", "d_xor")] {
            let (s, m) = deck(kind, 3, serde_json::json!({"vdd": 3.3, "tpd": 2e-9, "rout": 100}));
            bridges(&s, 2, 1, "3.3e0", "1.65e0", "1e2");
            // the gate delay plus the 1 ps adc delay is tpd/2, the dac ramp lasts tpd
            assert_eq!(card(&s, "AU1_G"), "AU1_G [au1_i0 au1_i1] au1_o0 AU1_g");
            assert!(m.contains(&format!(".model AU1_g {prim}(rise_delay=9.99e-10 fall_delay=9.99e-10)")), "{m}");
            assert!(m.contains(".model AU1_dac dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise=2e-9 t_fall=2e-9)"), "{m}");
        }
        let (s, m) = deck("not", 2, serde_json::json!({}));
        bridges(&s, 1, 1, "5e0", "2.5e0", "5e1");
        assert_eq!(card(&s, "AU1_G"), "AU1_G au1_i0 au1_o0 AU1_g");
        assert!(m.contains(".model AU1_g d_inverter(rise_delay=4.999e-9 fall_delay=4.999e-9)"), "{m}");
    }

    #[test]
    fn dff_and_dlatch_power_up_low_without_set_or_reset() {
        let (s, m) = deck("dff", 4, serde_json::json!({}));
        bridges(&s, 2, 2, "5e0", "2.5e0", "5e1");
        assert_eq!(card(&s, "AU1_FF"), "AU1_FF au1_i0 au1_i1 au1_lo au1_lo au1_o0 au1_o1 AU1_ff");
        assert_eq!(card(&s, "AU1_LO"), "AU1_LO au1_lo AU1_lo");
        assert!(m.contains(".model AU1_ff d_dff(clk_delay=4.998e-9 set_delay=4.998e-9 reset_delay=4.998e-9 ic=0 rise_delay=1e-12 fall_delay=1e-12)"), "{m}");
        assert!(m.contains(".model AU1_lo d_pulldown"), "{m}");
        let (s, m) = deck("dlatch", 4, serde_json::json!({"tpd": 4e-9}));
        bridges(&s, 2, 2, "5e0", "2.5e0", "5e1");
        assert_eq!(card(&s, "AU1_FF"), "AU1_FF au1_i0 au1_i1 au1_lo au1_lo au1_o0 au1_o1 AU1_ff");
        assert!(m.contains(".model AU1_ff d_dlatch(data_delay=1.998e-9 enable_delay=1.998e-9 set_delay=1.998e-9 reset_delay=1.998e-9 ic=0 "), "{m}");
    }

    #[test]
    fn jk_and_t_flip_flops_give_the_engine_answer_for_set_and_reset_together() {
        let (s, m) = deck("jkff", 7, serde_json::json!({}));
        bridges(&s, 5, 2, "5e0", "2.5e0", "5e1");
        // pins j clk k set rst: the primitive sees set = s & !r, reset = r & !s, j and k masked by !s
        assert_eq!(card(&s, "AU1_GS"), "AU1_GS [au1_i3 ~au1_i4] au1_s AU1_and");
        assert_eq!(card(&s, "AU1_GR"), "AU1_GR [~au1_i3 au1_i4] au1_r AU1_and");
        assert_eq!(card(&s, "AU1_GJ"), "AU1_GJ [au1_i0 ~au1_i3] au1_j AU1_and");
        assert_eq!(card(&s, "AU1_GK"), "AU1_GK [au1_i2 ~au1_i3] au1_k AU1_and");
        assert_eq!(card(&s, "AU1_GC"), "AU1_GC au1_i1 au1_c AU1_buf");
        assert_eq!(card(&s, "AU1_FF"), "AU1_FF au1_j au1_k au1_c au1_s au1_r au1_q au1_qn AU1_ff");
        assert!(m.contains(".model AU1_ff d_jkff(clk_delay=4.996e-9 set_delay=4.996e-9 reset_delay=4.996e-9 ic=0 "), "{m}");
        // both active: q and qn high, on the same tpd/2 as the flip-flop path
        assert_eq!(card(&s, "AU1_GB"), "AU1_GB [au1_i3 au1_i4] au1_sr AU1_both");
        assert!(m.contains(".model AU1_both d_and(rise_delay=4.998e-9 fall_delay=4.998e-9)"), "{m}");
        assert_eq!(card(&s, "AU1_OQ"), "AU1_OQ [au1_q au1_sr] au1_o0 AU1_or");
        assert_eq!(card(&s, "AU1_ON"), "AU1_ON [au1_qn au1_sr] au1_o1 AU1_or");
        let (s, m) = deck("tff", 6, serde_json::json!({"vdd": 12}));
        bridges(&s, 4, 2, "1.2e1", "6e0", "5e1");
        assert_eq!(card(&s, "AU1_GJ"), "AU1_GJ [au1_i0 ~au1_i2] au1_j AU1_and");
        assert_eq!(card(&s, "AU1_FF"), "AU1_FF au1_j au1_c au1_s au1_r au1_q au1_qn AU1_ff");
        assert!(m.contains(".model AU1_ff d_tff(clk_delay=4.996e-9 "), "{m}");
        assert!(!s.contains("AU1_GK"), "{s}");
    }

    #[test]
    fn sr_latch_is_a_reset_dominant_latch_with_both_outputs_low_at_s_and_r() {
        let (s, m) = deck("srlatch", 4, serde_json::json!({}));
        bridges(&s, 2, 2, "5e0", "2.5e0", "5e1");
        assert_eq!(card(&s, "AU1_GD"), "AU1_GD [au1_i0 ~au1_i1] au1_d AU1_and");
        assert_eq!(card(&s, "AU1_GE"), "AU1_GE [au1_i0 au1_i1] au1_en AU1_or");
        assert_eq!(card(&s, "AU1_FF"), "AU1_FF au1_d au1_en au1_lo au1_lo au1_q au1_qn AU1_ff");
        assert!(m.contains(".model AU1_ff d_dlatch(data_delay=4.996e-9 "), "{m}");
        assert_eq!(card(&s, "AU1_OQ"), "AU1_OQ au1_q au1_o0 AU1_buf");
        assert_eq!(card(&s, "AU1_GB"), "AU1_GB [au1_i0 au1_i1] au1_nsr AU1_both");
        assert!(m.contains(".model AU1_both d_nand(rise_delay=4.998e-9 "), "{m}");
        assert_eq!(card(&s, "AU1_ON"), "AU1_ON [au1_qn au1_nsr] au1_o1 AU1_and");
    }

    #[test]
    fn counter4_is_a_synchronous_toggle_chain() {
        let (s, m) = deck("counter4", 5, serde_json::json!({"tpd": 1e-8, "rout": 30}));
        bridges(&s, 1, 4, "5e0", "2.5e0", "3e1");
        assert_eq!(card(&s, "AU1_HI"), "AU1_HI au1_hi AU1_hi");
        assert_eq!(card(&s, "AU1_FF0"), "AU1_FF0 au1_hi au1_i0 au1_lo au1_lo au1_o0 au1_n0 AU1_ff");
        assert_eq!(card(&s, "AU1_FF1"), "AU1_FF1 au1_o0 au1_i0 au1_lo au1_lo au1_o1 au1_n1 AU1_ff");
        assert_eq!(card(&s, "AU1_GT2"), "AU1_GT2 [au1_o0 au1_o1] au1_t2 AU1_and");
        assert_eq!(card(&s, "AU1_GT3"), "AU1_GT3 [au1_o0 au1_o1 au1_o2] au1_t3 AU1_and");
        assert_eq!(card(&s, "AU1_FF3"), "AU1_FF3 au1_t3 au1_i0 au1_lo au1_lo au1_o3 au1_n3 AU1_ff");
        assert!(m.contains(".model AU1_ff d_tff(clk_delay=4.998e-9 ") && m.contains(".model AU1_hi d_pullup"), "{m}");
    }

    /// An input that nothing else touches (an open set pin) reads low in the engine: the deck ties it to ground so
    /// ngspice has its voltage too; a pin tied to ground or shared by two inputs of the part gets one sentinel only.
    #[test]
    fn open_inputs_are_tied_low_and_shared_nets_get_one_sentinel() {
        let doc = serde_json::json!({"bsc": 1, "name": "t", "parts": [
            {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]]},
            {"id": "F1", "type": "jkff", "pins": [[0, 0], [2, 0], [0, 0], [6, 0], [0, 4], [10, 0], [12, 0]]},
            {"id": "G", "type": "gnd", "pins": [[0, 4]]}], "wires": [], "labels": [{"name": "S", "at": [6, 0]}]});
        let c = crate::load(&doc.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        let s = to_spice(&c);
        let names = spice_net_names(&c);
        let (j, clk) = (&names[c.parts[1].nets[0]], &names[c.parts[1].nets[1]]);
        assert!(s.contains("R_LOGIC_OPEN_S S 0 1e9\n"), "{s}");
        assert!(s.contains(&format!("R_LOGIC_OPEN_{clk} {clk} 0 1e9\n")), "{s}");
        // the outputs and the supply net are not tied
        assert_eq!(s.matches("R_LOGIC_OPEN_").count(), 2, "{s}");
        assert!(!s.contains(&format!("R_LOGIC_OPEN_{j} ")), "{s}");
        // j and k share the supply net: one sentinel (S0), none for k (S2) and none for the grounded rst (S4)
        assert!(s.contains("BF1_S0 ") && !s.contains("BF1_S2 ") && !s.contains("BF1_S4 ") && s.contains("BF1_S3 "), "{s}");
    }
}
