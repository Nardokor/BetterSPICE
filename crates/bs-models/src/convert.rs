//! Dialect converter: PSpice / TINA / TI, LTspice and HSPICE constructs -> ngspice-native syntax
//! (runs with `ngbehavior` unset, so results do not depend on ngspice's compat modes).
//!
//! Rules (ids appear in [`Converted::rules`]; docs/MODELS.md, converter rules):
//! - lexical: HSPICE `'expr'` -> `{expr}`, `{{x}}` -> `{(x)}`, PSpice `&`/`|` -> `&&`/`||`, RKM values
//!   (`4k7`), `TC=a,b` -> `TC1=a TC2=b`, `TEMP` -> `temper` in behavioural expressions
//! - functions: `IF()` -> `?:`, `LIMIT`, `PWR`, `PWRS`, `STP`, LTspice `uplim`/`dnlim`/`buf`/`inv`/
//!   `uramp`/`table()` (see [`crate::expr`])
//! - E/G `VALUE=` / HSPICE `VOL=`/`CUR=` -> B-sources; `TABLE` -> clamped `pwl()`; `LAPLACE` (rational in
//!   s) -> state-space realisation with B-sources and capacitors (DC, AC and transient exact);
//!   LTspice B-source `laplace=` likewise; `FREQ` and `POLY` are left to ngspice (always supported)
//! - switches: PSpice VSWITCH / ISWITCH -> XSPICE `aswitch` (same smooth log transition), LTspice SW /
//!   CSW stay native (ngspice implements hysteresis and negative-VH smooth switching)
//! - LTspice `Rser`/`Lser`/`Rpar`/`Cpar` on C, L, V, B -> explicit elements; ideal diodes
//!   (`Ron`/`Roff`/`Vfwd`...) -> XSPICE `sidiode`; metadata (`mfg`, `Vds`, `Ron`, `Qg`...) removed
//! - models: `AKO:` expanded, `LPNP` -> `PNP`, MOS `LEVEL` remapped per dialect, parameters ngspice
//!   does not know removed (listed in a W_CONVERT note), PSpice RES/CAP/IND models folded into the
//!   instance value
//! - unsupported, reported as E_MODEL with the exact construct: non-rational LAPLACE, CHEBYSHEV,
//!   LTspice A-devices, PSpice U-devices, `delay()`/`idt()`/noise functions, IGBT and CORE models.

use crate::deck::Deck;
use crate::expr::{eval_const, eval_rational, fix_booleans, rewrite_functions};
use crate::parse::{parse_model_card, parse_subckt_header, split_tokens, Diag, Library, Param, Severity};
use crate::text::{fmt_num, spice_num};
use std::collections::{BTreeMap, HashMap};

/// Result of converting a deck.
#[derive(Clone, Debug, Default)]
pub struct Converted {
    pub deck: Deck,
    /// Rule id -> number of applications.
    pub rules: BTreeMap<String, usize>,
    /// W_CONVERT notes and E_MODEL errors (unsupported constructs).
    pub diags: Vec<Diag>,
    /// `.model` cards renamed in the converted deck (vendor name, new name): names that read as numbers. A bench
    /// that instantiates the model itself must use the new name with this deck.
    pub model_renames: Vec<(String, String)>,
}

impl Converted {
    /// The name to instantiate `name` by in the converted deck.
    pub fn native_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.model_renames.iter().find(|(a, _)| a.eq_ignore_ascii_case(name)).map(|(_, b)| b.as_str()).unwrap_or(name)
    }
}

impl Converted {
    /// Any E_MODEL error: the converted deck will not represent the model.
    pub fn unsupported(&self) -> Option<&Diag> {
        self.diags.iter().find(|d| d.severity == Severity::Error)
    }

    /// A rule applied that ngspice cannot do without: the text as written is known to fail there (see
    /// [`NGSPICE_REQUIRED_RULES`]), so the accurate path uses the converted text from the start.
    pub fn required(&self) -> Option<&'static str> {
        NGSPICE_REQUIRED_RULES.iter().copied().find(|r| self.rules.contains_key(*r))
    }
}

/// PSpice multiplies a part's value by the R, C or L of its RES, CAP or IND card. ngspice takes that number for a default
/// value and ignores it beside a value of the part (measured, native and PSpice mode: 1 with `R=2` is 1 Ohm, not 2).
pub const PASSIVE_MULT_RULE: &str = "RES/CAP/IND card's multiplier->value of the part";

pub const PARAM_COLON_RULE: &str = ".PARAM: name=value->.param name=value";

/// Rules without which ngspice fails on the vendor text as written (not just a syntax nicety): ksubthres below
/// [`VDMOS_KSUBTHRES_MIN`] makes every operating point with the gate driven diverge ("timestep too small").
pub const NGSPICE_REQUIRED_RULES: &[&str] = &[
    "VDMOS ksubthres raised (ngspice exp() overflow)",
    RKM_MODEL_RULE,
    FLOP_PRESET_RULE,
    LEAK_OVERFLOW_RULE,
    PASSIVE_MULT_RULE,
    // TI's `.PARAM pWidth 0.600368` without `=` (CSD86311W1723): ngspice drops the card, stops on "Undefined parameter [pwidth]" and,
    // as below, cannot run the converted text after it
    ".PARAM name value->name=value",
    crate::digital::PARAM_VALUE_RULE,
    PARAM_COLON_RULE,
    // LTspice digital libraries (74HC, CD4000): `vcc1={vcc}` names a symbol parameter nothing defines, so ngspice stops on
    // the raw text ("Undefined parameter [vcc]"); and a failed first run left Simulate's ngspice unable to run the converted
    // text in the same process. The supply-pin rule changes the levels, so it is the text to run.
    crate::digital::SYMBOL_DEFAULT_RULE,
    crate::digital::SUPPLY_PIN_RULE,
    // LTspice OTA A-devices (UC3842 / UC3843 family, error amplifiers of LTspice controller models): ngspice has no OTA code model, so the raw
    // text stops ("Expression err: !v(fault,com)" on its `powerup=` parameter) and, as above, the failed run leaves the process unable to run
    // the converted text (the access violation seen when a UC3843 circuit was simulated).
    "LTspice OTA->B-source (approximate)",
    // `G n+ n- ctrl+ ctrl- table={(x y, ...)}` (UC3525A): ngspice stops on "bad syntax" (the same unrecoverable failure)
    "LTspice I tbl=(V,I)->B-source",
    // ngspice has no LAPLACE source in any form (PSpice `E1 2 0 LAPLACE {V(1)}={H}` with or without spaces, LTspice
    // `E1 out 0 in 0 Laplace=H`, `B1 out 0 V=V(in) laplace=H`): the raw text stops with "Undefined parameter [v]" and the
    // same unrecoverable failure (TI LM5116 averaged model, the sync-buck-lm5116 example: Simulate failed). 39 catalog
    // models use the rational form and 194 the skin-effect K/sqrt(s) form
    "LAPLACE->state-space",
    "LAPLACE K/sqrt(s)->pole ladder (approximate)",
    MOS_SHUNT_RULE,
    LOW_THRESHOLD_RULE,
];

/// LTspice's ideal diode with a threshold below zero (`Vfwd=-.624`, `Vrev=-300m`: it holds a node that far from another one): ngspice's
/// `sidiode` takes a negative threshold as 0 (measured), so the instance becomes a source with the diode's curve (required: the raw text
/// runs, with another limit). LTspice's help gives Vfwd no lower limit. The LT1078's output then stops 0.6 V under its supply, not at it.
pub const LOW_THRESHOLD_RULE: &str = "ideal D with a threshold below zero->B-source";

/// PSpice's MOSFET card has a drain-source shunt `RDS`, which ngspice's levels 1 to 3 ignore: written as a resistor (required: the raw
/// text runs, without it). The NJU7009's bias chain starts through it and stays at zero without it.
pub const MOS_SHUNT_RULE: &str = "PSpice MOSFET RDS->resistor from drain to source";

/// A leakage source in parallel with a diode (Panjit zeners, TVS diodes and rectifiers: `d1 A K zener` and `g1 K A value = {...exp(vc3*v(K,A))...}`)
/// whose expression has an `exp()` or a power, made safe against overflow (required: the raw text runs, but a current source into the part
/// sends Newton's first step to megavolts and ngspice stops on the false solution, BZT52-C5V1 5.7 MV with no warning).
pub const LEAK_OVERFLOW_RULE: &str = "diode leakage source made overflow-safe (exp clamp / base floor)";

/// An RKM number in a `.model` card (`Lambda=1m2`) written out (1.2m). ngspice reads the card as written with 1m, so the
/// converted text is the one that means what the LTspice author meant (required: the raw text runs, with another value).
pub const RKM_MODEL_RULE: &str = "RKM number in a .model card (LTspice 1m2 = 1.2m)";

/// An XSPICE flip-flop whose set and reset are tied to a `d_pullup` (the KiCad 163-family counters): the raw text holds it set and reset for ever
/// (required: the raw text runs, with an unknown output), so the converted text, with the pull-up made a pull-down, is the one to run.
pub const FLOP_PRESET_RULE: &str = "XSPICE flip-flop set/reset tied to a pull-up->pull-down (inactive)";

/// ngspice parameter names per model type (ngspice-47 `*.c` IFparm tables), used to drop vendor
/// parameters ngspice would reject in native mode.
pub(crate) fn known_params(mtype: &str, level: Option<f64>) -> Option<&'static [&'static str]> {
    const D: &[&str] = &[
        "level", "is", "js", "jsw", "isw", "tnom", "tref", "rs", "rsw", "trs", "trs1", "trs2", "n", "ns", "tt", "ttt1", "ttt2", "cjo", "cj0", "cj", "vj", "pb", "m", "mj",
        "tm1", "tm2", "cjp", "cjsw", "php", "vjsw", "mjsw", "ikf", "ik", "ikr", "ikp", "nbv", "nz", "area", "pj", "tlev", "tlevc", "eg", "gap1", "gap2", "xti", "cta", "ctc", "ctp",
        "tpb", "tvj", "tphp", "jtun", "jtunsw", "ntun", "xtitun", "keg", "kf", "af", "fc", "fcs", "bv", "vb", "vrb", "var", "ibv", "ib", "tcv", "tbv1", "isr", "nr", "vp", "qpscale",
        "rth0", "cth0", "fv_max", "bv_max", "id_max", "te_max", "pd_max", "lm", "lp", "wm", "wp", "xom", "xoi", "xm", "xp", "xw",
    ];
    const BJT: &[&str] = &[
        "level", "subs", "tnom", "tref", "is", "ibe", "ibc", "bf", "nf", "vaf", "va", "ikf", "ik", "ise", "c2", "ne", "br", "nr", "var", "vb", "ikr", "isc", "c4", "nc", "rb", "irb",
        "rbm", "re", "rc", "cje", "vje", "pe", "mje", "me", "tf", "xtf", "vtf", "itf", "ptf", "cjc", "vjc", "pc", "mjc", "mc", "xcjc", "tr", "cjs", "csub", "ccs", "vjs", "ps", "mjs",
        "ms", "xtb", "eg", "xti", "fc", "kf", "af", "iss", "ns", "rco", "vo", "gamma", "qco", "tlev", "tlevc", "tbf1", "tbf2", "tbr1", "tbr2", "tikf1", "tikf2", "tikr1", "tikr2",
        "tirb1", "tirb2", "tnc1", "tnc2", "tne1", "tne2", "tnf1", "tnf2", "tnr1", "tnr2", "trb1", "trb", "trb2", "trc1", "trc", "trc2", "tre1", "tre", "tre2", "trm1", "trm2",
        "tvaf1", "tvaf2", "tvar1", "tvar2", "ctc", "cte", "cts", "tvjc", "tvje", "tvjs", "titf1", "titf2", "ttf1", "ttf2", "ttr1", "ttr2", "tmje1", "tmje2", "tmjc1", "tmjc2",
        "tmjs1", "tmjs2", "tns1", "tns2", "nkf", "nk", "tis1", "tis2", "tise1", "tise2", "tisc1", "tisc2", "tiss1", "tiss2", "quasimod", "vg", "cn", "d", "vbe_max", "vbc_max",
        "vce_max", "pd_max", "ic_max", "ib_max", "te_max", "rth0",
    ];
    const JFET: &[&str] =
        &["level", "vt0", "vto", "beta", "lambda", "rd", "rs", "cgs", "cgd", "pb", "is", "n", "fc", "b", "tnom", "tcv", "vtotc", "bex", "betatce", "xti", "eg", "kf", "af", "nlev", "gdsnoi"];
    const MOS1: &[&str] = &[
        "level", "vto", "vt0", "kp", "gamma", "phi", "lambda", "rd", "rs", "cbd", "cbs", "is", "pb", "cgso", "cgdo", "cgbo", "rsh", "cj", "mj", "cjsw", "mjsw", "js", "tox", "ld", "u0",
        "uo", "fc", "nsub", "tpg", "nss", "tnom", "kf", "af", "nlev", "gdsnoi",
    ];
    const VDMOS: &[&str] = &[
        "pchan", "nchan", "vto", "vth0", "kp", "phi", "lambda", "theta", "rd", "rs", "rg", "tnom", "kf", "af", "rq", "vq", "mtriode", "tcvth", "vtotc", "mu", "bex", "texp0", "texp1",
        "trd1", "trd2", "trg1", "trg2", "trs1", "trs2", "trb1", "trb2", "subshift", "ksubthres", "tksubthres1", "tksubthres2", "bv", "ibv", "nbv", "rds", "rb", "n", "tt", "ttt1",
        "ttt2", "eg", "xti", "is", "vj", "tm1", "tm2", "vp", "qpscale", "cjo", "m", "fc", "cgdmin", "cgdmax", "a", "cgs", "rthjc", "rthca", "cthj", "vgs_max", "vgd_max", "vds_max",
        "vgsr_max", "vgdr_max", "pd_max", "id_max", "idr_max", "te_max", "rth_ext", "derating",
    ];
    const SW: &[&str] = &["vt", "vh", "ron", "roff"];
    const CSW: &[&str] = &["it", "ih", "ron", "roff"];
    match mtype {
        "D" => Some(D),
        "NPN" | "PNP" => Some(BJT),
        "NJF" | "PJF" => Some(JFET),
        "NMOS" | "PMOS" if level.map(|l| l == 1.0).unwrap_or(true) => Some(MOS1),
        "VDMOS" => Some(VDMOS),
        "SW" => Some(SW),
        "CSW" => Some(CSW),
        _ => None,
    }
}

/// The drain-source shunt of a level 1 to 3 MOSFET as a resistor ([`MOS_SHUNT_RULE`]), split over the parallel devices of `M=`.
fn mos_shunt(cx: &Ctx, toks: &[String]) -> Option<String> {
    let (ty, card) = cx.models.get(&toks.get(5)?.to_ascii_lowercase())?;
    if !matches!(ty.as_str(), "NMOS" | "PMOS") {
        return None;
    }
    let get = |k: &str| card.iter().find(|p| p.key.eq_ignore_ascii_case(k)).and_then(|p| p.value.clone());
    let level = get("level").map_or(Some(1.0), |v| spice_num(&v))?;
    if ![1.0, 2.0, 3.0].contains(&level) {
        return None;
    }
    let rds = get("rds").filter(|v| spice_num(v).map_or(true, |r| r > 0.0))?;
    let m = toks[6..].iter().find_map(|t| t.split_once('=').filter(|x| x.0.eq_ignore_ascii_case("m")).map(|x| x.1.to_string()));
    let value = m.map_or(rds.clone(), |m| format!("{{({})/({})}}", strip_braces(&rds), strip_braces(&m)));
    Some(format!("Rds_{} {} {} {value}", toks[0], toks[1], toks[3]))
}

/// LTspice / PSpice metadata keys that are never device parameters.
/// Smallest VDMOS `ksubthres` ngspice can evaluate over a realistic gate drive. Its weak-inversion term is
/// `ksubthres * ln(1 + exp((Vgs - Vto) / ksubthres))` (vdmosload.c), and exp() overflows once the argument passes
/// ~709: the device current becomes inf / NaN and the operating point never converges ("timestep too small").
/// LTspice evaluates the same cards without trouble, so AOS cards in its standard.mos use ksubthres = 0.01, 0.001,
/// 0.0001 or 0 (27 of AOS's 79 VDMOS cards there; AO4614B_N, AOD4185 fail at any Vgs above Vto + 0.07 V).
/// 0.04 keeps the argument below 709 up to Vgs - Vto = 28 V; above threshold the current is unchanged (the term is
/// Vgs - Vto there), only the knee at threshold is rounded over ~0.1 V instead of ~1 mV.
pub const VDMOS_KSUBTHRES_MIN: f64 = 0.04;

/// The `ksubthres` the converter writes for a card that gives `k` (see [`VDMOS_KSUBTHRES_MIN`]).
pub fn vdmos_ksubthres(k: f64) -> f64 {
    if k.is_finite() && k >= VDMOS_KSUBTHRES_MIN {
        k
    } else {
        VDMOS_KSUBTHRES_MIN
    }
}

const META: &[&str] = &["mfg", "vpk", "iave", "vceo", "icrating", "qg", "vds", "type", "dev", "lot", "manufacturer", "iave", "vrrm", "ifsm"];
const IDEAL_DIODE: &[&str] = &["ron", "roff", "vfwd", "vrev", "rrev", "ilimit", "revilimit", "epsilon", "revepsilon"];

/// LTspice's ideal diode with a current limit (`ilimit` / `revilimit`) and a quadratic knee (`epsilon` / `revepsilon`) ramps its
/// current as `ilimit * ((V - vfwd) / epsilon)^2` over the knee, so the limit is reached at `vfwd + epsilon`. ngspice's `sidiode`
/// ramps `(V - vfwd)^2 / (2 * epsilon * ron)` and clips at `ilimit` only where that has already passed it, so the same card
/// conducts the full limit current several knee-widths early (LT1584 band-gap `DBG1`: 55 uA at 0.72 V instead of 1.1 V, and the
/// regulator's output followed its input). Measured in LTspice 26 over nine cards: the knee behaves as a resistance `r` with
/// `r * (r - ron) = (epsilon / (2 * ilimit))^2`; passing that `r` as `ron` reproduces the curve within 1.5 %. The reverse side
/// uses `rrev` (default `ron`), `revepsilon`, `revilimit`. Returns true when a value was changed.
///
/// A knee without a current limit (LT1175 `200K`: `epsilon=.1 revepsilon=.1`) is continuous in LTspice: the on line goes on
/// from the end of the knee. ngspice's `sidiode` jumps there to the line drawn from `vfwd`, half a knee width further, unless
/// the card has a limit; a limit of 1 MA gives the continuous curve.
fn ltspice_ilimit_diode(keep: &mut Vec<String>) -> bool {
    fn get(keep: &[String], key: &str) -> Option<f64> {
        keep.iter().find_map(|s| s.strip_prefix(&format!("{key}=")).and_then(spice_num))
    }
    fn set(keep: &mut Vec<String>, key: &str, v: f64) {
        let t = format!("{key}={}", fmt_num(v));
        match keep.iter().position(|s| s.starts_with(&format!("{key}="))) {
            Some(i) => keep[i] = t,
            None => keep.push(t),
        }
    }
    let knee = |keep: &[String], il: &str, eps: &str| get(keep, il).zip(get(keep, eps)).filter(|(il, e)| *il > 0.0 && *e > 0.0);
    let eff = |ron: f64, il: f64, eps: f64| {
        let a = eps / (2.0 * il);
        ron / 2.0 + (a * a + ron * ron / 4.0).sqrt()
    };
    let (fwd, rev) = (knee(keep, "ilimit", "epsilon"), knee(keep, "revilimit", "revepsilon"));
    let ron = get(keep, "ron").unwrap_or(1.0);
    let rrev = get(keep, "rrev").unwrap_or(ron);
    if let Some((il, e)) = rev {
        set(keep, "rrev", eff(rrev, il, e));
    } else if fwd.is_some() && get(keep, "rrev").is_none() {
        // the reverse side shares `ron` unless `rrev` is given: pin it before `ron` moves
        set(keep, "rrev", ron);
    }
    if let Some((il, e)) = fwd {
        set(keep, "ron", eff(ron, il, e));
    }
    let mut open = false;
    for (l, e) in [("ilimit", "epsilon"), ("revilimit", "revepsilon")] {
        if get(keep, e).is_some_and(|e| e > 0.0) && get(keep, l).is_none() {
            set(keep, l, 1e6);
            open = true;
        }
    }
    fwd.is_some() || rev.is_some() || open
}

struct Ctx<'a> {
    lib: &'a Library,
    src: &'a Deck,
    dialect: &'a str,
    out: Converted,
    /// model name (lower) -> (type, params) after conversion
    models: HashMap<String, (String, Vec<Param>)>,
    env: HashMap<String, f64>,
    /// substitutions for PSpice OPTIONAL: pins inside the current subckt
    subst: Vec<(String, String)>,
    cur_model: String,
    /// Elements renamed in the current subcircuit (E1 -> BE1): `I(E1)` references are rewritten at `.ends`.
    renames: Vec<(String, String)>,
    sub_start: usize,
    /// Counter for auxiliary element names (integrators, delay lines).
    aux: usize,
    /// Names of top-level (outside any subcircuit) `.param` cards.
    globals: std::collections::HashSet<String>,
    /// Parameters visible at the current line: top-level `.param`s, the open subcircuit's header and body `.param`s.
    scope: std::collections::HashSet<String>,
    /// Every parameter name defined anywhere in the deck (any `.param`, any subcircuit header).
    all_names: std::collections::HashSet<String>,
}

impl Ctx<'_> {
    fn rule(&mut self, r: &str) {
        *self.out.rules.entry(r.to_string()).or_insert(0) += 1;
    }
    fn place(&self, k: usize) -> (String, usize) {
        match self.src.origin.get(k).copied().flatten() {
            Some((f, l)) => (self.lib.files.get(f).map(|x| x.display.clone()).unwrap_or_default(), l),
            None => (String::new(), 0),
        }
    }
    fn err(&mut self, k: usize, msg: String, construct: &str) {
        let (f, l) = self.place(k);
        let d = Diag::new(Severity::Error, "E_MODEL", msg, &f, l).construct(construct).model(&self.cur_model.clone());
        self.out.diags.push(d);
    }
    fn note(&mut self, k: usize, msg: String, construct: &str) {
        let (f, l) = self.place(k);
        let d = Diag::new(Severity::Warning, "W_CONVERT", msg, &f, l).construct(construct).model(&self.cur_model.clone());
        self.out.diags.push(d);
    }
    fn emit(&mut self, k: usize, s: String) {
        let o = self.src.origin.get(k).copied().flatten();
        self.out.deck.push(s, o);
    }
}

/// Convert an extracted deck (see [`crate::deck::closure`]) to ngspice-native syntax.
/// `dialect` is the source file's feature vote ("pspice", "ltspice", "hspice", "generic").
pub fn convert(lib: &Library, src: &Deck, dialect: &str) -> Converted {
    // PSpice reads `.PARAM: uvlo=2.7` (TI LP38690) as `.PARAM`, ngspice drops the card and stops on the names it defines
    let colon = |l: &String| l.trim_start().get(..7).is_some_and(|h| h.eq_ignore_ascii_case(".param:"));
    if src.lines.iter().any(colon) {
        let mut plain = src.clone();
        for l in plain.lines.iter_mut().filter(|l| colon(l)) {
            *l = l.replacen(':', " ", 1);
        }
        let mut c = convert(lib, &plain, dialect);
        c.rules.insert(PARAM_COLON_RULE.into(), 1);
        return c;
    }
    let micro = lower_microcap_interfaces(src);
    let src = micro.as_ref().map(|m| &m.0).unwrap_or(src);
    let inlined = inline_node_params(src);
    let src = inlined.as_ref().unwrap_or(src);
    let params_kw = collapse_params_keyword(src);
    let src = params_kw.as_ref().map(|p| &p.0).unwrap_or(src);
    let num_res = numeric_resistor_models(src);
    let src = num_res.as_ref().unwrap_or(src);
    let tidied = tidy_values(src);
    let src = tidied.as_ref().unwrap_or(src);
    let scoped_models = scope_duplicate_models(src);
    let src = scoped_models.as_ref().unwrap_or(src);
    let spaces = split_model_namespaces(src);
    let src = spaces.as_ref().unwrap_or(src);
    let unclashed = rename_clashing_models(src);
    let src = unclashed.as_ref().unwrap_or(src);
    let dups = rename_duplicate_elements(src);
    let src = dups.as_ref().unwrap_or(src);
    let circular = break_circular_defaults(src);
    let src = circular.as_ref().unwrap_or(src);
    let numeric_params = drop_numeric_params(src);
    let src = numeric_params.as_ref().unwrap_or(src);
    let tied_gnd = rename_tied_gnd(src);
    let src = tied_gnd.as_ref().unwrap_or(src);
    let dollars = rename_dollar_nodes(src);
    let src = dollars.as_ref().unwrap_or(src);
    let embedded = rename_embedded_dollars(src);
    let src = embedded.as_ref().unwrap_or(src);
    let reserved = rename_reserved_params(src);
    let src = reserved.as_ref().unwrap_or(src);
    let declared = declare_instance_params(src);
    let src = declared.as_ref().unwrap_or(src);
    let passthrough = drop_undefined_pass_through(src);
    let src = passthrough.as_ref().map(|p| &p.0).unwrap_or(src);
    let relocated = relocate_scoped_models(src);
    let src = relocated.as_ref().unwrap_or(src);
    let renamed = rename_param_subckts(src);
    let src = renamed.as_ref().unwrap_or(src);
    let numeric = rename_numeric_models(src);
    let src = numeric.as_ref().map(|(d, _)| d).unwrap_or(src);
    let flop_pu = tie_flop_presets_low(src);
    let src = flop_pu.as_ref().map(|p| &p.0).unwrap_or(src);
    // after the dialect renames: LTspice digital-library parameters, then PSpice U-devices / LTspice digital A-devices ->
    // XSPICE digital primitives + IO-model bridges (crate::digital)
    let dparams = crate::digital::fix_digital_params(src);
    let src = dparams.as_ref().map(|d| &d.0).unwrap_or(src);
    let supply_pins = crate::digital::tie_supply_pins(src);
    let src = supply_pins.as_ref().map(|d| &d.0).unwrap_or(src);
    let lowered = crate::digital::lower_udevices(src);
    let src = lowered.as_ref().map(|l| &l.deck).unwrap_or(src);
    let mut cx = Ctx { lib, src, dialect, out: Converted::default(), models: HashMap::new(), env: HashMap::from([("pi".to_string(), std::f64::consts::PI)]), subst: vec![], cur_model: String::new(), renames: vec![], sub_start: 0, aux: 0, globals: Default::default(), scope: Default::default(), all_names: Default::default() };
    if let Some((_, r)) = &dparams {
        for (r, n) in r {
            *cx.out.rules.entry(r.clone()).or_insert(0) += n;
        }
    }
    if let Some((_, r)) = &supply_pins {
        for (r, n) in r {
            *cx.out.rules.entry(r.clone()).or_insert(0) += n;
        }
    }
    if let Some(l) = &lowered {
        for (r, n) in &l.rules {
            *cx.out.rules.entry(r.clone()).or_insert(0) += n;
        }
    }
    if let Some((_, n)) = &micro {
        *cx.out.rules.entry("Micro-Cap ATOD/DTOA interface->XSPICE bridges".to_string()).or_insert(0) += n;
    }
    if let Some((_, n)) = &flop_pu {
        *cx.out.rules.entry(FLOP_PRESET_RULE.to_string()).or_insert(0) += n;
    }
    if inlined.is_some() {
        cx.rule("node-voltage .param->inlined");
    }
    if let Some((_, n)) = &params_kw {
        *cx.out.rules.entry("repeated PARAMS: keyword on an instance->one".to_string()).or_insert(0) += n;
    }
    if dups.is_some() {
        cx.rule("duplicate element names->_dupN");
    }
    if num_res.is_some() {
        cx.rule("numeric model type on a resistor model->RES");
    }
    if scoped_models.is_some() {
        cx.rule("same .model name in two subcircuits->suffixed per subcircuit");
    }
    if circular.is_some() {
        cx.rule("circular subckt header default->1");
    }
    if numeric_params.is_some() {
        cx.rule("digit-only parameter names dropped");
    }
    if tied_gnd.is_some() {
        cx.rule("local GND net tied to a pin by a 0 V source->gnd_loc");
    }
    if dollars.is_some() {
        cx.rule("$ node names->dlr_ ($G_ global)");
    }
    if embedded.is_some() {
        cx.rule("$ inside names->_dlr_");
    }
    if reserved.is_some() {
        cx.rule("params named like numparam functions->renamed");
    }
    if declared.is_some() {
        cx.rule("undeclared instance params->subckt header params");
    }
    if relocated.is_some() {
        cx.rule("top-level .model using subckt params->moved into the subckt");
    }
    if let Some((_, n)) = &passthrough {
        *cx.out.rules.entry("instance argument naming an undefined parameter dropped (callee default)".to_string()).or_insert(0) += n;
    }
    if let Some((_, m)) = &numeric {
        cx.rule("numeric .model names->m_<name>");
        cx.out.model_renames = m.clone();
    }
    if renamed.is_some() {
        cx.rule("subckt name with -./ and params->identifier (vendor name kept as wrapper)");
    }
    cx.out.deck.missing = src.missing.clone();
    cx.out.deck.encrypted = src.encrypted.clone();
    // pass 1: models (AKO needs bases), numeric params
    let mut depth = 0usize;
    for (k, l) in src.lines.iter().enumerate() {
        let w = first_lower(l);
        match w.as_str() {
            ".subckt" => depth += 1,
            ".ends" => depth = depth.saturating_sub(1),
            ".param" if depth == 0 => {
                for n in param_names_of(l) {
                    cx.globals.insert(n);
                }
            }
            _ => {}
        }
        if w == ".model" {
            if let Some((name, mtype, ako, params)) = parse_model_card(l) {
                let (mt, ps) = merge_ako(lib, src, &name, &mtype, ako.as_deref(), params, k);
                cx.models.insert(name.to_ascii_lowercase(), (mt, ps));
            }
        } else if w == ".param" {
            for (n, v) in param_assignments(l) {
                if let Ok(x) = eval_const(&v, &cx.env) {
                    cx.env.insert(n.to_ascii_lowercase(), x);
                }
            }
        }
    }
    cx.scope = cx.globals.clone();
    for l in &src.lines {
        match first_lower(l).as_str() {
            ".param" => cx.all_names.extend(param_names_of(l)),
            ".subckt" => {
                if let Some((_, _, _, ps)) = parse_subckt_header(l) {
                    cx.all_names.extend(ps.into_iter().map(|p| p.key.to_ascii_lowercase()));
                }
            }
            _ => {}
        }
    }
    let mut needs_prelude = false;
    let n = src.lines.len();
    for k in 0..n {
        let line = src.lines[k].clone();
        let w = first_lower(&line);
        if w == ".subckt" {
            apply_renames(&mut cx);
            cx.scope = scope_params(&cx.globals, src, k);
            cx.sub_start = cx.out.deck.lines.len();
            cx.cur_model = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let h = convert_subckt_header(&mut cx, k, &line);
            cx.emit(k, h);
            continue;
        }
        if w == ".ends" {
            apply_renames(&mut cx);
            cx.scope = cx.globals.clone();
            cx.subst.clear();
            cx.emit(k, ".ends".into());
            continue;
        }
        if w == ".model" {
            convert_model(&mut cx, k, &line);
            continue;
        }
        let line = lexical(&mut cx, k, &line, &mut needs_prelude);
        if w.starts_with('.') {
            match w.as_str() {
                // LTspice schematic back-annotation marker ("unimplemented dot command '.backanno'", Würth / ADI
                // LTspice models: 537 failing entries); `.lib` / `.include` left in a definition (the parser
                // resolved what it could; an absolute LTspice install path on another PC stops ngspice)
                ".backanno" => {
                    cx.rule(".backanno removed");
                    cx.emit(k, format!("* {line}"));
                }
                // `.timedomain` (LTC3026 and other ADI models: tells LTspice the model is meant for time-domain runs)
                ".timedomain" => {
                    cx.rule(".timedomain removed");
                    cx.emit(k, format!("* {line}"));
                }
                // `.END` inside a definition (Diodes Inc. zener subcircuits put it before `.ends`): ngspice stops
                // reading there ("Mismatch of .subckt ... .ends statements")
                ".end" => {
                    cx.rule(".end inside a definition removed");
                    cx.emit(k, format!("* {line}"));
                }
                ".lib" | ".include" | ".inc" => {
                    cx.rule("unresolved .lib/.include removed");
                    cx.emit(k, format!("* {line}"));
                }
                // `.IC V(SS )={{SS}*1.2}` (TI TPS5632xx / TPS6132x exports): SS is a parameter of the vendor's test bench,
                // nothing in the file defines it; PSpice leaves the node at its solved value, so does ngspice without the card
                ".ic" | ".nodeset" if braces_use_undefined(&line, &cx.scope) => {
                    cx.rule(".ic naming an undefined parameter dropped");
                    cx.emit(k, format!("* {line}"));
                }
                // `.IC V(COMP )=0` (TI): ngspice wants V(COMP)
                ".ic" | ".nodeset" if line.contains(" )") || line.contains("( ") => {
                    cx.rule(".ic spaces in V()");
                    let mut l2 = line.clone();
                    while l2.contains(" )") || l2.contains("( ") {
                        l2 = l2.replace(" )", ")").replace("( ", "(");
                    }
                    cx.emit(k, l2);
                }
                _ => cx.emit(k, line),
            }
            continue;
        }
        let line = apply_subst(&cx.subst, &line);
        match w.chars().next().unwrap_or(' ') {
            'e' | 'g' => convert_eg(&mut cx, k, &line),
            'b' => convert_b(&mut cx, k, &line),
            'l' if chan_core(&mut cx, k, &line) => {}
            'c' | 'l' | 'r' | 'v' | 'i' => convert_passive(&mut cx, k, &line),
            // `sA1 B- B+ Vee Vee Vee Vee x Vee OTA G=...` (LM358As, a forum model): an A-device OTA with a stray letter in front of its name
            's' if split_tokens(&line).get(9).is_some_and(|t| t.eq_ignore_ascii_case("ota")) => convert_ota(&mut cx, k, &line),
            's' | 'w' => convert_switch(&mut cx, k, &line),
            'x' => convert_x(&mut cx, k, &line),
            'd' => convert_diode(&mut cx, k, &line),
            // HSPICE MOS instance parameters ngspice's MOSFETs do not have (`nrg=25 nrb=35`, gate / bulk
            // resistance squares used only with HSPICE RGATEMOD: "unknown parameter (nrg)")
            'm' => {
                let mut toks: Vec<String> = line.split_whitespace().map(|t| t.to_string()).collect();
                if toks.iter().any(|t| matches!(t.to_ascii_lowercase().split_once('=').map(|x| x.0), Some("nrg" | "nrb"))) {
                    toks.retain(|t| !matches!(t.to_ascii_lowercase().split_once('=').map(|x| x.0), Some("nrg" | "nrb")));
                    cx.rule("HSPICE MOS nrg/nrb removed");
                }
                // a 3-terminal MOSFET on an NMOS / PMOS card (`M1 DD GG 0 N-MOSFET`, Diotec / Nexperia LTspice
                // models: "not enough nodes"; LTspice ties the bulk to the source): bulk = source
                if toks.len() >= 5 {
                    let m3 = cx.models.get(&toks[4].to_ascii_lowercase()).map(|m| m.0.clone());
                    let m4 = toks.get(5).and_then(|t| cx.models.get(&t.to_ascii_lowercase())).map(|m| m.0.clone());
                    if matches!(m3.as_deref(), Some("NMOS" | "PMOS")) && m4.is_none() {
                        let s = toks[3].clone();
                        toks.insert(4, s);
                        cx.rule("3-terminal MOSFET->bulk at source");
                    }
                }
                let shunt = mos_shunt(&cx, &toks);
                cx.emit(k, toks.join(" "));
                if let Some(r) = shunt {
                    cx.rule(MOS_SHUNT_RULE);
                    cx.emit(k, r);
                }
            }
            // a positional BJT area after the model (`Q7 N007 N008 N010 0 P 13m temp=27`, LTspice's own LDO macro-models
            // LT1529 / LT3015 / LT1761 ..., 35 regulators): ngspice 47's BJT takes an optional thermal node, its subcircuit
            // expansion then reads the model `P` as a node (`xdut.p`): "could not find a valid modelname". As for diodes: area=
            'q' if {
                let t: Vec<&str> = line.split_whitespace().collect();
                (4..t.len().saturating_sub(1)).any(|i| cx.models.get(&t[i].to_ascii_lowercase()).is_some_and(|m| matches!(m.0.as_str(), "NPN" | "PNP" | "LPNP")) && !t[i + 1].contains('=') && (spice_num(t[i + 1]).is_some() || t[i + 1].starts_with('{')))
            } =>
            {
                let mut t: Vec<String> = line.split_whitespace().map(|s| s.to_string()).collect();
                if let Some(i) = (4..t.len() - 1).find(|&i| cx.models.get(&t[i].to_ascii_lowercase()).is_some_and(|m| matches!(m.0.as_str(), "NPN" | "PNP" | "LPNP")) && !t[i + 1].contains('=') && (spice_num(&t[i + 1]).is_some() || t[i + 1].starts_with('{'))) {
                    t[i + 1] = format!("area={}", t[i + 1]);
                }
                cx.rule("positional BJT area->area=");
                cx.emit(k, t.join(" "));
            }
            // PSpice `Fsh VDD VSS VALUE={I(Vsh)*(V(ctl)-1)+500n}` (MAX44280): a behavioural current, as on a G source
            'f' | 'h' if after_keyword(&line, "value").is_some() && !line.to_ascii_lowercase().contains(" poly") => {
                cx.rule("F/H VALUE=->E/G VALUE=");
                let l2 = format!("{}{}", if first_lower(&line).starts_with('f') { 'G' } else { 'E' }, line);
                convert_eg(&mut cx, k, &l2);
            }
            'f' | 'h' => {
                // `FCC 0 132 POLY 1 VMI ...` (count without parentheses, Harris HA / HFA macros, as on E / G): "no left paren after POLY"
                let l1 = poly_count_parens(&line).unwrap_or_else(|| line.clone());
                if l1 != line {
                    cx.rule("POLY n->POLY(n)");
                }
                let l2 = poly_pad(&mut cx, &l1, 1);
                cx.emit(k, l2);
            }
            // LTspice `K7 L1 L3 L2 L4 0.9999`: one coefficient for any number of inductors (Würth transformers);
            // ngspice couples two: every pair gets its own K ("unknown parameter (0.9999)")
            // PSpice / Micro-Cap lossy line `T A1 A2 B1 B2 RG6/U len=1` on a `.model RG6/U TRN(R= L= G= C=)` (OrCAD
            // tline.lib: RG58/U ... coax cables, ~60 entries): ngspice's T is lossless (Z0, TD). Without a shunt conductance it is
            // the LTRA line (O), with one TXL (the Y device), which is for transients only: its AC analysis passes nothing on. Both
            // want grounded references (an LTRA line with floating ones has 5 MV on them at DC): the ports go through VCVS / CCCS pairs
            't' if {
                let t = split_tokens(&line);
                t.len() >= 6 && !line.to_ascii_lowercase().contains("z0=") && !line.to_ascii_lowercase().contains("td=") && cx.models.get(&t[5].to_ascii_lowercase()).map(|m| m.0 == "TRN").unwrap_or(false)
            } =>
            {
                let t = split_tokens(&line);
                let (a1, a2, b1, b2) = (&t[1], &t[2], &t[3], &t[4]);
                let params = cx.models.get(&t[5].to_ascii_lowercase()).map(|m| m.1.clone()).unwrap_or_default();
                let len = t[6..].iter().find_map(|x| x.split_once('=').filter(|(a, _)| a.eq_ignore_ascii_case("len")).map(|(_, b)| b.to_string())).unwrap_or_else(|| "1".into());
                let pv = |key: &str| params.iter().find(|p| p.key == key).and_then(|p| p.value.clone()).unwrap_or_else(|| "0".into());
                let wrap = |v: String| if spice_num(&v).is_some() || v.starts_with('{') { v } else { format!("{{{v}}}") };
                let n = t[0].clone();
                let m = format!("bstxl_{}", n.to_ascii_lowercase());
                cx.emit(k, format!("E{n}_a {n}_xa 0 {a1} {a2} 1"));
                cx.emit(k, format!("V{n}_sa {n}_xa {n}_xai 0"));
                cx.emit(k, format!("F{n}_a {a1} {a2} V{n}_sa 1"));
                cx.emit(k, format!("E{n}_b {n}_xb 0 {b1} {b2} 1"));
                cx.emit(k, format!("V{n}_sb {n}_xb {n}_xbi 0"));
                cx.emit(k, format!("F{n}_b {b1} {b2} V{n}_sb 1"));
                if matches!(spice_num(&pv("g")), Some(g) if g == 0.0) && spice_num(&pv("l")) != Some(0.0) {
                    cx.emit(k, format!("O{n} {n}_xai 0 {n}_xbi 0 {m}"));
                    cx.emit(k, format!(".model {m} ltra(R={} L={} C={} len={})", wrap(pv("r")), wrap(pv("l")), wrap(pv("c")), wrap(len)));
                    cx.rule("T + TRN model->LTRA line");
                } else {
                    cx.emit(k, format!("Y{n} {n}_xai 0 {n}_xbi 0 {m}"));
                    cx.emit(k, format!(".model {m} txl(R={} L={} G={} C={} length={})", wrap(pv("r")), wrap(pv("l")), wrap(pv("g")), wrap(pv("c")), wrap(len)));
                    cx.rule("T + TRN model->TXL line");
                }
            }
            'k' if split_tokens(&line).len() >= 5 && !line.contains('=') => {
                let t = split_tokens(&line);
                let kval = t[t.len() - 1].clone();
                let ls = &t[1..t.len() - 1];
                if ls.iter().all(|x| x.chars().next().map(|c| c.eq_ignore_ascii_case(&'l')).unwrap_or(false)) {
                    let mut n = 0;
                    for a in 0..ls.len() {
                        for b in a + 1..ls.len() {
                            n += 1;
                            cx.emit(k, format!("{}_{n} {} {} {kval}", t[0], ls[a], ls[b]));
                        }
                    }
                    cx.rule("K with more than two inductors->pairwise K");
                } else {
                    cx.emit(k, line);
                }
            }
            // `AS1a 6 12 13 8 S1AMOD` with a VSWITCH model (Fairchild HUF MOSFETs): a voltage-controlled switch
            'a' if split_tokens(&line).get(5).and_then(|m| cx.models.get(&m.to_ascii_lowercase())).map(|m| m.0 == "VSWITCH").unwrap_or(false) && !line.contains('%') => {
                convert_switch(&mut cx, k, &line);
            }
            // LTspice VARISTOR A-device (`A2 N010 0 N002 N002 N002 N002 3 N002 VARISTOR`, LTspice's own regulator
            // models): conducts between pins 7 and 8 above the breakdown voltage V(pin1, pin2), through Rclamp
            // (default 1 Ω). LTspice does not document it: approximate.
            'a' if split_tokens(&line).get(9).map(|t| t.eq_ignore_ascii_case("varistor")).unwrap_or(false) => {
                let t = split_tokens(&line);
                let rc = t.iter().skip(10).find_map(|x| x.split_once('=').filter(|(a, _)| a.eq_ignore_ascii_case("rclamp")).map(|(_, b)| b.to_string())).unwrap_or_else(|| "1".into());
                let rc = if spice_num(&rc).is_some() { rc } else { format!("{{{}}}", strip_braces(&rc)) };
                let (o, c) = (&t[7], &t[8]);
                let vb = format!("abs(V({},{}))", t[1], t[2]);
                // (1 pS leakage: a flat zero-current region left the matrix singular below breakdown)
                cx.emit(k, format!("B{} {o} {c} I=(V({o},{c}) - max(min(V({o},{c}), {vb}), -{vb}))/{rc} + 1e-12*V({o},{c})", t[0]));
                cx.rule("LTspice VARISTOR->B-source (approximate)");
            }
            'a' => {
                if line.contains('%') || line.contains('[') || is_xspice_a(&cx, &line) {
                    cx.emit(k, line);
                } else if split_tokens(&line).get(9).map(|t| t.eq_ignore_ascii_case("ota")).unwrap_or(false) {
                    convert_ota(&mut cx, k, &line);
                } else if split_tokens(&line).get(9).map(|t| matches!(t.to_ascii_lowercase().as_str(), "schmitt" | "and" | "or" | "xor" | "buf" | "inv")).unwrap_or(false) {
                    convert_ltgate(&mut cx, k, &line);
                } else if let Some((ls, rule)) = crate::digital::lt_special_adevice(&line) {
                    // LTspice MODULATOR / SAMPLEHOLD / VARISTOR (crate::digital)
                    for l in ls {
                        cx.emit(k, l);
                    }
                    cx.rule(&rule);
                    cx.note(k, format!("{}: {rule}. LTspice documents the pins, not the equations.", line.split_whitespace().next().unwrap_or("A")), &line);
                } else {
                    let ty = split_tokens(&line).into_iter().find(|t| is_ltspice_a_type(t)).unwrap_or_else(|| "?".into());
                    cx.err(k, format!("LTspice A-device `{}` ({}) has no ngspice equivalent in the converter.", line.split_whitespace().next().unwrap_or("A"), ty), &line);
                    cx.emit(k, format!("* unsupported: {line}"));
                }
            }
            'u' => {
                cx.err(k, crate::digital::unsupported_reason(&line), &line);
                cx.emit(k, format!("* unsupported: {line}"));
            }
            _ => cx.emit(k, line),
        }
    }
    let _ = needs_prelude;
    // SkyWater sky130 cells give L / W in microns: the PDK's sky130.lib.spice sets `.option scale=1.0u`, which the
    // extracted cell files leave out (commented: `*.option scale=1.0u`), so no bin of the binned models matched
    // ("could not find a valid modelname", ~300 entries)
    // (only copies that give L in microns: some repositories converted the cells to metres)
    let sky = cx.out.deck.lines.iter().any(|l| {
        first_lower(l) == ".subckt"
            && l.to_ascii_lowercase().contains("sky130_fd_pr__")
            && parse_subckt_header(l).map(|h| h.3.iter().any(|p| p.key == "l" && p.value.as_deref().and_then(spice_num).map(|v| v > 1e-3).unwrap_or(false))).unwrap_or(false)
    }) &&
        // (the PDK's leaf devices are pre-scaled by `deck::pdk_scaled` (`l={((l)>1e-3)?((l)*1e-6):(l)}`): a global scale on top
        // would shrink them a second time. The RF cells (`sky130_fd_pr__rf_nfet_01v8_aM02W1p65L0p15`, ~70) give the nfet
        // subcircuit a header `l` / `w` through the converter's undeclared-instance-parameter rule and used to land here)
        !cx.out.deck.lines.iter().any(|l| l.contains("*1e-6):(l)"));
    apply_renames(&mut cx);
    order_params(&mut cx.out);
    if sky {
        cx.out.deck.lines.insert(0, ".option scale=1e-6".into());
        cx.out.deck.origin.insert(0, None);
        cx.rule("sky130 .option scale=1.0u");
    }
    // BENCH hook: ngspice-intolerant vendor values (BV=0, 0/0 divisors), see repair.rs
    crate::repair::repair(&mut cx.out);
    cx.out
}

/// LTspice allows `.param` cards in any order (forward references); ngspice evaluates them in
/// order. Within each scope (top level, every subcircuit body), move the `.param` cards to the
/// start of the scope in dependency order.
fn order_params(out: &mut Converted) {
    let lines = std::mem::take(&mut out.deck.lines);
    let origin = std::mem::take(&mut out.deck.origin);
    let mut res: Vec<(String, Option<(usize, usize)>)> = Vec::with_capacity(lines.len());
    // scope stack: (index in res where the scope's params go, params collected)
    let mut stack: Vec<(usize, Vec<(String, Option<(usize, usize)>)>)> = vec![(0, vec![])];
    let mut moved = false;
    for (l, o) in lines.into_iter().zip(origin) {
        let w = first_lower(&l);
        if w == ".param" {
            stack.last_mut().unwrap().1.push((l, o));
            continue;
        }
        if w == ".ends" {
            let (at, ps) = stack.pop().unwrap_or((0, vec![]));
            moved |= insert_ordered(&mut res, at, ps);
            if stack.is_empty() {
                stack.push((res.len(), vec![]));
            }
            res.push((l, o));
            continue;
        }
        res.push((l, o));
        if w == ".subckt" {
            stack.push((res.len(), vec![]));
        }
    }
    while let Some((at, ps)) = stack.pop() {
        let at = at.min(res.len());
        moved |= insert_ordered(&mut res, at, ps);
    }
    if moved {
        *out.rules.entry("params reordered (forward references)".into()).or_insert(0) += 1;
    }
    for (l, o) in res {
        out.deck.push(l, o);
    }
}

/// Insert `.param` cards at `at` sorted so every card comes after the cards defining the names it
/// uses. Returns true when the order changed.
fn insert_ordered(res: &mut Vec<(String, Option<(usize, usize)>)>, at: usize, ps: Vec<(String, Option<(usize, usize)>)>) -> bool {
    if ps.is_empty() {
        return false;
    }
    let defs: Vec<Vec<String>> = ps.iter().map(|(l, _)| param_assignments(l).into_iter().map(|(a, _)| a.to_ascii_lowercase()).collect()).collect();
    let uses: Vec<Vec<String>> = ps
        .iter()
        .map(|(l, _)| {
            let rhs: String = param_assignments(l).into_iter().map(|(_, b)| b).collect::<Vec<_>>().join(" ");
            let mut v = vec![];
            let mut cur = String::new();
            for c in rhs.chars().chain(std::iter::once(' ')) {
                if c.is_ascii_alphanumeric() || c == '_' {
                    cur.push(c.to_ascii_lowercase());
                } else if !cur.is_empty() {
                    if !cur.chars().next().unwrap().is_ascii_digit() {
                        v.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                }
            }
            v
        })
        .collect();
    let n = ps.len();
    let mut done = vec![false; n];
    let mut order = vec![];
    for _ in 0..n {
        let mut progressed = false;
        for i in 0..n {
            if done[i] {
                continue;
            }
            let ready = uses[i].iter().all(|u| (0..n).all(|j| j == i || done[j] || !defs[j].contains(u)));
            if ready {
                done[i] = true;
                order.push(i);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    for i in 0..n {
        if !done[i] {
            order.push(i); // cycle: keep the vendor order
        }
    }
    let changed = order.iter().enumerate().any(|(k, i)| k != *i);
    let mut ps: Vec<Option<(String, Option<(usize, usize)>)>> = ps.into_iter().map(Some).collect();
    let ins: Vec<(String, Option<(usize, usize)>)> = order.into_iter().map(|i| ps[i].take().unwrap()).collect();
    let tail = res.split_off(at);
    res.extend(ins);
    res.extend(tail);
    changed
}

/// Rewrite `I(old)` -> `I(new)` in the lines emitted since the current subcircuit started.
fn apply_renames(cx: &mut Ctx) {
    if cx.renames.is_empty() {
        cx.sub_start = cx.out.deck.lines.len();
        return;
    }
    let ren = std::mem::take(&mut cx.renames);
    for l in cx.out.deck.lines[cx.sub_start..].iter_mut() {
        if !l.to_ascii_lowercase().contains("i(") {
            continue;
        }
        let mut s = l.clone();
        for (old, new) in &ren {
            let pat = format!("i({})", old.to_ascii_lowercase());
            let mut out = String::new();
            let mut rest = s.as_str();
            loop {
                match rest.to_ascii_lowercase().find(&pat) {
                    Some(p) => {
                        let ok_before = p == 0 || !rest.as_bytes()[p - 1].is_ascii_alphanumeric();
                        out.push_str(&rest[..p]);
                        if ok_before {
                            out.push_str(&format!("I({new})"));
                        } else {
                            out.push_str(&rest[p..p + pat.len()]);
                        }
                        rest = &rest[p + pat.len()..];
                    }
                    None => {
                        out.push_str(rest);
                        break;
                    }
                }
            }
            s = out;
        }
        *l = s;
    }
    cx.rule("I(E..)->I(BE..) references");
    cx.sub_start = cx.out.deck.lines.len();
}

/// XSPICE flip-flops (`d_dff`, `d_jkff`, `d_srff`, `d_tff`, `d_dlatch`, `d_srlatch`) have active-high set and reset. Some libraries
/// (the KiCad `Digital Logic/*.LIB` 163-family counters: `ad d clk h h q qb ls_dff` + `al h high`, `.model high d_pullup`) tie both
/// to a `d_pullup` node, which holds the flip-flop set and reset for ever: the output is unknown and the counter never counts. A
/// node that a `d_pullup` drives and that goes nowhere else but into set / reset inputs of such flip-flops is meant to be inactive:
/// the pull-up becomes a `d_pulldown` (own model `<name>_pd` in the same subcircuit). Returns the deck and the number of pull-ups changed.
fn tie_flop_presets_low(src: &Deck) -> Option<(Deck, usize)> {
    if !src.lines.iter().any(|l| l.to_ascii_lowercase().contains("d_pullup")) {
        return None;
    }
    // model name -> type (the first .model of that name)
    let mut mtype: HashMap<String, String> = HashMap::new();
    for l in &src.lines {
        if first_lower(l) == ".model" {
            let t: Vec<&str> = l.split_whitespace().collect();
            if t.len() >= 3 {
                let ty = t[2].split('(').next().unwrap_or("").to_ascii_lowercase();
                mtype.entry(t[1].split('(').next().unwrap_or("").to_ascii_lowercase()).or_insert(ty);
            }
        }
    }
    // (token index of set, of reset) after the element name at index 0
    let preset_pins = |ty: &str| -> Option<(usize, usize)> {
        Some(match ty {
            "d_dff" => (3, 4),
            "d_jkff" | "d_srff" => (4, 5),
            "d_tff" | "d_dlatch" => (3, 4),
            "d_srlatch" => (4, 5),
            _ => return None,
        })
    };
    // scope of every line: 0 = top level, then one id per .subckt
    let mut scope_of = vec![0usize; src.lines.len()];
    let mut stack = vec![0usize];
    let mut next = 1usize;
    for (k, l) in src.lines.iter().enumerate() {
        let w = first_lower(l);
        if w == ".subckt" {
            stack.push(next);
            next += 1;
            scope_of[k] = *stack.last().unwrap();
        } else if w == ".ends" {
            scope_of[k] = *stack.last().unwrap();
            if stack.len() > 1 {
                stack.pop();
            }
        } else {
            scope_of[k] = *stack.last().unwrap();
        }
    }
    // pull-up cards: (line, scope, node, model)
    let mut pullups: Vec<(usize, usize, String, String)> = vec![];
    for (k, l) in src.lines.iter().enumerate() {
        let t: Vec<&str> = l.split_whitespace().collect();
        if t.len() == 3 && t[0].starts_with(['a', 'A']) && mtype.get(&t[2].to_ascii_lowercase()).is_some_and(|m| m == "d_pullup") {
            pullups.push((k, scope_of[k], t[1].to_ascii_lowercase(), t[2].to_string()));
        }
    }
    let mut fix: Vec<(usize, String)> = vec![];
    for (pk, sc, node, model) in &pullups {
        let mut flop_uses = 0;
        let mut other = false;
        for (k, l) in src.lines.iter().enumerate() {
            if scope_of[k] != *sc || k == *pk || l.trim_start().starts_with(['*', '.']) {
                continue;
            }
            let t: Vec<&str> = l.split_whitespace().collect();
            let hits: Vec<usize> = (1..t.len()).filter(|&i| t[i].to_ascii_lowercase() == *node).collect();
            if hits.is_empty() {
                continue;
            }
            let pins = if t[0].starts_with(['a', 'A']) { t.last().and_then(|m| mtype.get(&m.to_ascii_lowercase())).and_then(|ty| preset_pins(ty)) } else { None };
            match pins {
                Some((s, r)) if hits.iter().all(|&i| i == s || i == r) => flop_uses += hits.len(),
                _ => other = true,
            }
        }
        if flop_uses > 0 && !other {
            fix.push((*pk, model.clone()));
        }
    }
    if fix.is_empty() {
        return None;
    }
    let mut lines = vec![];
    let mut origin = vec![];
    let mut defined: std::collections::HashSet<(usize, String)> = Default::default();
    for (k, l) in src.lines.iter().enumerate() {
        let o = src.origin.get(k).cloned().unwrap_or(None);
        match fix.iter().find(|(f, _)| *f == k) {
            Some((_, model)) => {
                let t: Vec<&str> = l.split_whitespace().collect();
                lines.push(format!("{} {} {}_pd", t[0], t[1], model));
                origin.push(o);
                if defined.insert((scope_of[k], model.to_ascii_lowercase())) {
                    lines.push(format!(".model {model}_pd d_pulldown"));
                    origin.push(o);
                }
            }
            None => {
                lines.push(l.clone());
                origin.push(o);
            }
        }
    }
    Some((Deck { lines, origin, ..empty_like(src) }, fix.len()))
}

pub(crate) fn first_lower(s: &str) -> String {
    s.split_whitespace().next().unwrap_or("").to_ascii_lowercase()
}

fn is_ltspice_a_type(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "and" | "or" | "xor" | "buf" | "inv" | "dflop" | "srflop" | "schmitt" | "schmtbuf" | "schmtinv" | "phasedet" | "modulate" | "modulator" | "samplehold" | "varistor" | "ota" | "counter" | "diffschmtbuf" | "diffschmtinv" | "diffschmitt" | "buf1" | "inv1"
    )
}

fn is_xspice_a(cx: &Ctx, line: &str) -> bool {
    split_tokens(line).last().map(|t| cx.models.contains_key(&t.to_ascii_lowercase())).unwrap_or(false)
}

/// `.param a=1 b={x}` -> [(a, 1), (b, {x})].
/// A device named like its own model inside a subcircuit (`DBD S D DBD 1838480u` + `.MODEL DBD D(...)` in the
/// Vishay MOSFET models) makes ngspice's subcircuit expansion lose the model ("could not find a valid modelname");
/// the model is renamed `<name>_mdl` in that subcircuit. Returns None when nothing clashes.
/// ngspice 47 cannot instantiate a subcircuit that has parameters when its name contains `-`, `.`, `/` or any
/// other non-identifier character ("unknown subckt: x1 n 0 s20k175/sie 0", in every compat mode; the same
/// subcircuit without parameters works). EPCOS / Siemens SIOV varistors `S20K175/SIE`, TDK `B72...`, many
/// `NAME-Q1` parts: about 1,000 catalog entries. Such subcircuits get an identifier name (definition and every
/// X reference in the deck); a top-level one keeps its vendor name as a parameterless wrapper, so benches and
/// Simulate still instantiate the vendor name (with the parameter defaults).
/// A deck with `src`'s metadata (missing names, encryption, resolver notes) and no lines.
fn empty_like(src: &Deck) -> Deck {
    Deck { lines: vec![], origin: vec![], ..src.clone() }
}

/// A `{...}` expression of this card uses a plain name that no `.param`, subcircuit parameter or global defines (functions
/// followed by `(`, numbers with suffixes and the usual constants are not names).
fn braces_use_undefined(line: &str, scope: &std::collections::HashSet<String>) -> bool {
    let known = ["pi", "temp", "temper", "time", "true", "false", "vt", "e", "tnom"];
    let b: Vec<char> = line.chars().collect();
    let mut depth = 0usize;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth = depth.saturating_sub(1);
        } else if depth > 0 && (c.is_ascii_digit() || c == '.') {
            // a number with its suffix / exponent
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '.' || ((b[i] == '+' || b[i] == '-') && i > 0 && matches!(b[i - 1], 'e' | 'E'))) {
                i += 1;
            }
            continue;
        } else if depth > 0 && (c.is_ascii_alphabetic() || c == '_') {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            let id: String = b[st..i].iter().collect::<String>().to_ascii_lowercase();
            let mut j = i;
            while j < b.len() && b[j] == ' ' {
                j += 1;
            }
            if b.get(j) != Some(&'(') && !known.contains(&id.as_str()) && !scope.contains(&id) {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

/// TI PSpice exports write `X_U1 a b c name PARAMS: PARAMS: VDD=1 VSS=0` (the generator repeats the keyword); PSpice
/// ignores the second one, ngspice then reads the subcircuit name as the token before the second `params:` and stops
/// with "unknown subckt" (TI switchers: srlatchrhp_basic_gen, delay, forward_tps54x8xavg, ... ~70 regulators).
fn collapse_params_keyword(src: &Deck) -> Option<(Deck, usize)> {
    let mut lines = src.lines.clone();
    let mut n = 0;
    for l in lines.iter_mut() {
        if !first_lower(l).starts_with('x') {
            continue;
        }
        let toks = split_tokens(l);
        if toks.iter().filter(|t| t.eq_ignore_ascii_case("params:")).count() < 2 {
            continue;
        }
        let mut seen = false;
        let kept: Vec<String> = toks
            .into_iter()
            .filter(|t| {
                if t.eq_ignore_ascii_case("params:") {
                    return !std::mem::replace(&mut seen, true);
                }
                true
            })
            .collect();
        *l = kept.join(" ");
        n += 1;
    }
    (n > 0).then(|| (Deck { lines, origin: src.origin.clone(), ..empty_like(src) }, n))
}

fn rename_param_subckts(src: &Deck) -> Option<Deck> {
    let bad = |n: &str| n.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '_'));
    let mut map: Vec<(String, String)> = vec![];
    let mut taken: std::collections::HashSet<String> = src.lines.iter().filter(|l| first_lower(l) == ".subckt").filter_map(|l| l.split_whitespace().nth(1).map(|s| s.to_ascii_lowercase())).collect();
    // a `.param` card in the body makes ngspice treat the subcircuit as parameterised too (Würth MLCCs:
    // `.subckt 0402X5R_2-2uF_885012105007 1 2` + `.param C0=...`)
    let mut body_params: std::collections::HashSet<String> = Default::default();
    let mut stack: Vec<String> = vec![];
    for l in &src.lines {
        match first_lower(l).as_str() {
            ".subckt" => stack.push(l.split_whitespace().nth(1).unwrap_or("").to_ascii_lowercase()),
            ".ends" => {
                stack.pop();
            }
            ".param" => {
                if let Some(s) = stack.last() {
                    body_params.insert(s.clone());
                }
            }
            _ => {}
        }
    }
    for l in &src.lines {
        if first_lower(l) != ".subckt" {
            continue;
        }
        let Some((name, _, _, params)) = parse_subckt_header(l) else { continue };
        if (params.is_empty() && !body_params.contains(&name.to_ascii_lowercase())) || !bad(&name) || map.iter().any(|(a, _)| a.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let base: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
        let mut new = format!("{base}_p");
        let mut i = 2;
        while taken.contains(&new.to_ascii_lowercase()) {
            new = format!("{base}_p{i}");
            i += 1;
        }
        taken.insert(new.to_ascii_lowercase());
        map.push((name, new));
    }
    if map.is_empty() {
        return None;
    }
    let find = |t: &str| map.iter().find(|(a, _)| a.eq_ignore_ascii_case(t)).map(|(_, b)| b.clone());
    let mut out = empty_like(src);
    let mut depth = 0;
    let mut wrap: Option<(String, Vec<String>, String, Option<(usize, usize)>)> = None;
    for (l, o) in src.lines.iter().zip(src.origin.iter()) {
        let w = first_lower(l);
        let toks: Vec<&str> = l.split_whitespace().collect();
        if w == ".subckt" {
            depth += 1;
            if let Some(new) = toks.get(1).and_then(|n| find(n)) {
                if depth == 1 {
                    let pins = parse_subckt_header(l).map(|h| h.1).unwrap_or_default();
                    wrap = Some((toks[1].to_string(), pins, new.clone(), *o));
                }
                let mut t2: Vec<String> = toks.iter().map(|s| s.to_string()).collect();
                t2[1] = new;
                out.push(t2.join(" "), *o);
                continue;
            }
        } else if w == ".ends" {
            depth -= 1;
            out.push(l.clone(), *o);
            if depth == 0 {
                if let Some((orig, pins, new, wo)) = wrap.take() {
                    out.push(format!(".subckt {orig} {}", pins.join(" ")), wo);
                    out.push(format!("X_{new}_w {} {new}", pins.join(" ")), wo);
                    out.push(".ends".to_string(), wo);
                }
            }
            continue;
        } else if w.starts_with('x') && toks.len() > 2 {
            // the subcircuit name: the last token before `params:` / the first `k=v`
            let head = toks.iter().take_while(|t| !t.contains('=') && !t.to_ascii_lowercase().starts_with("params:")).count();
            if head >= 2 {
                if let Some(new) = find(toks[head - 1]) {
                    let t2: Vec<String> = toks.iter().enumerate().map(|(i, s)| if i == head - 1 { new.clone() } else { s.to_string() }).collect();
                    out.push(t2.join(" "), *o);
                    continue;
                }
            }
        }
        out.push(l.clone(), *o);
    }
    Some(out)
}

/// Micro-Cap digital interface devices (Digio.lib `ATOD_*` / `DTOA_*`, the TI `dig_io.lib` ones, ~230 entries):
/// `O1 A DGND DO74 DGTLNET=D IO_STD` reads the analog node A (against DGND) into the digital net D with the levels of a
/// `DOUTPUT` model, `N1 A DGND DPWR DIN74 DGTLNET=D IO_STD` drives A from D through the state resistances of a `DINPUT`
/// model (`sNrlo` to the low node, `sNrhi` to the high node). Lowered to an XSPICE `adc_bridge` (in_low = top of the
/// "0" ranges, in_high = bottom of the "1" ranges) and to a `dac_bridge` whose 0 / 1 V output blends the two state
/// resistances of "0" and "1" (exact at a settled level; the switching times `sNtsw` are not modelled).
fn lower_microcap_interfaces(src: &Deck) -> Option<(Deck, usize)> {
    // model name (lower) -> (type lower, params)
    let mut models: HashMap<String, (String, Vec<Param>)> = HashMap::new();
    for l in &src.lines {
        if first_lower(l) == ".model" {
            if let Some((n, t, _, p)) = parse_model_card(l) {
                if matches!(t.to_ascii_lowercase().as_str(), "doutput" | "dinput") {
                    models.insert(n.to_ascii_lowercase(), (t.to_ascii_lowercase(), p));
                }
            }
        }
    }
    if models.is_empty() {
        return None;
    }
    let num = |p: &[Param], key: &str| p.iter().find(|x| x.key == key).and_then(|x| x.value.as_deref()).and_then(|v| spice_num(v.trim()));
    let sname = |p: &[Param], i: usize| p.iter().find(|x| x.key == format!("s{i}name")).and_then(|x| x.value.clone()).map(|v| v.trim_matches('"').to_string());
    let mut out = Deck { ..empty_like(src) };
    let mut n_conv = 0;
    for (k, l) in src.lines.iter().enumerate() {
        let w = first_lower(l);
        let first = w.chars().next().unwrap_or(' ');
        if !(first == 'o' || first == 'n') || !l.to_ascii_lowercase().contains("dgtlnet=") {
            out.push(l.clone(), src.origin[k]);
            continue;
        }
        let t = split_tokens(l);
        let Some(mi) = (1..t.len()).find(|&i| models.contains_key(&t[i].to_ascii_lowercase())) else {
            out.push(l.clone(), src.origin[k]);
            continue;
        };
        let dnet = t.iter().find_map(|x| x.to_ascii_lowercase().strip_prefix("dgtlnet=").map(|_| x[8..].to_string()));
        let Some(dnet) = dnet else {
            out.push(l.clone(), src.origin[k]);
            continue;
        };
        let (mty, mp) = models[&t[mi].to_ascii_lowercase()].clone();
        let nodes = &t[1..mi];
        let n = t[0].clone();
        let o = src.origin[k];
        if mty == "doutput" && nodes.len() >= 2 {
            let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
            for i in 0..16 {
                let (Some(name), Some(vlo), Some(vhi)) = (sname(&mp, i), num(&mp, &format!("s{i}vlo")), num(&mp, &format!("s{i}vhi"))) else { continue };
                match name.as_str() {
                    "0" => lo = lo.max(vhi),
                    "1" => hi = hi.min(vlo),
                    _ => {}
                }
            }
            if !lo.is_finite() || !hi.is_finite() {
                out.push(l.clone(), o);
                continue;
            }
            let (lo, hi) = if lo > hi { ((lo + hi) / 2.0, (lo + hi) / 2.0) } else { (lo, hi) };
            let (a, r) = (&nodes[0], &nodes[1]);
            out.push(format!("B{n}_ar {n}_ar 0 V=V({a},{r})"), o);
            out.push(format!("A{n}_adc [{n}_ar] [{dnet}] {n}_adcm"), o);
            out.push(format!(".model {n}_adcm adc_bridge(in_low={} in_high={})", fmt_num(lo), fmt_num(hi)), o);
            n_conv += 1;
        } else if mty == "dinput" && nodes.len() >= 2 {
            let find = |want: &str| (0..16).find(|&i| sname(&mp, i).as_deref() == Some(want));
            let (Some(s0), Some(s1)) = (find("0"), find("1")) else {
                out.push(l.clone(), o);
                continue;
            };
            let g = |i: usize, key: &str| num(&mp, &format!("s{i}{key}")).filter(|v| *v > 0.0);
            let (Some(rl0), Some(rl1)) = (g(s0, "rlo"), g(s1, "rlo")) else {
                out.push(l.clone(), o);
                continue;
            };
            let (a, lo_n) = (&nodes[0], &nodes[1]);
            out.push(format!("A{n}_dac [{dnet}] [{n}_s] {n}_dacm"), o);
            out.push(format!(".model {n}_dacm dac_bridge(out_low=0 out_high=1)"), o);
            out.push(format!("B{n}_lo {a} {lo_n} I=V({a},{lo_n})*((1-V({n}_s))/{}+V({n}_s)/{})", fmt_num(rl0), fmt_num(rl1)), o);
            if let (Some(hi_n), Some(rh0), Some(rh1)) = (nodes.get(2), g(s0, "rhi"), g(s1, "rhi")) {
                out.push(format!("B{n}_hi {a} {hi_n} I=V({a},{hi_n})*((1-V({n}_s))/{}+V({n}_s)/{})", fmt_num(rh0), fmt_num(rh1)), o);
            }
            n_conv += 1;
        } else {
            out.push(l.clone(), o);
        }
    }
    (n_conv > 0).then_some((out, n_conv))
}

/// Names a `.param` card defines, also in LTspice's `.param name value` form.
fn param_names_of(l: &str) -> Vec<String> {
    let mut v: Vec<String> = param_assignments(l).into_iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    let t = split_tokens(l);
    if t.len() >= 3 && !t[1].contains('=') {
        v.push(t[1].to_ascii_lowercase());
    }
    v
}

/// An instance argument that only forwards a parameter nothing defines (`XPOT1 A B C potentiometer params: Vpot=100k
/// WiperPos={WiperPos}` in `.subckt 100k A B C`, the Bordodynov potentiometer decades, ~170 entries, "Undefined parameter
/// [wiperpos]"): LTspice takes it from a `.param` of the user's circuit. The argument is left out, the callee's own
/// declared default (`wiperpos=1`) applies.
fn drop_undefined_pass_through(src: &Deck) -> Option<(Deck, usize)> {
    let mut globals: std::collections::HashSet<String> = Default::default();
    let mut depth: usize = 0;
    for l in &src.lines {
        match first_lower(l).as_str() {
            ".subckt" => depth += 1,
            ".ends" => depth = depth.saturating_sub(1),
            ".param" if depth == 0 => globals.extend(param_names_of(l)),
            _ => {}
        }
    }
    let known = ["pi", "temp", "temper", "time", "true", "false", "vt", "e"];
    // names visible in each subcircuit: its own (header + body `.param`s), the globals and, because LTspice and
    // ngspice scope parameters through the instance chain, those of every subcircuit that instantiates it
    let mut ranges: Vec<(usize, usize, String)> = vec![];
    {
        let mut stack: Vec<(usize, String)> = vec![];
        for (k, l) in src.lines.iter().enumerate() {
            match first_lower(l).as_str() {
                ".subckt" => stack.push((k, l.split_whitespace().nth(1).unwrap_or("").to_ascii_lowercase())),
                ".ends" => {
                    if let Some((a, n)) = stack.pop() {
                        ranges.push((a, k, n));
                    }
                }
                _ => {}
            }
        }
    }
    let own: Vec<std::collections::HashSet<String>> = ranges.iter().map(|(a, _, _)| scope_params(&globals, src, *a)).collect();
    let mut callers: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (a, b, _)) in ranges.iter().enumerate() {
        for l in &src.lines[a + 1..*b] {
            if first_lower(l).starts_with('x') {
                let t = split_tokens(l);
                let head = t.iter().take_while(|x| !x.contains('=') && !x.to_ascii_lowercase().starts_with("params:")).count();
                if head >= 2 {
                    callers.entry(t[head - 1].to_ascii_lowercase()).or_default().push(i);
                }
            }
        }
    }
    let visible = |i: usize| -> std::collections::HashSet<String> {
        let mut seen = vec![false; ranges.len()];
        let mut out: std::collections::HashSet<String> = globals.clone();
        let mut todo = vec![i];
        while let Some(j) = todo.pop() {
            if std::mem::replace(&mut seen[j], true) {
                continue;
            }
            out.extend(own[j].iter().cloned());
            if let Some(cs) = callers.get(&ranges[j].2) {
                todo.extend(cs.iter().copied());
            }
        }
        out
    };
    let mut lines = src.lines.clone();
    let mut n = 0;
    for k in 0..lines.len() {
        let w = first_lower(&lines[k]);
        if !w.starts_with('x') || !lines[k].contains('=') {
            continue;
        }
        let toks = split_tokens(&lines[k]);
        let head = toks.iter().take_while(|t| !t.contains('=') && !t.to_ascii_lowercase().starts_with("params:")).count();
        if head < 2 || head >= toks.len() {
            continue;
        }
        // the subcircuit this card sits in (the innermost range)
        let Some(ri) = ranges.iter().enumerate().filter(|(_, (a, b, _))| *a < k && k < *b).min_by_key(|(_, (a, b, _))| b - a).map(|(i, _)| i) else { continue };
        let scope = visible(ri);
        let mut kept: Vec<String> = toks[..head].to_vec();
        let mut dropped = false;
        let mut any_kv = false;
        for t in &toks[head..] {
            let (pre, body) = match t.to_ascii_lowercase().strip_prefix("params:") {
                Some(_) => ("params:", &t[7..]),
                None => ("", &t[..]),
            };
            if body.is_empty() {
                kept.push(pre.to_string());
                continue;
            }
            if let Some((key, v)) = body.split_once('=') {
                let id = v.trim().trim_matches(['{', '}']).trim();
                let is_ident = !id.is_empty() && id.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                let lid = id.to_ascii_lowercase();
                if is_ident && !scope.contains(&lid) && !known.contains(&lid.as_str()) {
                    dropped = true;
                    let _ = key;
                    continue;
                }
                any_kv = true;
            }
            kept.push(t.clone());
        }
        if dropped {
            if !any_kv {
                kept.retain(|t| !t.eq_ignore_ascii_case("params:"));
            }
            lines[k] = kept.join(" ");
            n += 1;
        }
    }
    (n > 0).then(|| (Deck { lines, origin: src.origin.clone(), ..empty_like(src) }, n))
}

/// LTspice scopes parameters dynamically: a top-level `.model DOFF1_T D(bv={BVN})` uses `BVN` of the subcircuit
/// instance that references the model (Allegro ACS102 ..., `.subckt ACS ... params: bvn=670`, ~60 entries; ngspice
/// evaluates a top-level model in the global scope: "Undefined parameter [bvn]"). Such a model moves into every
/// subcircuit that uses it and has the parameter in its header.
fn relocate_scoped_models(src: &Deck) -> Option<Deck> {
    // top-level .param names, subcircuit ranges (header index, end index), top-level model cards
    let mut globals: std::collections::HashSet<String> = Default::default();
    let mut ranges: Vec<(usize, usize)> = vec![];
    let mut models: Vec<(usize, String)> = vec![];
    let mut depth = 0;
    let mut start = 0;
    for (k, l) in src.lines.iter().enumerate() {
        match first_lower(l).as_str() {
            ".subckt" => {
                if depth == 0 {
                    start = k;
                }
                depth += 1;
            }
            ".ends" if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    ranges.push((start, k));
                }
            }
            ".param" if depth == 0 => globals.extend(param_assignments(l).into_iter().map(|(n, _)| n.to_ascii_lowercase())),
            ".model" if depth == 0 && l.contains('{') => {
                if let Some(n) = l.split_whitespace().nth(1) {
                    models.push((k, n.split('(').next().unwrap_or(n).to_ascii_lowercase()));
                }
            }
            _ => {}
        }
    }
    if models.is_empty() || ranges.is_empty() {
        return None;
    }
    let idents_in_braces = |l: &str| -> Vec<String> {
        let mut out = vec![];
        let mut depth = 0;
        let mut cur = String::new();
        for c in l.chars().chain(std::iter::once(' ')) {
            if c == '{' {
                depth += 1;
            } else if c == '}' {
                depth -= 1;
            }
            if depth > 0 && (c.is_ascii_alphanumeric() || c == '_') {
                cur.push(c.to_ascii_lowercase());
            } else if !cur.is_empty() {
                if !cur.starts_with(|d: char| d.is_ascii_digit()) {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
            }
        }
        out
    };
    let mut remove: Vec<usize> = vec![];
    let mut inserts: Vec<(usize, String, Option<(usize, usize)>)> = vec![]; // (after line index, card, origin)
    for (mk, mname) in &models {
        let card = &src.lines[*mk];
        let want: Vec<String> = idents_in_braces(card).into_iter().filter(|n| !globals.contains(n)).collect();
        if want.is_empty() {
            continue;
        }
        let mut placed = false;
        for &(a, b) in &ranges {
            // (header parameters and the subcircuit's own `.param` cards: Infineon IGBTs `.PARAM Ism0 = {A*8.67u}` in the body)
            let mut header_params: std::collections::HashSet<String> = parse_subckt_header(&src.lines[a]).map(|h| h.3.into_iter().map(|p| p.key.to_ascii_lowercase()).collect()).unwrap_or_default();
            for l in &src.lines[a + 1..b] {
                if first_lower(l) == ".param" {
                    header_params.extend(param_names_of(l));
                }
            }
            if !want.iter().any(|n| header_params.contains(n)) {
                continue;
            }
            let uses = (a + 1..b).any(|i| {
                let w = first_lower(&src.lines[i]);
                matches!(w.chars().next(), Some('d' | 'q' | 'm' | 'j' | 'z')) && src.lines[i].split_whitespace().skip(1).any(|t| t.eq_ignore_ascii_case(mname))
            });
            if uses {
                inserts.push((a, card.clone(), src.origin[*mk]));
                placed = true;
            }
        }
        if placed {
            remove.push(*mk);
        }
    }
    if remove.is_empty() {
        return None;
    }
    let mut lines = vec![];
    let mut origin = vec![];
    for (k, l) in src.lines.iter().enumerate() {
        if remove.contains(&k) {
            continue;
        }
        lines.push(l.clone());
        origin.push(src.origin[k]);
        for (a, card, o) in &inserts {
            if *a == k {
                lines.push(card.clone());
                origin.push(*o);
            }
        }
    }
    Some(Deck { lines, origin, ..empty_like(src) })
}

/// LTspice (and Micro-Cap) pass instance parameters into a subcircuit that does not declare them
/// (`.subckt Triodo 1 2 3` using `{MU}`, instantiated as `X1 1 2 3 Triodo MU=60 EX=1.35 ...`: the Koren tube
/// libraries, about 450 entries). ngspice wants them in the header ("Mismatch: 0 formal but 9 actual params",
/// then "Undefined parameter [kp]"). Undeclared keys passed by any instance are added to the header; the default
/// is the first numeric value an instance passes (instances always override it).
fn declare_instance_params(src: &Deck) -> Option<Deck> {
    // subckt (lower) -> keys passed by instances, with a numeric value when one is seen
    let mut passed: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    for l in &src.lines {
        if !first_lower(l).starts_with('x') {
            continue;
        }
        let toks = split_tokens(l);
        let head = toks.iter().take_while(|t| !t.contains('=') && !t.to_ascii_lowercase().starts_with("params:")).count();
        if head < 2 || head == toks.len() {
            continue;
        }
        let e = passed.entry(toks[head - 1].to_ascii_lowercase()).or_default();
        for t in &toks[head..] {
            let t = t.strip_prefix("params:").or_else(|| t.strip_prefix("PARAMS:")).unwrap_or(t);
            if let Some((k, v)) = t.split_once('=') {
                let k = k.trim();
                if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    continue;
                }
                let num = spice_num(v.trim()).map(|_| v.trim().to_string());
                match e.iter_mut().find(|(a, _)| a.eq_ignore_ascii_case(k)) {
                    Some(x) => {
                        if x.1.is_none() {
                            x.1 = num;
                        }
                    }
                    None => e.push((k.to_string(), num)),
                }
            }
        }
    }
    if passed.is_empty() {
        return None;
    }
    let mut lines = src.lines.clone();
    let mut any = false;
    for l in lines.iter_mut() {
        if first_lower(l) != ".subckt" {
            continue;
        }
        let Some((name, _, _, params)) = parse_subckt_header(l) else { continue };
        let Some(keys) = passed.get(&name.to_ascii_lowercase()) else { continue };
        let missing: Vec<String> = keys.iter().filter(|(k, _)| !params.iter().any(|p| p.key.eq_ignore_ascii_case(k))).map(|(k, v)| format!("{k}={}", v.clone().unwrap_or_else(|| "1".into()))).collect();
        if missing.is_empty() {
            continue;
        }
        let has_kw = split_tokens(l).iter().any(|t| t.to_ascii_lowercase().starts_with("params:"));
        *l = format!("{}{} {}", l.trim_end(), if has_kw || !params.is_empty() { "" } else { " params:" }, missing.join(" "));
        any = true;
    }
    any.then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

/// Parameter names that ngspice's numparam reads as its own functions: `.param var=20` then `{1+1/var}` is
/// "Expression err" (tested one by one against ngspice 47; `is`, `if`, `and`, `time`, `temper` are fine).
/// The avalanche BJT macros (`var`, the BJT reverse Early voltage) and tube models use them.
const NUMPARAM_RESERVED: &[&str] = &[
    "var", "exp", "ln", "sqr", "sqrt", "int", "log", "log10", "gauss", "agauss", "nint", "floor", "ceil", "unif", "aunif", "limit", "sgn", "pow", "pwr", "min", "max", "abs", "sin", "cos",
    "tan", "atan", "arctan", "asin", "acos", "sinh", "cosh", "tanh", "ternary_fcn",
];

/// Rename parameters named like numparam functions (see [`NUMPARAM_RESERVED`]) to `<name>_p` in their
/// declarations (`.param`, subcircuit headers, X instance parameters) and in every expression; `.model` keys
/// and device instance keys are left alone (`VAR=` stays the BJT parameter).
fn rename_reserved_params(src: &Deck) -> Option<Deck> {
    let mut declared: Vec<String> = vec![];
    for l in &src.lines {
        let w = first_lower(l);
        if w == ".param" {
            declared.extend(param_assignments(l).into_iter().map(|(k, _)| k.to_ascii_lowercase()));
        } else if w == ".subckt" {
            if let Some((_, _, _, ps)) = parse_subckt_header(l) {
                declared.extend(ps.into_iter().map(|p| p.key));
            }
        }
    }
    let hit: Vec<&str> = NUMPARAM_RESERVED.iter().copied().filter(|r| declared.iter().any(|d| d == r)).collect();
    if hit.is_empty() {
        return None;
    }
    let news: Vec<String> = hit.iter().map(|h| format!("{h}_p")).collect();
    let map: Vec<(&str, &str)> = hit.iter().copied().zip(news.iter().map(|s| s.as_str())).collect();
    let in_braces = |s: &str| -> String {
        let mut out = String::new();
        let mut depth = 0;
        let mut seg = String::new();
        for c in s.chars() {
            match c {
                '{' => {
                    if depth == 0 {
                        out.push_str(&seg);
                        seg.clear();
                    }
                    depth += 1;
                    if depth == 1 {
                        out.push(c);
                    } else {
                        seg.push(c);
                    }
                }
                '}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        out.push_str(&replace_ident(&seg, &map));
                        seg.clear();
                        out.push(c);
                    } else {
                        seg.push(c);
                    }
                }
                _ => seg.push(c),
            }
        }
        if depth > 0 {
            out.push_str(&replace_ident(&seg, &map));
        } else {
            out.push_str(&seg);
        }
        out
    };
    let lines: Vec<String> = src
        .lines
        .iter()
        .map(|l| {
            let w = first_lower(l);
            if w == ".param" || w == ".func" || w.starts_with('x') {
                // keys are parameter names here; the element name / nodes never equal a function name followed by `=`
                let toks: Vec<String> = split_tokens(l);
                let head = if w.starts_with('x') { toks.iter().take_while(|t| !t.contains('=') && !t.to_ascii_lowercase().starts_with("params:")).count() } else { 1 };
                let mut t2: Vec<String> = toks[..head].to_vec();
                t2.extend(toks[head..].iter().map(|t| replace_ident(t, &map)));
                t2.join(" ")
            } else if w == ".subckt" {
                let toks: Vec<String> = split_tokens(l);
                toks.iter().enumerate().map(|(i, t)| if i >= 2 && t.contains('=') { replace_ident(t, &map) } else { t.clone() }).collect::<Vec<_>>().join(" ")
            } else if w.starts_with('b') {
                // B-source: the expression after V= / I=
                match l.find('=') {
                    Some(i) => format!("{}{}", &l[..=i], replace_ident(&in_braces(&l[i + 1..]), &map)),
                    None => l.clone(),
                }
            } else {
                in_braces(l)
            }
        })
        .collect();
    (lines != src.lines).then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

/// Parameters named with digits only (`.subckt AND3_BASIC_GEN A B C Y params: 1=1 0=1 vthresh=500E-3` and the instances that pass
/// `1=1 0=0`: TI's PSpice logic cells in the Bordodynov TPS6xxxx files): ngspice stops on them ("identifier expected",
/// "Mismatch: 1 formal but 3 actual params"). A digit-only name is a number in every expression, so the pair is dropped.
fn drop_numeric_params(src: &Deck) -> Option<Deck> {
    let numeric = |t: &str| t.split_once('=').is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let mut any = false;
    let mut d = empty_like(src);
    for (l, o) in src.lines.iter().zip(src.origin.iter()) {
        let w = first_lower(l);
        if (w == ".subckt" || w.starts_with('x')) && l.split_whitespace().any(numeric) {
            let mut t: Vec<&str> = l.split_whitespace().filter(|t| !numeric(t)).collect();
            if t.last().is_some_and(|x| x.eq_ignore_ascii_case("params:")) {
                t.pop();
            }
            any = true;
            d.push(t.join(" "), *o);
        } else {
            d.push(l.clone(), *o);
        }
    }
    any.then_some(d)
}

/// `name = value` pairs of a card (`.PARAM a= {b+1} c=2`, `PARAMS: Vout_={Vref}`): (name, value, value start, value end) in bytes.
fn scan_assigns(s: &str) -> Vec<(String, String, usize, usize)> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let name = &s[st..i];
            let mut j = i;
            while j < b.len() && b[j] == b' ' {
                j += 1;
            }
            if j < b.len() && b[j] == b'=' && b.get(j + 1) != Some(&b'=') {
                j += 1;
                while j < b.len() && b[j] == b' ' {
                    j += 1;
                }
                let vs = j;
                if j < b.len() && b[j] == b'{' {
                    let mut depth = 0;
                    while j < b.len() {
                        if b[j] == b'{' {
                            depth += 1;
                        } else if b[j] == b'}' {
                            depth -= 1;
                            if depth == 0 {
                                j += 1;
                                break;
                            }
                        }
                        j += 1;
                    }
                } else {
                    while j < b.len() && b[j] != b' ' {
                        j += 1;
                    }
                }
                out.push((name.to_ascii_lowercase(), s[vs..j].to_string(), vs, j));
                i = j;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn idents_of(e: &str) -> Vec<String> {
    let b: Vec<char> = e.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == '_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            let prev_digit = st > 0 && (b[st - 1].is_ascii_digit() || b[st - 1] == '.');
            if b.get(i) != Some(&'(') && !prev_digit {
                out.push(b[st..i].iter().collect::<String>().to_ascii_lowercase());
            }
        } else {
            i += 1;
        }
    }
    out
}

/// A subcircuit header default that depends on itself through the subcircuit's own `.param` cards
/// (`.SUBCKT REF35XX_0 ... PARAMS: Vout_={Vref}` with `.PARAM Vref={VOUTi}` and `.PARAM VOUTi={Vout_}`, the TI REF35xx / REF70xx
/// references): PSpice always has the instance's value, ngspice evaluates the default and stops with "A level depth greater
/// 1000 for dependent parameters". The default becomes 1.
fn break_circular_defaults(src: &Deck) -> Option<Deck> {
    let mut edits: Vec<(usize, String)> = vec![];
    let mut stack: Vec<usize> = vec![];
    for (k, l) in src.lines.iter().enumerate() {
        match first_lower(l).as_str() {
            ".subckt" => stack.push(k),
            ".ends" => {
                let Some(st) = stack.pop() else { continue };
                let hdr = &src.lines[st];
                let defaults = scan_assigns(hdr);
                if defaults.is_empty() {
                    continue;
                }
                // the subcircuit's own .param cards (not those of nested subcircuits: good enough, names rarely clash)
                let mut deps: HashMap<String, Vec<String>> = HashMap::new();
                for j in st + 1..k {
                    if first_lower(&src.lines[j]) == ".param" {
                        for (n, v, _, _) in scan_assigns(&src.lines[j]) {
                            deps.entry(n).or_insert_with(|| idents_of(&v));
                        }
                    }
                }
                let mut new_hdr = hdr.clone();
                let mut changed = false;
                for (n, v, vs, ve) in defaults.iter().rev() {
                    if !v.starts_with('{') {
                        continue;
                    }
                    // reach n again from the default's identifiers?
                    let mut seen: Vec<String> = vec![];
                    // `x={x}` alone is a pass-through of a global of the same name, not a loop
                    let mut todo: Vec<String> = idents_of(v).into_iter().filter(|x| x != n).collect();
                    let mut cyc = false;
                    while let Some(x) = todo.pop() {
                        if x == *n {
                            cyc = true;
                            break;
                        }
                        if seen.contains(&x) {
                            continue;
                        }
                        seen.push(x.clone());
                        if let Some(d) = deps.get(&x) {
                            todo.extend(d.iter().cloned());
                        }
                    }
                    if cyc {
                        new_hdr.replace_range(*vs..*ve, "1");
                        changed = true;
                    }
                }
                if changed {
                    edits.push((st, new_hdr));
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut d = empty_like(src);
    for (k, (l, o)) in src.lines.iter().zip(src.origin.iter()).enumerate() {
        match edits.iter().find(|(s, _)| *s == k) {
            Some((_, h)) => d.push(h.clone(), *o),
            None => d.push(l.clone(), *o),
        }
    }
    Some(d)
}

/// Ways of writing a value that ngspice refuses and PSpice reads:
/// * `TC1=1.42e-3e-3` (Diodes ZXMN6A25DN8): the number ends at the second exponent;
/// * `+ (VTO=1.6 LOT=0.16)` on a `.model` card (Infineon smart switches): a tolerance in its own parentheses, which only a
///   Monte Carlo run uses;
/// * `R 1 2 1 TC= 1.99E-03 (-1.24E-04)` (Intersil op-amps): the second coefficient in parentheses;
/// * `ARCTAN(x)`, PSpice's other name of `ATAN(x)` (Infineon SiC diodes), unless the file defines a function of that name;
/// * `IKF=1+ EG=1.11` on a `.model` card (ST diodes): the `+` of a continuation line whose line break was lost.
fn tidy_values(src: &Deck) -> Option<Deck> {
    let mut lines = src.lines.clone();
    let mut any = false;
    let own = lines.iter().any(|l| l.trim_start().to_ascii_lowercase().strip_prefix(".func").is_some_and(|r| r.trim_start().starts_with("arctan")));
    let mut card = false;
    for l in lines.iter_mut().filter(|l| !l.trim_start().starts_with('*')) {
        let t = l.trim_start().to_ascii_lowercase();
        card = t.starts_with(".model") || (card && (t.starts_with('+') || t.is_empty()));
        if let Some(n) = drop_lost_continuation(l).filter(|_| card) {
            *l = n;
            any = true;
        }
        if !own && l.to_ascii_lowercase().contains("arctan") {
            let n = rename_calls(l, &["arctan"], "atan");
            any |= n != *l;
            *l = n;
        }
        for f in [cut_second_exponent, drop_grouped_tolerance, open_second_tc] {
            if let Some(n) = f(l) {
                *l = n;
                any = true;
            }
        }
    }
    any.then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

/// Bytes of an exponent (`e-3`) at the start of `b`, 0 for none.
fn exponent_len(b: &[u8]) -> usize {
    if !matches!(b.first(), Some(b'e' | b'E')) {
        return 0;
    }
    let sign = usize::from(matches!(b.get(1), Some(b'+' | b'-')));
    let digits = b[1 + sign..].iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 { 0 } else { 1 + sign + digits }
}

fn drop_lost_continuation(l: &str) -> Option<String> {
    let mut any = false;
    let words: Vec<&str> = l
        .split(' ')
        .map(|w| match w.trim_end().strip_suffix('+') {
            Some(v) if v.split_once('=').is_some_and(|(_, n)| n.parse::<f64>().is_ok()) => {
                any = true;
                v
            }
            _ => w,
        })
        .collect();
    any.then(|| words.join(" "))
}

fn cut_second_exponent(l: &str) -> Option<String> {
    let b = l.as_bytes();
    let mut i = 0;
    let mut out: Option<(usize, usize)> = None;
    while i < b.len() {
        let fresh = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || matches!(b[i - 1], b'_' | b'.' | b'$' | b'#'));
        if !fresh || !(b[i].is_ascii_digit() || b[i] == b'.') {
            i += 1;
            continue;
        }
        let m = b[i..].iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
        let e1 = exponent_len(&b[i + m..]);
        let end = i + m + e1;
        let e2 = if e1 > 0 { exponent_len(&b[end..]) } else { 0 };
        if e2 > 0 && !b.get(end + e2).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
            out = Some((end, end + e2));
            break;
        }
        i = end.max(i + 1);
    }
    let (a, z) = out?;
    let n = format!("{}{}", &l[..a], &l[z..]);
    Some(cut_second_exponent(&n).unwrap_or(n))
}

fn drop_grouped_tolerance(l: &str) -> Option<String> {
    if first_lower(l) != ".model" {
        return None;
    }
    // an innermost group `( NAME=VALUE LOT=VALUE )`, spaces around `=` allowed
    for (a, _) in l.match_indices('(') {
        let Some(len) = l[a + 1..].find(['(', ')']) else { break };
        let z = a + 1 + len;
        if !l[z..].starts_with(')') {
            continue;
        }
        let group = l[a + 1..z].replace('=', " = ");
        let w: Vec<&str> = group.split_whitespace().collect();
        if let [name, "=", value, tol, "=", _] = w[..] {
            if matches!(tol.to_ascii_lowercase().as_str(), "lot" | "dev") {
                let n = format!("{} {name}={value} {}", &l[..a], &l[z + 1..]);
                return Some(drop_grouped_tolerance(&n).unwrap_or(n));
            }
        }
    }
    None
}

fn open_second_tc(l: &str) -> Option<String> {
    if !l.trim_start().starts_with(['R', 'r']) {
        return None;
    }
    let tc = l.to_ascii_lowercase().find(" tc")?;
    let a = tc + l[tc..].find('(')?;
    let z = a + l[a..].find(')')?;
    // `TC = number (number)` and nothing else between
    let first = l[tc + 3..a].trim().strip_prefix('=')?.trim();
    let second = l[a + 1..z].trim();
    (spice_num(first).is_some() && spice_num(second).is_some()).then(|| format!("{} TC={first},{second}{}", &l[..tc], &l[z + 1..]))
}

/// The same `.model` name defined in two scopes (`RMOD2 RES (TC1={TC1})` in BANDGAP_0 and `RMOD2 RES (TC1={RG_Tc})` in GAINSET_0
/// of the TI REF70xx references; `DZ` in three comparators inside ROHM's BD46xx detectors; a card of a block beside a top-level
/// one): each scope sees its own, but the converter keeps one model per name, and the last card's values went into all of them
/// (BD46382 stuck low at 5 V). The copies in all but one scope get the subcircuit's name as a suffix, on the card and on the
/// tokens that name it, down to the blocks inside that define the name themselves. The top-level card, else the first, keeps it.
/// Only the model position of a card is read: a net may have the name of a model (a switcher's `SW` pin).
fn scope_duplicate_models(src: &Deck) -> Option<Deck> {
    // scope 0 is the top level; the others are (first line, last line, enclosing scope)
    let mut scopes: Vec<(usize, usize, usize)> = vec![(0, src.lines.len(), 0)];
    let mut of_line = vec![0usize; src.lines.len()];
    let mut open = vec![0usize];
    for (k, l) in src.lines.iter().enumerate() {
        let w = first_lower(l);
        if w == ".subckt" {
            scopes.push((k, src.lines.len(), *open.last().unwrap()));
            open.push(scopes.len() - 1);
        }
        of_line[k] = *open.last().unwrap();
        if w == ".ends" && open.len() > 1 {
            scopes[open.pop().unwrap()].1 = k;
        }
    }
    // name -> the scopes that define it, in line order, with the cards of each
    let mut names: Vec<String> = vec![];
    let mut seen: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (k, l) in src.lines.iter().enumerate() {
        if first_lower(l) != ".model" {
            continue;
        }
        let Some(n) = l.split_whitespace().nth(1).map(|n| n.to_ascii_lowercase()) else { continue };
        let v = seen.entry(n.clone()).or_insert_with(|| {
            names.push(n);
            vec![]
        });
        match v.iter_mut().find(|(s, _)| *s == of_line[k]) {
            Some((_, t)) => *t += &format!("\n{}", l.to_ascii_lowercase()),
            None => v.push((of_line[k], l.to_ascii_lowercase())),
        }
    }
    // the first token of a card that can be its model
    let model_at = |t: &[&str]| -> usize {
        let known = |i: usize| t.get(i).is_some_and(|x| seen.contains_key(&x.to_ascii_lowercase()));
        match t.first().and_then(|x| x.chars().next()).map(|c| c.to_ascii_lowercase()) {
            Some('.') if t[0].eq_ignore_ascii_case(".model") => 1,
            Some('d' | 'r' | 'c' | 'l' | 'k') => 3,
            Some('j' | 'z' | 'w') => 4,
            Some('q' | 'm') => 4 + usize::from(known(5)),
            Some('s' | 't' | 'o') => 5,
            Some('a' | 'u' | 'n' | 'y' | 'p') => 2,
            _ => usize::MAX,
        }
    };
    let mut lines = src.lines.clone();
    let mut any = false;
    for n in &names {
        let defs = &seen[n];
        // the card texts must differ, else the copies are the same model and nothing is wrong
        if defs.windows(2).all(|w| w[0].1 == w[1].1) {
            continue;
        }
        let keeps = if defs.iter().any(|d| d.0 == 0) { 0 } else { defs[0].0 };
        let mut taken: Vec<String> = vec![];
        for &(sc, _) in defs.iter().filter(|d| d.0 != keeps) {
            let (a, b, _) = scopes[sc];
            let sname = src.lines[a].split_whitespace().nth(1).unwrap_or("blk").to_ascii_lowercase();
            let mut new = format!("{n}_{}", sname.replace(['-', '.', '/'], "_"));
            if taken.contains(&new) || seen.contains_key(&new) {
                new = format!("{new}_{sc}");
            }
            taken.push(new.clone());
            // the scope that a name used on this line belongs to: the nearest one outwards that defines it
            let owner = |k: usize| {
                let mut s = of_line[k];
                while s != 0 && !defs.iter().any(|d| d.0 == s) {
                    s = scopes[s].2;
                }
                s
            };
            for k in a + 1..b {
                if lines[k].starts_with('*') || first_lower(&lines[k]) == ".subckt" || owner(k) != sc {
                    continue;
                }
                let toks: Vec<&str> = lines[k].split_whitespace().collect();
                let from = model_at(&toks);
                // the third word of a model card is its type: `.MODEL NMOS NMOS (...)` keeps it (TI power blocks)
                let kind = if from == 1 { 2 } else { usize::MAX };
                let named = |i: usize, t: &str| i >= from && i != kind && t.eq_ignore_ascii_case(n);
                if toks.iter().enumerate().any(|(i, t)| named(i, t)) {
                    let r: Vec<&str> = toks.iter().enumerate().map(|(i, t)| if named(i, t) { new.as_str() } else { *t }).collect();
                    lines[k] = r.join(" ");
                    any = true;
                }
            }
        }
    }
    any.then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

/// `.MODEL RMOD 3 TC1=1.04E-6` (the Analog Devices REF19x macromodels): a digit where the model type goes, on a card only a resistor
/// names (`R1 10 4 21.18E6 RMOD`). It is the old resistor-model level number: the card becomes `RES`.
fn numeric_resistor_models(src: &Deck) -> Option<Deck> {
    let mut any = false;
    let mut d = empty_like(src);
    for (l, o) in src.lines.iter().zip(src.origin.iter()) {
        let t: Vec<&str> = l.split_whitespace().collect();
        let is_num_model = first_lower(l) == ".model" && t.len() >= 4 && t[2].bytes().all(|b| b.is_ascii_digit());
        if is_num_model {
            let n = t[1];
            let used = src.lines.iter().any(|x| {
                let u: Vec<&str> = x.split_whitespace().collect();
                u.len() >= 4 && u[0].starts_with(['r', 'R']) && u[3..].iter().any(|w| w.eq_ignore_ascii_case(n))
            });
            if used {
                any = true;
                d.push(format!(".model {} RES {}", n, t[3..].join(" ")), *o);
                continue;
            }
        }
        d.push(l.clone(), *o);
    }
    any.then_some(d)
}

/// A net named `GND` inside a subcircuit that is not one of its pins, tied to a pin by a zero-volt source (TI's PSpice
/// switcher models: `V_V111 AGND GND 0Vdc`). PSpice keeps it a separate net, ngspice reads every `gnd` as node 0 and
/// stops with "instance v_v111 is a shorted VSRC" once the bench grounds AGND. The net is renamed `gnd_loc` in that
/// subcircuit (header excluded).
fn rename_tied_gnd(src: &Deck) -> Option<Deck> {
    let mut hit = vec![false; src.lines.len()];
    let mut any = false;
    let mut stack: Vec<usize> = vec![];
    for (k, l) in src.lines.iter().enumerate() {
        match first_lower(l).as_str() {
            ".subckt" => stack.push(k),
            ".ends" => {
                let Some(st) = stack.pop() else { continue };
                let pins: Vec<String> = src.lines[st].split_whitespace().skip(2).take_while(|t| !t.contains('=') && !t.eq_ignore_ascii_case("params:")).map(|t| t.to_ascii_lowercase()).collect();
                if pins.iter().any(|p| p == "gnd") {
                    continue;
                }
                // GND is driven against node 0 by a voltage-defining element (`BE_GAIN2 GND 0 V=1*V(GND_0)`), or tied to another net
                // by a zero-volt source: PSpice has a separate GND net there, ngspice a short to node 0
                let tied = (st + 1..k).any(|j| {
                    let t: Vec<String> = src.lines[j].split_whitespace().map(|x| x.to_ascii_lowercase()).collect();
                    if t.len() < 4 || !(t[0].starts_with('v') || t[0].starts_with('e') || t[0].starts_with('b')) {
                        return false;
                    }
                    let vs_gnd0 = (t[1] == "gnd" && t[2] == "0") || (t[1] == "0" && t[2] == "gnd");
                    let zero_tie = t[0].starts_with('v') && (t[1] == "gnd") != (t[2] == "gnd") && t[1] != "0" && t[2] != "0" && matches!(t[3].as_str(), "0" | "0v" | "0vdc" | "0.0" | "0.0v");
                    vs_gnd0 || zero_tie
                });
                if tied {
                    any = true;
                    for h in hit.iter_mut().take(k).skip(st + 1) {
                        *h = true;
                    }
                }
            }
            _ => {}
        }
    }
    if !any {
        return None;
    }
    let mut d = empty_like(src);
    for (k, (l, o)) in src.lines.iter().zip(src.origin.iter()).enumerate() {
        let w = first_lower(l);
        if hit[k] && !w.starts_with('*') && w != ".subckt" {
            d.push(crate::ngcompat::rename_gnd_word(l), *o);
        } else {
            d.push(l.clone(), *o);
        }
    }
    Some(d)
}

/// PSpice node names that start with `$` (`$G_IntVcc` global nets, `$N_0001` schematic nets): ngspice reads a
/// `$` after whitespace as the start of a comment, so `C59 $G_IntVcc $G_IntGnd 4E-12` became `C59` ("too few
/// nodes: c59", NXP / TI logic and interface models). `$x` -> `dlr_x`; PSpice `$G_` nets are global in every
/// subcircuit, so they also get a `.global` card.
fn rename_dollar_nodes(src: &Deck) -> Option<Deck> {
    let mut globals: Vec<String> = vec![];
    let mut any = false;
    let mut lines = Vec::with_capacity(src.lines.len());
    for l in &src.lines {
        let w = first_lower(l);
        let is_elem = !w.starts_with('.') && !w.starts_with('*') && !w.is_empty();
        if !(is_elem || w == ".subckt") || !l.contains('$') {
            lines.push(l.clone());
            continue;
        }
        let mut depth = 0i32;
        let mut out = String::with_capacity(l.len() + 8);
        let c: Vec<char> = l.chars().collect();
        let mut i = 0;
        while i < c.len() {
            let ch = c[i];
            match ch {
                '{' | '(' => depth += 1,
                '}' | ')' => depth -= 1,
                _ => {}
            }
            if ch == '$' && depth <= 0 && i > 0 && c[i - 1].is_whitespace() && c.get(i + 1).map(|n| n.is_ascii_alphanumeric() || *n == '_').unwrap_or(false) {
                let mut j = i + 1;
                while j < c.len() && !c[j].is_whitespace() && !matches!(c[j], '(' | ')' | ',' | '=') {
                    j += 1;
                }
                let name: String = c[i + 1..j].iter().collect();
                let new = format!("dlr_{name}");
                if name.len() > 2 && name[..2].eq_ignore_ascii_case("g_") && !globals.iter().any(|g| g.eq_ignore_ascii_case(&new)) {
                    globals.push(new.clone());
                }
                out.push_str(&new);
                any = true;
                i = j;
                continue;
            }
            out.push(ch);
            i += 1;
        }
        lines.push(out);
    }
    if !any {
        return None;
    }
    let mut d = empty_like(src);
    if !globals.is_empty() {
        d.push(format!(".global {}", globals.join(" ")), None);
    }
    for (l, o) in lines.into_iter().zip(src.origin.iter()) {
        d.push(l, *o);
    }
    Some(d)
}

/// A `$` inside a name (`{vpwr$_digital}` in the LTspice gate libraries `or_and_gates.sub`, ~30 entries) starts a comment in
/// ngspice and cuts the expression ("Undefined parameter [vpwr]"): `_dlr_`.
fn rename_embedded_dollars(src: &Deck) -> Option<Deck> {
    let mut any = false;
    let mut d = empty_like(src);
    for (l, o) in src.lines.iter().zip(src.origin.iter()) {
        if l.contains('$') && !l.trim_start().starts_with('*') {
            let c: Vec<char> = l.chars().collect();
            let mut out = String::with_capacity(l.len() + 8);
            for i in 0..c.len() {
                let id = |x: char| x.is_ascii_alphanumeric() || x == '_';
                if c[i] == '$' && i > 0 && id(c[i - 1]) && c.get(i + 1).map(|n| id(*n)).unwrap_or(false) {
                    out.push_str("_dlr_");
                    any = true;
                } else {
                    out.push(c[i]);
                }
            }
            d.push(out, *o);
        } else {
            d.push(l.clone(), *o);
        }
    }
    any.then_some(d)
}

/// `.model` names that read as numbers (`.model 40236 NPN(...)`, `.model 4148 D(...)`, `1616n`): an instance
/// `Q1 c b e 40236` takes the number for a node or an area ("could not find a valid modelname"). They become
/// `m_<name>` in the card and in every device line; the renames are returned so a bench can use the new name.
// (switches included: LT1118 `S4 5 1 N003 1 600uA` with `.model 600uA SW(...)`, "Unable to find definition of model 600ua")
fn rename_numeric_models(src: &Deck) -> Option<(Deck, Vec<(String, String)>)> {
    let mut map: Vec<(String, String)> = vec![];
    for l in &src.lines {
        if first_lower(l) != ".model" {
            continue;
        }
        if let Some(n) = l.split_whitespace().nth(1) {
            let n = n.split('(').next().unwrap_or(n);
            if spice_num(n).is_some() && !map.iter().any(|(a, _)| a.eq_ignore_ascii_case(n)) {
                map.push((n.to_string(), format!("m_{n}")));
            }
        }
    }
    if map.is_empty() {
        return None;
    }
    let find = |t: &str| map.iter().find(|(a, _)| a.eq_ignore_ascii_case(t)).map(|(_, b)| b.clone());
    let lines: Vec<String> = src
        .lines
        .iter()
        .map(|l| {
            let w = first_lower(l);
            let toks: Vec<&str> = l.split_whitespace().collect();
            if w == ".model" {
                if let Some(nm) = toks.get(1) {
                    let head = nm.split('(').next().unwrap_or(nm);
                    if let Some(new) = find(head) {
                        let rest = &l[l.find(nm).unwrap_or(0) + head.len()..];
                        let lead = &l[..l.find(nm).unwrap_or(0)];
                        return format!("{lead}{new}{rest}");
                    }
                }
                return l.clone();
            }
            if !matches!(w.chars().next(), Some('d' | 'q' | 'j' | 'm' | 'z' | 's' | 'w')) || toks.len() < 4 {
                return l.clone();
            }
            let head = toks.iter().take_while(|t| !t.contains('=')).count();
            match (3..head).rev().find(|&i| find(toks[i]).is_some()) {
                Some(i) => toks.iter().enumerate().map(|(j, t)| if j == i { find(t).unwrap() } else { t.to_string() }).collect::<Vec<_>>().join(" "),
                None => l.clone(),
            }
        })
        .collect();
    Some((Deck { lines, origin: src.origin.clone(), ..empty_like(src) }, map))
}

/// The same element name twice in one subcircuit (`D3` in Diotec bridge rectifiers, `R1` in ADI DACs): ngspice
/// stops ("device already exists, bail out"), PSpice / LTspice keep both. The later ones get a `_dupN` suffix.
fn rename_duplicate_elements(src: &Deck) -> Option<Deck> {
    let mut lines = src.lines.clone();
    let mut scopes: Vec<std::collections::HashMap<String, usize>> = vec![Default::default()];
    let mut any = false;
    for l in lines.iter_mut() {
        let w = first_lower(l);
        if w == ".subckt" {
            scopes.push(Default::default());
            continue;
        }
        if w == ".ends" {
            if scopes.len() > 1 {
                scopes.pop();
            }
            continue;
        }
        if w.is_empty() || w.starts_with('.') || w.starts_with('*') || w.starts_with('+') {
            continue;
        }
        let Some(name) = l.split_whitespace().next().map(|s| s.to_string()) else { continue };
        // the closing bracket of a .model card on a line of its own is no element
        if name.starts_with(')') {
            continue;
        }
        let scope = scopes.last_mut().unwrap();
        let n = scope.entry(name.to_ascii_lowercase()).or_insert(0);
        *n += 1;
        if *n > 1 {
            let new = format!("{name}_dup{}", *n);
            *l = format!("{new}{}", &l[l.find(&name).unwrap_or(0) + name.len()..]);
            any = true;
        }
    }
    any.then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

/// LTspice keeps one model namespace per device type: `.model N NPN(..)` beside `.model N VDMOS(..)` (LT6210), `.model IQ D(..)` beside
/// `.model IQ SW(..)` (AD8041). ngspice has one, and the converter's table one entry per name ("incorrect model type"): where a name in a
/// subcircuit has cards of two device classes, each class gets its own name, on the cards and on the elements of that class.
fn split_model_namespaces(src: &Deck) -> Option<Deck> {
    fn class_of(l: &str) -> Option<(String, char)> {
        let t: Vec<&str> = l.split_whitespace().collect();
        let ty = t.get(2)?.split('(').next()?.to_ascii_lowercase();
        let c = match ty.as_str() {
            "d" => 'd',
            "npn" | "pnp" | "lpnp" => 'q',
            "nmos" | "pmos" | "vdmos" => 'm',
            "sw" => 's',
            "csw" => 'w',
            "njf" | "pjf" => 'j',
            _ => return None,
        };
        Some((t[1].to_ascii_lowercase(), c))
    }
    let mut lines = src.lines.clone();
    let mut any = false;
    let (mut depth, mut start) = (0, 0);
    for k in 0..lines.len() {
        match first_lower(&lines[k]).as_str() {
            ".subckt" => {
                if depth == 0 {
                    start = k;
                }
                depth += 1;
            }
            ".ends" if depth > 0 => {
                depth -= 1;
                if depth > 0 {
                    continue;
                }
                let cards: Vec<(usize, String, char)> = (start..k).filter(|&i| first_lower(&lines[i]) == ".model").filter_map(|i| class_of(&lines[i]).map(|(n, c)| (i, n, c))).collect();
                let clash: std::collections::HashSet<String> = cards.iter().filter(|(_, n, c)| cards.iter().any(|(_, m, d)| m == n && d != c)).map(|(_, n, _)| n.clone()).collect();
                if clash.is_empty() {
                    continue;
                }
                any = true;
                for i in start + 1..k {
                    let toks: Vec<String> = lines[i].split_whitespace().map(String::from).collect();
                    let new = if first_lower(&lines[i]) == ".model" {
                        class_of(&lines[i]).filter(|(n, _)| clash.contains(n)).map(|(n, c)| (1, format!("{n}_{c}")))
                    } else {
                        let p0 = toks.first().and_then(|t| t.chars().next()).unwrap_or(' ').to_ascii_lowercase();
                        let head = toks.iter().take_while(|t| !t.contains('=')).count();
                        (matches!(p0, 'd' | 'q' | 'm' | 's' | 'w' | 'j') && head > 2).then(|| (2..head).rev().find(|&a| clash.contains(&toks[a].to_ascii_lowercase()))).flatten().map(|a| (a, format!("{}_{p0}", toks[a].to_ascii_lowercase())))
                    };
                    if let Some((a, n)) = new {
                        let mut t2 = toks;
                        t2[a] = n;
                        lines[i] = t2.join(" ");
                    }
                }
            }
            _ => {}
        }
    }
    any.then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

fn rename_clashing_models(src: &Deck) -> Option<Deck> {
    // subcircuit ranges (top level only; nested bodies are scanned with their parent)
    let mut ranges: Vec<(usize, usize)> = vec![];
    let mut depth = 0;
    let mut start = 0;
    for (k, l) in src.lines.iter().enumerate() {
        match first_lower(l).as_str() {
            ".subckt" => {
                if depth == 0 {
                    start = k;
                }
                depth += 1;
            }
            ".ends" if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    ranges.push((start, k));
                }
            }
            _ => {}
        }
    }
    let mut lines = src.lines.clone();
    let mut any = false;
    for (a, b) in ranges {
        let models: Vec<String> = (a..=b).filter(|&k| first_lower(&lines[k]) == ".model").filter_map(|k| lines[k].split_whitespace().nth(1).map(|s| s.to_ascii_lowercase())).collect();
        let elems: Vec<String> = (a + 1..b).filter(|&k| !lines[k].starts_with('.') && !lines[k].starts_with('*')).filter_map(|k| lines[k].split_whitespace().next().map(|s| s.to_ascii_lowercase())).collect();
        let clash: Vec<&String> = models.iter().filter(|m| elems.contains(m)).collect();
        for m in clash {
            let new = format!("{m}_mdl");
            for k in a..=b {
                let toks: Vec<&str> = lines[k].split_whitespace().collect();
                if toks.is_empty() {
                    continue;
                }
                let is_model_card = toks[0].eq_ignore_ascii_case(".model") && toks.get(1).map(|t| t.eq_ignore_ascii_case(m)).unwrap_or(false);
                let p0 = toks[0].chars().next().unwrap_or(' ').to_ascii_lowercase();
                // element cards: rename the model token (any token after the name that equals the model)
                // the model token: card name for `.model`, else the last word before `k=v` that is not a number
                let at = if is_model_card {
                    Some(1)
                } else if matches!(p0, 'd' | 'q' | 'm' | 'j' | 'z' | 'r' | 'c' | 'l' | 's' | 'w') && toks.len() > 2 {
                    // (R / C / L: `L_L2 1 _SR L_L2 0.47uH` with `.model L_L2 IND L=1`, TI TPSM modules)
                    let head = toks.iter().take_while(|t| !t.contains('=')).count();
                    // (a braced area / value after the model, `DBD 3 1 DBD {1/14}`, TI CSD MOSFETs, is not the model)
                    (1..head).rev().find(|&i| spice_num(toks[i]).is_none() && !toks[i].eq_ignore_ascii_case("off") && !toks[i].starts_with('{'))
                } else {
                    None
                };
                if let Some(at) = at {
                    let rebuilt: Vec<String> = toks.iter().enumerate().map(|(i, t)| if i == at && t.eq_ignore_ascii_case(m) { new.clone() } else { t.to_string() }).collect();
                    let r = rebuilt.join(" ");
                    if r != toks.join(" ") {
                        lines[k] = r;
                        any = true;
                    }
                }
            }
        }
    }
    any.then(|| Deck { lines, origin: src.origin.clone(), ..empty_like(src) })
}

/// Micro-Cap / LTspice-forum models define `.param` cards from node voltages inside a subcircuit and use them in
/// B-sources (Ayumi tube models: `.param EP {URAMP(V(A,K))}` ... `BIAK A K I=URAMP(IK-IG)`; 500+ catalog entries).
/// ngspice evaluates `.param` once at parse time ("Undefined parameter [ig]"), so such parameters are macros:
/// inlined as `(expr)` into the expressions that follow in the same subcircuit and their cards dropped. Returns
/// None when the deck has none.
fn inline_node_params(src: &Deck) -> Option<Deck> {
    let node_ref = |v: &str| {
        let l = v.to_ascii_lowercase();
        let b = l.as_bytes();
        (0..b.len()).any(|i| (b[i] == b'v' || b[i] == b'i') && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) && l[i + 1..].trim_start().starts_with('('))
    };
    let mut scopes: Vec<Vec<(String, String)>> = vec![vec![]];
    let mut out = empty_like(src);
    let mut any = false;
    let strip = |v: &str| {
        let v = v.trim();
        if v.starts_with('{') && v.ends_with('}') { v[1..v.len() - 1].to_string() } else { v.to_string() }
    };
    for (k, l) in src.lines.iter().enumerate() {
        let w = first_lower(l);
        let o = src.origin.get(k).copied().flatten();
        if w == ".subckt" {
            scopes.push(vec![]);
            out.push(l.clone(), o);
            continue;
        }
        if w == ".ends" {
            if scopes.len() > 1 {
                scopes.pop();
            }
            out.push(l.clone(), o);
            continue;
        }
        let macros: Vec<(String, String)> = scopes.iter().flatten().cloned().collect();
        let expand = |e: &str| -> String {
            if macros.is_empty() {
                return e.to_string();
            }
            let pairs: Vec<(&str, &str)> = macros.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            replace_ident(e, &pairs)
        };
        if w == ".param" && scopes.len() > 1 {
            let mut asg = param_assignments(l);
            if asg.is_empty() {
                // Micro-Cap `.param NAME {expr}` (no `=`)
                let t = split_tokens(l);
                if t.len() == 3 {
                    asg = vec![(t[1].clone(), t[2].clone())];
                }
            }
            if !asg.is_empty() && asg.iter().any(|(_, v)| node_ref(v) || macros.iter().any(|(m, _)| replace_ident(v, &[(m.as_str(), "\u{1}")]).contains('\u{1}'))) {
                for (a, v) in asg {
                    let e = format!("({})", expand(&strip(&v)));
                    scopes.last_mut().unwrap().push((a, e));
                }
                out.push(format!("* inlined: {l}"), o);
                any = true;
                continue;
            }
        }
        if macros.is_empty() || w.starts_with('.') && w != ".param" {
            out.push(l.clone(), o);
            continue;
        }
        // substitute only inside expressions: braces, and the right side of a B / E / G VALUE / V= / I=
        let p0 = w.chars().next().unwrap_or(' ');
        let line = if matches!(p0, 'b' | 'e' | 'g') {
            match l.find('=') {
                Some(eq) => format!("{}{}", &l[..=eq], expand(&l[eq + 1..])),
                None => l.clone(),
            }
        } else {
            let mut s = String::new();
            let mut depth = 0;
            let mut cur = String::new();
            for c in l.chars() {
                if c == '{' {
                    depth += 1;
                }
                if depth > 0 {
                    cur.push(c);
                } else {
                    s.push(c);
                }
                if c == '}' && depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        s.push_str(&expand(&cur));
                        cur.clear();
                    }
                }
            }
            s.push_str(&cur);
            s
        };
        out.push(line, o);
    }
    any.then_some(out)
}

pub fn param_assignments(l: &str) -> Vec<(String, String)> {
    split_tokens(l).into_iter().skip(1).filter_map(|t| t.split_once('=').map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))).collect()
}

fn merge_ako(lib: &Library, src: &Deck, name: &str, mtype: &str, ako: Option<&str>, params: Vec<Param>, k: usize) -> (String, Vec<Param>) {
    let Some(base) = ako else { return (mtype.to_string(), params) };
    let file = src.origin.get(k).copied().flatten().map(|o| o.0);
    let mut seen = vec![name.to_ascii_lowercase()];
    let mut cur = base.to_string();
    let mut chain: Vec<Param> = vec![];
    let mut ty = mtype.to_string();
    for _ in 0..8 {
        if seen.contains(&cur.to_ascii_lowercase()) {
            break;
        }
        seen.push(cur.to_ascii_lowercase());
        let Some(i) = lib.find_model(&cur, file) else { break };
        let m = &lib.models[i];
        let mut v = m.params.clone();
        v.extend(chain);
        chain = v;
        if ty.is_empty() {
            ty = m.mtype.clone();
        }
        match &m.ako {
            Some(b) => cur = b.clone(),
            None => {
                if ty.is_empty() {
                    ty = m.mtype.clone();
                }
                break;
            }
        }
    }
    chain.extend(params);
    // last assignment wins
    let mut out: Vec<Param> = vec![];
    for p in chain {
        if let Some(e) = out.iter_mut().find(|q| q.key == p.key) {
            *e = p;
        } else {
            out.push(p);
        }
    }
    (ty, out)
}

/// LTspice / HSPICE named physical constants (CODATA 2018 exact values), as LTspice defines them.
// `gmin`: the PSpice option read as a parameter (`R_REN2GND in 0 1/gmin`, TI LM5118 / LM5017 exports); its default, 1e-12
const PHYS_CONSTS: &[(&str, &str)] = &[("boltz", "1.380649e-23"), ("echarge", "1.602176634e-19"), ("planck", "6.62607015e-34"), ("kelvin", "-273.15"), ("gmin", "1e-12")];

/// Lexical normalisation of a non-model card.
fn lexical(cx: &mut Ctx, _k: usize, line: &str, _prelude: &mut bool) -> String {
    let mut s = line.to_string();
    // `Vlow={VSS}Cout=5n`: the next parameter written against the closing brace (TPS61099 A-devices, "Undefined parameter [cout]")
    if s.starts_with(['a', 'A']) && s.contains("}") {
        let b: Vec<char> = s.chars().collect();
        let mut o = String::with_capacity(s.len() + 4);
        for (i, &ch) in b.iter().enumerate() {
            o.push(ch);
            if ch == '}' && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()) && {
                let rest: String = b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect();
                b.get(i + 1 + rest.chars().count()) == Some(&'=')
            } {
                o.push(' ');
            }
        }
        if o != s {
            cx.rule("}name=value glued->spaced");
            s = o;
        }
    }
    if !s.starts_with(['.', '*', '+']) && s.contains(['e', 'E']) {
        let toks: Vec<&str> = s.split_whitespace().collect();
        if toks.iter().skip(3).any(|t| number_typo(t).is_some()) {
            s = toks.iter().enumerate().map(|(i, t)| if i >= 3 { number_typo(t).unwrap_or_else(|| t.to_string()) } else { t.to_string() }).collect::<Vec<_>>().join(" ");
            cx.rule("number typo (216.OE-6, 2.3ME-3)->number");
        }
    }
    // tables inside `.param` values are evaluated by numparam, which has no pwl()
    if first_lower(&s) == ".param" {
        let lower = s.to_ascii_lowercase();
        if lower.contains("table(") || lower.contains("tbl(") || lower.contains("pwl(") {
            s = rename_calls(&s, &["table", "tbl", "pwl"], "tablechain");
        }
    }
    // RKM numbers in the arithmetic of a parameter value (`td2=1n45*(5/vcc1)**1*speed1-350p`)
    if (first_lower(&s).starts_with('x') || matches!(first_lower(&s).as_str(), ".param" | ".subckt")) && s.contains('=') {
        let toks = split_tokens(&s);
        let mut changed = false;
        let fixed: Vec<String> = toks
            .iter()
            .map(|t| match t.split_once('=') {
                Some((k, v)) if v.contains(['*', '/', '+', '-']) && !v.starts_with('{') => match fix_rkm_in_expr(v) {
                    Some(f) => {
                        changed = true;
                        format!("{k}={f}")
                    }
                    None => t.clone(),
                },
                _ => t.clone(),
            })
            .collect();
        if changed {
            s = fixed.join(" ");
            cx.rule("RKM number in an expression");
        }
    }
    // `.func rbv(i) (3.085*min(i,0)}` (Panjit TVS diodes: a typo, `(` for the opening brace)
    if first_lower(&s) == ".func" && s.trim_end().ends_with('}') && !s.contains('{') {
        if let (Some(a), Some(_)) = (s.find(')'), s.find('(')) {
            let rest = &s[a + 1..];
            if let Some(p) = rest.find('(') {
                if rest[..p].trim().is_empty() {
                    s = format!("{}{{{}", &s[..a + 1 + p], &rest[p + 1..]);
                    cx.rule(".func ( ... } typo->{ ... }");
                }
            }
        }
    }
    // SIMetrix `table[x1, y1, x2, y2, ...](arg)` (the ferrite core inductors and transformers `ind_3B8_184`,
    // `tx_3B8_184`, 130 entries) is LTspice's `table(arg, x1, y1, ...)`
    if let Some(f) = square_tables(&s) {
        s = f;
        cx.rule("SIMetrix table[...](x)->table(x, ...)");
    }
    // µ (Latin-1 micro sign) as a scale factor inside expressions: 5µ -> 5u
    if s.contains('µ') {
        s = s.replace('µ', "u");
        cx.rule("µ->u");
    }
    // {{x}} -> {(x)}
    if s.contains("{{") {
        // (`{{P}*{S}}` is one group with two inner ones: pairing the first `{{` with the first `}}` gave `{(P}*{S)}`)
        let f = flatten_braces(&s, false);
        s = if f != s { f } else { s.replace("{{", "{(").replace("}}", ")}") };
        cx.rule("{{}}->{()}");
    }
    // (behavioural lines keep several `{p}` groups: numparam substitutes each one there, and `(p)` would be an
    // unknown name to the B-source; XSPICE `[ ... ]` arrays are left alone)
    if s.contains('{') && !s.contains('[') && !matches!(first_lower(&s).chars().next(), Some('b' | 'e' | 'g' | 'a' | 'f' | 'h')) {
        let f = flatten_braces(&s, true);
        if f != s {
            s = f;
            cx.rule("nested {} in expressions->()");
        }
    }
    // HSPICE 'expr' -> {expr} (parameter values only: preceded by '=' or whitespace)
    if s.contains('\'') {
        let mut out = String::new();
        let mut it = s.chars().peekable();
        let mut prev = ' ';
        let mut changed = false;
        while let Some(c) = it.next() {
            if c == '\'' && (prev == '=' || prev == ' ') {
                let mut inner = String::new();
                let mut closed = false;
                for d in it.by_ref() {
                    if d == '\'' {
                        closed = true;
                        break;
                    }
                    inner.push(d);
                }
                if closed {
                    out.push('{');
                    out.push_str(&inner);
                    out.push('}');
                    changed = true;
                } else {
                    out.push('\'');
                    out.push_str(&inner);
                }
                prev = '}';
                continue;
            }
            out.push(c);
            prev = c;
        }
        if changed {
            cx.rule("'expr'->{expr}");
            s = out;
        }
    }
    // parameter expressions (R/C/L values, X instance parameters, .param / .func) are evaluated once by ngspice's
    // numparam, which knows neither `temper` / PSpice `TEMP` nor `pi` ("Undefined parameter [temper]" / "[pi]":
    // 237 + 245 broken catalog entries); behavioural sources keep them (ngspice B-sources have both)
    // R / C / L values (and `.model` parameters, see `model_value`) are re-evaluated by ngspice at every
    // temperature when they contain `temper` (tested: R = {1k*(1+0.01*temper)} gives 2k at .temp 100), so PSpice
    // `TEMP` there becomes `temper` and keeps its meaning; V / I source values become B-sources in
    // `convert_passive` when they use the temperature (`V_V3 N1 0 {TEMP}`, Vishay / Nexperia thermal networks);
    // `.param`, `.func` and X instance parameters are evaluated once, so the nominal 27 °C is used there.
    let w0 = first_lower(&s);
    let c0 = w0.chars().next();
    let dynamic_ctx = matches!(c0, Some('r' | 'c' | 'l' | 'v' | 'i'));
    let param_ctx = dynamic_ctx || c0 == Some('x') || w0 == ".param" || w0 == ".func";
    // (`pi` by the scope of this line: OPA2140_JT has `.PARAM PI=3.141593` in one subcircuit and uses `pi` in another: numparam has no `pi` there)
    let own = |n: &str| if n == "pi" { cx.scope.contains(n) } else { cx.env.contains_key(n) };
    let mut consts: Vec<(&str, &str)> = if dynamic_ctx {
        [("temp", "temper"), ("pi", "3.141592653589793")].into_iter().filter(|(n, _)| !own(n)).collect()
    } else {
        [("temper", "27"), ("temp", "27"), ("pi", "3.141592653589793")].into_iter().filter(|(n, _)| param_ctx && !own(n)).collect()
    };
    // LTspice / HSPICE physical constants (`boltz*(27+273.15)/echarge`, Microsemi zeners): numparam has none
    if param_ctx {
        consts.extend(PHYS_CONSTS.iter().copied().filter(|(n, _)| !own(n)));
    }
    // rewrite expressions inside braces
    if s.contains('{') {
        let consts2 = consts.clone();
        // behavioural sources: integrators / delays are realised later by `bexpr` (which reports what it cannot do)
        let behav = matches!(c0, Some('b' | 'e' | 'g'));
        s = map_braces(&s, move |inner| {
            let mut rules = vec![];
            let mut bad = vec![];
            let r = rewrite_functions(inner, &mut rules, &mut bad);
            if behav {
                bad.retain(|b| !matches!(b.as_str(), "idt()" | "sdt()" | "delay()" | "absdelay()"));
            }
            let r = fix_booleans(&r, &mut rules);
            let r2 = if consts2.is_empty() { r.clone() } else { replace_ident(&r, &consts2) };
            if r2 != r {
                rules.push(if dynamic_ctx { "TEMP->temper (R/C/L/V/I values)" } else { "temper/pi in parameter expressions->constants" });
            }
            (r2, rules, bad)
        }, cx, _k);
    }
    // a positional value with a sign or a signed exponent on a semiconductor (`Q13 5 113 4 0 NPN +1.60e+02 OFF`,
    // Harris op-amps): ngspice 47 reads it as the model name ("could not find a valid modelname"; `160` runs)
    // `Q1 c b e [s] QM` (PSpice / LTspice): brackets mark the substrate node, natively ngspice makes `[s]` a node of its own
    if matches!(first_lower(&s).chars().next(), Some('q')) {
        let sub = s.split_whitespace().nth(4).filter(|t| t.len() > 2 && t.starts_with('[') && t.ends_with(']')).map(String::from);
        if let Some(t) = sub {
            s = s.replacen(&t, &t[1..t.len() - 1], 1);
            cx.rule("Q [substrate]->plain node");
        }
    }
    if matches!(first_lower(&s).chars().next(), Some('q' | 'd' | 'j' | 'm' | 'z')) && s.contains('+') {
        let toks: Vec<&str> = s.split_whitespace().collect();
        let odd = |t: &str| !t.contains('=') && (t.starts_with('+') || t.to_ascii_lowercase().contains("e+")) && spice_num(t.trim_start_matches('+')).is_some();
        if toks.iter().skip(1).any(|t| odd(t)) {
            s = toks.iter().map(|t| if odd(t) { fmt_num(spice_num(t.trim_start_matches('+')).unwrap()) } else { t.to_string() }).collect::<Vec<_>>().join(" ");
            cx.rule("signed positional value->plain number");
        }
    }
    // TI / PSpice `.PARAM name value` without `=` (TI CSD MOSFETs `.PARAM pwidthP 0.8`, about 200 entries:
    // ngspice drops the card, then "Undefined parameter [pwidthp]") -> `.param name=value`
    // (a braced value may hold `>=` / `==`: only the tokens outside braces decide)
    if first_lower(&s) == ".param" && !split_tokens(&s).iter().any(|t| !t.starts_with('{') && t.contains('=')) {
        let toks = split_tokens(&s);
        if toks.len() >= 3 && (toks.len() - 1) % 2 == 0 && toks[1..].chunks(2).all(|kv| kv[0].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && kv[0].chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false)) {
            let kvs: Vec<String> = toks[1..].chunks(2).map(|kv| format!("{}={}", kv[0], kv[1])).collect();
            s = format!(".param {}", kvs.join(" "));
            cx.rule(".PARAM name value->name=value");
        }
    }
    // numbers with a trailing point (`x3=-0.8531559.`, Micro-Cap tube libraries): numparam stops with
    // "Number format error"
    if matches!(first_lower(&s).as_str(), ".param" | ".func") {
        let c: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len());
        for i in 0..c.len() {
            if c[i] == '.' && i > 0 && c[i - 1].is_ascii_digit() && c.get(i + 1).map(|n| n.is_whitespace() || matches!(n, ',' | ')' | '}' | ';')).unwrap_or(true) {
                // a number, not a name ending in a digit (`n1.` is not a thing in .param lines)
                let mut j = i;
                while j > 0 && (c[j - 1].is_ascii_digit() || c[j - 1] == '.') {
                    j -= 1;
                }
                if j == 0 || !(c[j - 1].is_ascii_alphabetic() || c[j - 1] == '_') {
                    cx.rule("trailing-point numbers");
                    continue;
                }
            }
            out.push(c[i]);
        }
        s = out;
    }
    // `.param` values written without braces that hold spaces (`R1_PZ1=1.0/(alpha_PZ1*(zero_PZ1/pole_PZ1 - 1.0))`,
    // `x=a + b`; ADI LTspice op-amps, ~280 failing decks): ngspice cuts the value at the space ("Closing \")\"
    // not found"). Every non-numeric value gets braces.
    if first_lower(&s) == ".param" && s.contains('=') {
        let toks = split_tokens(&s);
        let mut kvs: Vec<(String, String)> = vec![];
        let mut ok = true;
        for t in &toks[1..] {
            match t.split_once('=') {
                Some((k, v)) if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => kvs.push((k.to_string(), v.to_string())),
                _ => match kvs.last_mut() {
                    Some(last) if !t.contains('=') => {
                        last.1.push(' ');
                        last.1.push_str(t);
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                },
            }
        }
        let needs = |v: &str| {
            let v = v.trim();
            !(spice_num(v).is_some() || (v.starts_with('{') && v.ends_with('}') && balanced(&v[1..v.len() - 1])) || (v.starts_with('\'') && v.ends_with('\'')))
        };
        if ok && !kvs.is_empty() && kvs.iter().any(|(_, v)| v.contains(' ') && needs(v)) {
            s = format!(".param {}", kvs.iter().map(|(k, v)| if needs(v) { format!("{k}={{{}}}", v.trim()) } else { format!("{k}={}", v.trim()) }).collect::<Vec<_>>().join(" "));
            cx.rule(".param expressions with spaces->braced");
        }
    }
    // .param / .func right sides without braces (LTspice, HSPICE)
    let w = first_lower(&s);
    if w == ".param" || w == ".func" {
        let mut rules = vec![];
        let mut bad = vec![];
        let r = rewrite_functions(&s, &mut rules, &mut bad);
        let r = if consts.is_empty() { r } else { replace_ident(&r, &consts) };
        for x in rules {
            cx.rule(x);
        }
        for b in bad {
            cx.err(_k, format!("`{b}` in a parameter has no ngspice equivalent."), &s.clone());
        }
        s = r;
        // a .func body is evaluated inside behavioural sources, where ngspice differentiates `x**0.5` / `x**Fn` at x = 0:
        // "0, -0.5 out of range for pwr" (Infineon OptiMOS L1 `Fm*da**Fn`)
        if w == ".func" {
            let (g, changed) = guard_negative_powers(&s);
            if changed {
                s = g;
                cx.rule("x^-c->pow(max(x,1e-30),-c)");
            }
            // the same overflow in a .func body (Panjit `irexp(v) {... vc3*exp(vc4*v)}`): the argument that reads a parameter of the function
            let (g, changed) = clamp_exp_args(&s, &func_params(&s));
            if changed {
                s = g;
                cx.rule("exp() of a node voltage clamped (overflow)");
            }
        }
    }
    s
}

/// Parameter names visible in the subcircuit that starts at line `k`: the global ones, its header parameters and the
/// `.param` cards of its body (nested subcircuits included).
/// Typing slips in the numbers of old op-amp macros, which ngspice reads as "unknown parameter (-6)": the letter O for a zero
/// (`ISS 3 10 DC 216.OE-6`, TI TLV2442 / TLV2442A / TLV2444A) and a scale letter before the exponent (`GA 3 0 (7,6) 2.3ME-3`, Micro-Cap's
/// AD711, read as 2.3m as PSpice does: it stops at the scale letter).
fn number_typo(t: &str) -> Option<String> {
    let low = t.to_ascii_lowercase();
    let m: String = low.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    if !m.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let tail = &low[m.len()..];
    let exp = |x: &str| x.strip_prefix('e').is_some_and(|e| e.len() >= 2 && e.starts_with(['+', '-']) && e[1..].chars().all(|c| c.is_ascii_digit()));
    if let Some(x) = tail.strip_prefix('o').filter(|x| exp(x)) {
        return Some(format!("{m}0{x}"));
    }
    tail.strip_prefix('m').filter(|x| exp(x)).map(|_| format!("{m}m"))
}

fn scope_params(globals: &std::collections::HashSet<String>, src: &Deck, k: usize) -> std::collections::HashSet<String> {
    let mut s = globals.clone();
    if let Some((_, _, _, ps)) = parse_subckt_header(&src.lines[k]) {
        s.extend(ps.into_iter().map(|p| p.key.to_ascii_lowercase()));
    }
    let mut depth = 0;
    for l in &src.lines[k + 1..] {
        match first_lower(l).as_str() {
            ".subckt" => depth += 1,
            ".ends" => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            ".param" => s.extend(param_names_of(l)),
            _ => {}
        }
    }
    s
}

/// Wrap the parameter names of a behavioural expression in braces (outside `v(...)` / `i(...)` arguments, function
/// names and numbers). ngspice evaluates a bare name in a B-source, except inside the `pwl()` the converter writes for
/// tables ("The internal check of parse tree failed").
fn brace_params(e: &str, scope: &std::collections::HashSet<String>) -> String {
    let c: Vec<char> = e.chars().collect();
    let mut out = String::with_capacity(e.len() + 8);
    let mut i = 0;
    let mut depth = 0i32;
    let mut skip_depth: Vec<i32> = vec![];
    while i < c.len() {
        let ch = c[i];
        if ch.is_ascii_alphanumeric() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w: String = c[st..i].iter().collect();
            let lw = w.to_ascii_lowercase();
            let mut j = i;
            while j < c.len() && c[j] == ' ' {
                j += 1;
            }
            let next = c.get(j).copied();
            let prev = if st > 0 { Some(c[st - 1]) } else { None };
            if (lw == "v" || lw == "i") && next == Some('(') {
                skip_depth.push(depth);
            }
            let inside_node = !skip_depth.is_empty();
            if !inside_node && !w.starts_with(|d: char| d.is_ascii_digit()) && next != Some('(') && prev != Some('.') && prev != Some('{') && scope.contains(&lw) {
                out.push('{');
                out.push_str(&w);
                out.push('}');
            } else {
                out.push_str(&w);
            }
            continue;
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if skip_depth.last() == Some(&depth) {
                    skip_depth.pop();
                }
            }
            _ => {}
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// RKM numbers inside an expression (`td2=1n45*(5/vcc1)**1*speed1-350p`, the LTspice 74LVC / 74AUP libraries, ~40 entries:
/// "Misplaced operator"): `1n45` is 1.45n, `4k7` 4.7k. Only digit-letter-digit words with a scale letter.
fn fix_rkm_in_expr(s: &str) -> Option<String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 4);
    let mut i = 0;
    let mut any = false;
    while i < c.len() {
        let word_start = c[i].is_ascii_digit() && (i == 0 || !(c[i - 1].is_ascii_alphanumeric() || c[i - 1] == '_' || c[i - 1] == '.'));
        if word_start {
            let mut j = i;
            while j < c.len() && c[j].is_ascii_digit() {
                j += 1;
            }
            // one scale letter, then digits, then the end of the word
            if j + 1 < c.len() && "pnumkgtfPNUMKGTF".contains(c[j]) && c[j + 1].is_ascii_digit() {
                let mut e = j + 1;
                while e < c.len() && c[e].is_ascii_digit() {
                    e += 1;
                }
                if e >= c.len() || !(c[e].is_ascii_alphanumeric() || c[e] == '_' || c[e] == '.') {
                    out.extend(&c[i..j]);
                    out.push('.');
                    out.extend(&c[j + 1..e]);
                    out.push(c[j]);
                    any = true;
                    i = e;
                    continue;
                }
            }
            out.extend(&c[i..j]);
            i = j;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    any.then_some(out)
}

/// A whole `.model` parameter value in RKM notation: digits, one scale letter, digits (`1m2` = 1.2m, `6f32`, `71p2`).
/// Returns (integer part, scale letter, fraction digits).
fn rkm_token(v: &str) -> Option<(&str, char, &str)> {
    let v = v.trim();
    let neg = v.starts_with('-') as usize;
    let b = v.as_bytes();
    let mut j = neg;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == neg || j + 1 >= b.len() || !"pnumkgtfPNUMKGTF".contains(b[j] as char) {
        return None;
    }
    let tail = &v[j + 1..];
    (!tail.is_empty() && tail.bytes().all(|c| c.is_ascii_digit())).then(|| (&v[..j], b[j] as char, tail))
}

/// What a `.model` card's number `1m2` means, by the dialect of the file it comes from.
///
/// RKM notation (the letter as the decimal point, `1m2` = 1.2m) is LTspice's (its help lists `4k7`); libraries the dialect
/// vote cannot place ("generic": KiCad / community collections, most of them LTspice-made) use it too, since no other
/// reading of `Lambda=1m2` exists. PSpice and HSPICE have no RKM: they read `1m` and ignore what follows the scale letter
/// (as ngspice does), so the card stays as written and the live view takes the same value (see [`model_number_text`]).
/// Returns the text to emit and whether it differs from the vendor's.
pub fn model_number_text(dialect: &str, v: &str) -> Option<(String, bool)> {
    let (int, scale, frac) = rkm_token(v)?;
    match dialect {
        "pspice" | "hspice" => Some((format!("{int}{scale}"), false)),
        _ => Some((format!("{int}.{frac}{scale}"), true)),
    }
}

/// `table[pts](arg)` -> `table(arg, pts)`; None when the line has no such call.
fn square_tables(s: &str) -> Option<String> {
    let low = s.to_ascii_lowercase();
    let at = low.find("table[")?;
    let open = at + 5;
    let close = open + s[open..].find(']')?;
    let pts = s[open + 1..close].split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
    let rest = s[close + 1..].trim_start();
    if !rest.starts_with('(') {
        return None;
    }
    let mut depth = 0;
    let mut end = None;
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let arg = &rest[1..end];
    let out = format!("{}table({}, {}){}", &s[..at], arg, pts, &rest[end + 1..]);
    Some(square_tables(&out).unwrap_or(out))
}

/// LTspice / SIMetrix accept braces inside expressions and several brace groups in one value
/// (`trise1=6e-9*4.0/({vcc3}-0.5)*{speed3}`, Nexperia 74HC logic: "Syntax error: letter [{]"); ngspice wants
/// one group per value. Inner braces become parentheses and a `k=v` value made of several groups is wrapped in
/// one.
fn flatten_braces(s: &str, merge: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '{' => {
                depth += 1;
                out.push(if depth == 1 { '{' } else { '(' });
            }
            '}' if depth > 0 => {
                out.push(if depth == 1 { '}' } else { ')' });
                depth -= 1;
            }
            _ => out.push(c),
        }
    }
    if depth != 0 {
        return s.to_string();
    }
    if !merge {
        return out;
    }
    // k=v values with more than one top-level group or text outside the group
    let toks = split_tokens(&out);
    let mut changed = false;
    let fixed: Vec<String> = toks
        .iter()
        .map(|t| {
            let Some((k, v)) = t.split_once('=') else { return t.clone() };
            // behavioural values (`R={R0}/V(ion)**0.75`) stay as written: ngspice makes them B-sources
            if !v.contains('{') || k.contains('{') || has_v_or_i(v) {
                return t.clone();
            }
            let single = v.starts_with('{') && v.ends_with('}') && v[1..v.len() - 1].chars().all(|c| c != '{' && c != '}');
            if single {
                return t.clone();
            }
            changed = true;
            format!("{k}={{{}}}", v.replace('{', "(").replace('}', ")"))
        })
        .collect();
    if changed {
        fixed.join(" ")
    } else {
        out
    }
}

fn map_braces(s: &str, f: impl Fn(&str) -> (String, Vec<&'static str>, Vec<String>), cx: &mut Ctx, k: usize) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            let mut depth = 0;
            let mut j = i;
            while j < chars.len() {
                if chars[j] == '{' {
                    depth += 1;
                } else if chars[j] == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }
            if j >= chars.len() {
                out.extend(&chars[i..]);
                break;
            }
            let inner: String = chars[i + 1..j].iter().collect();
            let (r, rules, bad) = f(&inner);
            for x in rules {
                cx.rule(x);
            }
            for b in bad {
                cx.err(k, format!("`{b}` has no ngspice equivalent (needs a delay line / integrator / noise source)."), s);
            }
            out.push('{');
            out.push_str(&r);
            out.push('}');
            i = j + 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn apply_subst(subst: &[(String, String)], line: &str) -> String {
    if subst.is_empty() {
        return line.to_string();
    }
    let toks: Vec<String> = line.split_whitespace().map(|t| subst.iter().find(|(a, _)| a.eq_ignore_ascii_case(t)).map(|(_, b)| b.clone()).unwrap_or_else(|| t.to_string())).collect();
    toks.join(" ")
}

fn convert_subckt_header(cx: &mut Ctx, k: usize, line: &str) -> String {
    let Some((name, pins, optional, params)) = parse_subckt_header(line) else { return line.to_string() };
    for p in &params {
        if let Some(v) = &p.value {
            if let Ok(x) = eval_const(v, &cx.env) {
                cx.env.insert(p.key.clone(), x);
            }
        }
    }
    if !optional.is_empty() {
        cx.subst = optional.clone();
        cx.rule("OPTIONAL:->default nets");
        cx.note(k, format!(".subckt {name}: PSpice OPTIONAL: pins {} are tied to their default nets.", optional.iter().map(|(a, b)| format!("{a}={b}")).collect::<Vec<_>>().join(" ")), line);
    }
    let mut s = format!(".subckt {} {}", name, pins.join(" "));
    if !params.is_empty() {
        s.push_str(" params:");
        for p in &params {
            match &p.value {
                Some(v) if v.trim_matches(['{', '}', ' ']).eq_ignore_ascii_case(&p.key) => {
                    // `params: FS={FS}` (Micro-Cap SMPS models): the default names the circuit's global of the same name,
                    // which numparam reads as the parameter itself (recursion, "Undefined parameter"). A global that
                    // exists is visible in the body already: the parameter is dropped. Without one it is a required
                    // parameter: 1 (as for `???`).
                    if cx.globals.contains(&p.key.to_ascii_lowercase()) {
                        cx.rule("header default {X} naming a global X->dropped");
                    } else {
                        cx.rule("header default {X} naming itself (required)->1");
                        s.push_str(&format!(" {}=1", p.key));
                    }
                }
                Some(v) if matches!(v.trim_matches(['{', '}', ' ']).to_ascii_lowercase().as_str(), "l" | "w") && !cx.globals.contains(&v.trim_matches(['{', '}', ' ']).to_ascii_lowercase()) && !params.iter().any(|q| q.key.eq_ignore_ascii_case(v.trim_matches(['{', '}', ' ']))) => {
                    // `.subckt npolyf_u 1 2 3 r_length=l r_width=w` (GlobalFoundries gf180mcu `sm141064.ngspice`, 28 resistors and
                    // capacitors): the default names the circuit's geometry globals `l` / `w`, which the design file defines
                    // (`.param l=0.28u w=2u`, as in the same PDK's LTspice wrapper); without them ngspice stops with "Undefined
                    // parameter [l]". The wrapper's own geometry is the default.
                    let g = if v.trim_matches(['{', '}', ' ']).eq_ignore_ascii_case("l") { "0.28u" } else { "2u" };
                    cx.rule("header default naming an undefined global l / w->PDK geometry (0.28u / 2u)");
                    s.push_str(&format!(" {}={}", p.key, g));
                }
                Some(v) => {
                    let mut f = fix_param_value(cx, k, v);
                    // numparam knows neither `pi` nor `temper`: a header default is evaluated once (`wo=2*pi*fo`)
                    if f.contains('{') {
                        let consts: Vec<(&str, &str)> = [("temper", "27"), ("temp", "27"), ("pi", "3.141592653589793")].into_iter().chain(PHYS_CONSTS.iter().copied()).filter(|(n, _)| if *n == "pi" { !cx.scope.contains(*n) } else { !cx.env.contains_key(*n) }).collect();
                        let g = replace_ident(&f, &consts);
                        if g != f {
                            f = g;
                            cx.rule("temper/pi in parameter expressions->constants");
                        }
                    }
                    s.push_str(&format!(" {}={}", p.key, f))
                }
                None => {}
            }
        }
    }
    // TI schematic parameters the export leaves undefined (`C_C7 VIN_INT 0 1n IC={SS*1.5}`, `R .. {0.7*60K/(VOUT-0.7)}`): PSpice
    // takes them from the schematic's parameter table; ngspice stops with "Undefined parameter [ss]". SS = 0 is the TI note's
    // "observe the start-up"; VOUT, the output a feedback divider is built for, is a 3.3 V part.
    let mut defaults = vec![];
    for (n, d) in TI_SCHEMATIC_PARAMS {
        if !cx.scope.contains(*n) && !cx.env.contains_key(*n) && subckt_body_uses_name(cx.src, k, n) {
            defaults.push(format!("{n}={d}"));
        }
    }
    if !defaults.is_empty() {
        cx.rule("TI schematic parameter without a value->default");
        if params.is_empty() {
            s.push_str(" params:");
        }
        s.push(' ');
        s.push_str(&defaults.join(" "));
    }
    s
}

/// Parameters the TI PSpice exports use in `{...}` without defining them (the schematic's parameter table does), with the value
/// they are given in the converted deck.
const TI_SCHEMATIC_PARAMS: &[(&str, &str)] = &[("ss", "0"), ("vout", "3.3")];

/// A `{...}` expression in the body of the subcircuit that starts at line `k` (nested definitions included) uses `name` as a
/// parameter: not as a function and not as a node inside `V(..)` / `I(..)`.
fn subckt_body_uses_name(src: &Deck, k: usize, name: &str) -> bool {
    let mut depth = 0;
    for l in &src.lines[k + 1..] {
        match first_lower(l).as_str() {
            ".subckt" => depth += 1,
            ".ends" => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        if l.trim_start().starts_with('*') || !l.contains('{') {
            continue;
        }
        let c: Vec<char> = l.chars().collect();
        let (mut braces, mut i) = (0usize, 0usize);
        // for every open parenthesis: is it the argument list of V(..) / I(..)?
        let mut nodes: Vec<bool> = vec![];
        while i < c.len() {
            match c[i] {
                '{' => braces += 1,
                '}' => braces = braces.saturating_sub(1),
                '(' => nodes.push(false),
                ')' => {
                    nodes.pop();
                }
                ch if braces > 0 && (ch.is_ascii_alphabetic() || ch == '_') => {
                    let st = i;
                    while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                        i += 1;
                    }
                    let w: String = c[st..i].iter().collect::<String>().to_ascii_lowercase();
                    let mut j = i;
                    while j < c.len() && c[j] == ' ' {
                        j += 1;
                    }
                    let glued = st > 0 && (c[st - 1] == '.' || c[st - 1].is_ascii_alphanumeric());
                    if c.get(j) == Some(&'(') {
                        // a call: its parenthesis holds nodes when it is V(..) / I(..)
                        let node_fn = matches!(w.as_str(), "v" | "i" | "vdb" | "vm" | "vp" | "vr" | "vi" | "ix" | "iv");
                        i = j + 1;
                        nodes.push(node_fn);
                        continue;
                    }
                    if w == name && !glued && !nodes.iter().any(|n| *n) {
                        return true;
                    }
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }
    false
}

/// `3.2.4`: digits in three or more dotted parts.
fn is_version(v: &str) -> bool {
    v.split('.').count() > 2 && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
}

fn fix_param_value(cx: &mut Ctx, k: usize, v: &str) -> String {
    // Micro-Cap / SIMetrix "must be given" marker (`.SUBCKT RG10 1 2 3 4 {LEN=???}`, KiCad `spice_complete` COAX / DEVICE /
    // SIGNAL / THERMAL ... libraries, 270 catalog entries): the instance supplies the value, the model has no default.
    // 1 (a length of 1, a ratio of 1) keeps the model runnable; the user sets the real value on the instance.
    if v.trim() == "???" {
        cx.rule("required parameter ??? (no default)->1");
        return "1".into();
    }
    let mut v = v.to_string();
    // RKM notation (`rpl=2k5`, `4r7`): numparam reads "2k5" as an expression and stops at "Misplaced operator"
    {
        let b = v.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_digit() && b[b.len() - 1].is_ascii_digit() && b.iter().any(|c| c.is_ascii_alphabetic() && *c != b'e' && *c != b'E') {
            if let Some(x) = spice_num(&v) {
                if v.bytes().filter(|c| c.is_ascii_alphabetic()).count() == 1 {
                    cx.rule("RKM header value->number");
                    return fmt_num(x);
                }
            }
        }
    }
    if v.contains(['*', '/', '+', '-']) {
        if let Some(f) = fix_rkm_in_expr(&v) {
            v = f;
            cx.rule("RKM number in an expression");
        }
    }
    if v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2 {
        v = format!("{{{}}}", &v[1..v.len() - 1]);
        cx.rule("'expr'->{expr}");
    }
    if v.contains('{') && !v.contains('[') {
        let f = flatten_braces(&format!("x={v}"), true);
        if let Some(r) = f.strip_prefix("x=") {
            if r != v {
                v = r.to_string();
                cx.rule("nested {} in expressions->()");
            }
        }
    }
    // an unbraced expression (`wo=2*pi*fo`, `s=pi*d*d/4`, `d=small`: LTspice and PSpice accept them in a header)
    // (a version number of three parts is no expression: `version = 3.2.4` as `{3.2.4}` was "Misplaced operator", and the card never ran)
    if is_version(&v) {
        return v;
    }
    if !v.starts_with('{') && !v.contains('{') && spice_num(&v).is_none() && !v.starts_with('"') && v.chars().all(|c| c.is_ascii_alphanumeric() || "_+-*/()^.,<>=!&|?: ~".contains(c)) {
        v = format!("{{{v}}}");
        cx.rule("header parameter expression->braced");
    } else if v.contains('(') && !v.starts_with('{') && spice_num(&v).is_none() {
        v = format!("{{{v}}}");
    }
    // numparam has no pwl() / table(): a header default `atten={pwl(min(max(freq,10Meg),3G), 10Meg,.0066, ...)}` (OrCAD
    // coax cables RG11AU ..., ~80 entries) becomes the same interpolating ternary chain as in `.param` cards
    if v.contains('{') {
        let l = v.to_ascii_lowercase();
        if l.contains("pwl(") || l.contains("table(") || l.contains("tbl(") {
            v = rename_calls(&v, &["table", "tbl", "pwl"], "tablechain");
        }
        v = map_braces(&v, |inner| {
            let mut rules = vec![];
            let mut bad = vec![];
            let r = rewrite_functions(inner, &mut rules, &mut bad);
            let r = fix_booleans(&r, &mut rules);
            (r, rules, bad)
        }, cx, k);
    }
    v
}

/// A `.model` parameter value: expressions as in [`fix_param_value`], PSpice `TEMP` -> `temper` (ngspice
/// re-evaluates model parameters that use `temper` at every temperature: `vto={-0.00232*TEMP+1.058}` in Fairchild
/// / Vishay MOSFET cards, about 220 catalog entries failed with "Undefined parameter [temp]") and `pi` -> its value
/// (numparam has no `pi`).
fn model_value(cx: &mut Ctx, k: usize, v: &str) -> String {
    // an XSPICE boolean (`limit_switch=FALSE`, the eSim `zener` code model): ngspice reads the word itself, and a brace group makes
    // it a parameter ("Undefined parameter [false]")
    if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false") {
        return v.to_string();
    }
    let r = fix_param_value(cx, k, v);
    if !r.contains('{') {
        return r;
    }
    let map: Vec<(&str, &str)> = [("temp", "temper"), ("pi", "3.141592653589793")].into_iter().chain(PHYS_CONSTS.iter().copied()).filter(|(n, _)| if *n == "pi" { !cx.scope.contains(*n) } else { !cx.env.contains_key(*n) }).collect();
    let r2 = replace_ident(&r, &map);
    if r2 != r {
        cx.rule("TEMP->temper (.model parameters)");
    }
    r2
}

fn convert_model(cx: &mut Ctx, k: usize, line: &str) {
    let Some((name, _t, _a, _p)) = parse_model_card(line) else {
        cx.emit(k, line.to_string());
        return;
    };
    // `.Model Diff d_dt` (OrCAD / Unitrode PWM models, `A4 100 200 DIFF`): XSPICE's differentiator has no default for
    // its output limits ("Parameter 'out_lower_limit' on model 'diff' has no default")
    if _t.eq_ignore_ascii_case("d_dt") && !line.to_ascii_lowercase().contains("out_lower_limit") {
        let t = line.trim_end().trim_end_matches(')').trim_end();
        let t = if let Some(i) = t.find('(') { t[..i].to_string() } else { t.to_string() };
        let p = parse_model_card(line).map(|x| x.3).unwrap_or_default();
        let existing: Vec<String> = p.iter().map(|x| match &x.value { Some(v) => format!("{}={}", x.key, v), None => x.key.clone() }).collect();
        cx.rule("d_dt output limits defaulted");
        cx.emit(k, format!("{}({} out_lower_limit=-1e30 out_upper_limit=1e30 limit_range=1e-6)", t.trim_end(), existing.join(" ")));
        return;
    }
    if crate::digital::is_xspice_digital_model(&_t) {
        // XSPICE digital / bridge models (vendor or crate::digital): native already
        cx.emit(k, line.to_string());
        return;
    }
    cx.cur_model = if cx.cur_model.is_empty() { name.clone() } else { cx.cur_model.clone() };
    let (mut mtype, mut params) = cx.models.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default();
    if line.to_ascii_lowercase().contains("ako:") {
        cx.rule("AKO:->expanded");
    }
    if mtype == "LPNP" {
        mtype = "PNP".into();
        cx.rule("LPNP->PNP");
    }
    // a parameter without its value glued to the next one (`LEVEL= TNOM=27`, ON Semi SDUR diodes: the card read
    // as level={TNOM=27}): the empty one is dropped, the next one kept
    if params.iter().any(|p| p.value.as_deref().map(|v| v.split_once('=').map(|(a, _)| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).unwrap_or(false) && !v.starts_with('{')).unwrap_or(false)) {
        let mut out = vec![];
        for p in params.drain(..) {
            match p.value.as_deref().and_then(|v| v.split_once('=')).filter(|(a, _)| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
                Some((a, b)) => out.push(Param { key: a.to_ascii_lowercase(), value: Some(b.to_string()) }),
                None => out.push(p),
            }
        }
        params = out;
        cx.rule("empty .model parameter dropped");
        cx.note(k, format!(".model {name}: a parameter without a value was dropped (vendor typo `KEY= KEY2=value`)."), line);
    }
    let level = params.iter().find(|p| p.key == "level").and_then(|p| p.value.as_deref()).and_then(spice_num);
    // unsupported model types
    match mtype.as_str() {
        "NIGBT" | "PIGBT" => {
            cx.err(k, format!(".model {name} {mtype}: PSpice IGBT models have no ngspice device."), line);
            cx.emit(k, format!("* unsupported: {line}"));
            return;
        }
        "CORE" => {
            cx.err(k, format!(".model {name} CORE: PSpice magnetic core (Jiles-Atherton) has no ngspice-native device."), line);
            cx.emit(k, format!("* unsupported: {line}"));
            return;
        }
        "UGATE" | "UTGATE" | "UEFF" | "UGFF" | "UDLY" | "UIO" | "DIG" | "UADC" | "UDAC" | "DINPUT" | "DOUTPUT" | "UROM" | "URAM" | "UPLD" | "UBTG" | "UWDTH" | "USUHD" => {
            // digital timing models: only used by U-devices (reported there)
            cx.emit(k, format!("* pspice digital model: {}", super::parse::shorten(line, 100)));
            return;
        }
        _ => {}
    }
    // switches
    if mtype == "VSWITCH" || mtype == "ISWITCH" {
        let cur = mtype == "ISWITCH";
        let g = |key: &str, d: f64| params.iter().find(|p| p.key == key).and_then(|p| p.value.clone()).unwrap_or_else(|| fmt_num(d));
        let (on, off) = if cur { (g("ion", 1e-3), g("ioff", 0.0)) } else { (g("von", 1.0), g("voff", 0.0)) };
        let s = format!(".model {} aswitch(cntl_off={} cntl_on={} r_off={} r_on={} log=TRUE)", name, off, on, g("roff", 1e6), g("ron", 1.0));
        cx.rule(if cur { "ISWITCH->aswitch" } else { "VSWITCH->aswitch" });
        cx.emit(k, s);
        return;
    }
    // PSpice RES/CAP/IND models are folded into instances
    if matches!(mtype.as_str(), "RES" | "CAP" | "IND" | "TRN" | "DOUTPUT" | "DINPUT" | "UIO") {
        cx.emit(k, format!("* folded into instances: {}", super::parse::shorten(line, 100)));
        return;
    }
    // LTspice ideal diode
    if mtype == "D" && params.iter().any(|p| IDEAL_DIODE.contains(&p.key.as_str())) {
        let mut keep: Vec<String> = params
            .iter()
            .filter(|p| IDEAL_DIODE.contains(&p.key.as_str()))
            .filter_map(|p| p.value.as_ref().map(|v| format!("{}={}", p.key, v)))
            .collect();
        if ltspice_ilimit_diode(&mut keep) {
            cx.rule("LTspice ideal D epsilon->sidiode knee");
        }
        cx.rule("ideal D->sidiode");
        cx.emit(k, format!(".model {} sidiode({})", name, keep.join(" ")));
        return;
    }
    // MOS level remap
    if matches!(mtype.as_str(), "NMOS" | "PMOS") {
        if let Some(l) = level {
            // ngspice 47 MOS levels (probed one by one): 1-6, 8-10, 14, 49, 54-58, 68, 73, 100-103. Levels it
            // lacks go to the ngspice level of the same model family, whatever the file's dialect vote (TI CSD
            // NexFET cards are PSpice LEVEL=7 BSIM3v3 in files the dialect vote calls generic: 253 failing decks)
            let version = params.iter().find(|p| p.key == "version").and_then(|p| p.value.as_deref()).and_then(crate::moslevel::version_number);
            let new = match (cx.dialect, l as i64) {
                // the BSIM models: the number that means the same model in every ngspice mode
                (_, 7 | 8 | 47 | 53) => crate::moslevel::ngspice_level(l, params.iter().map(|p| p.key.as_str()), version, cx.dialect).map(f64::from),
                (_, 13) => Some(4.0),  // HSPICE BSIM1
                (_, 39) => Some(5.0),  // HSPICE BSIM2
                ("hspice", 57) => Some(10.0),
                _ => None,
            };
            if let Some(nl) = new {
                for p in params.iter_mut() {
                    if p.key == "level" {
                        p.value = Some(fmt_num(nl));
                    }
                }
                cx.rule("MOS LEVEL remap");
                cx.note(k, format!(".model {name}: {} LEVEL={} mapped to ngspice LEVEL={}.", cx.dialect, l, nl), line);
            }
        }
    }
    // a model parameter whose value is a word defined nowhere (`bv=reverse voltage`, General Semiconductor rectifiers: a
    // placeholder for the datasheet value, ~30 entries): no value, as if the parameter were not given
    {
        let before = params.len();
        params.retain(|p| {
            let Some(v) = &p.value else { return true };
            let word = !v.is_empty() && v.starts_with(|c: char| c.is_ascii_alphabetic()) && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let l = v.to_ascii_lowercase();
            !(word && spice_num(v).is_none() && !cx.all_names.contains(&l) && !cx.env.contains_key(&l) && !matches!(l.as_str(), "true" | "false" | "pi") && !matches!(p.key.as_str(), "level" | "type" | "subs" | "version" | "mfg" | "dev" | "lot" | "tnom_unit"))
        });
        if params.len() != before {
            cx.rule("model parameter with a placeholder word dropped");
        }
    }
    // drop metadata and unknown parameters
    let known = known_params(&mtype, level);
    let mut dropped = vec![];
    params.retain(|p| {
        let k2 = p.key.as_str();
        let drop = META.contains(&k2) || k2.contains('/') || k2.starts_with("t_") || (p.value.is_none() && !(mtype == "VDMOS" && (k2 == "pchan" || k2 == "nchan"))) || known.map(|kn| !kn.contains(&k2)).unwrap_or(false);
        if drop {
            dropped.push(p.key.clone());
        }
        !drop
    });
    if !dropped.is_empty() {
        let meta_only = dropped.iter().all(|d| META.contains(&d.as_str()) || d.contains('/') || d.contains('%'));
        cx.rule(if meta_only { "metadata removed" } else { "unknown params removed" });
        if !meta_only {
            cx.note(k, format!(".model {name} {mtype}: parameters ngspice does not have were removed: {}.", dropped.join(", ")), line);
        }
    }
    // A VDMOS card with Vto = 0 and nothing but Kp / Lambda (the control FET of LTspice's own regulator macro-models: LT1117
    // `Vto=0 Kp=800K`, LT3008 `Kp=10m Vto=0`) is a square-law device that LTspice cuts off hard at Vgs = 0. ngspice's VDMOS
    // rounds the knee with `ksubthres * ln(1 + exp(Vgs/ksubthres))` (0.1 by default): 1900 A at Vgs = 0 for Kp = 800K, so the
    // pass device could never be turned off and the loop sat at Vin - 1 V. A level-1 MOSFET has the same square law and the cut-off.
    if mtype == "VDMOS" {
        let simple = params.iter().all(|p| matches!(p.key.as_str(), "vto" | "kp" | "lambda" | "pchan" | "nchan"));
        let vto0 = params.iter().find(|p| p.key == "vto").and_then(|p| p.value.as_deref()).and_then(spice_num).map(|v| v == 0.0).unwrap_or(false);
        let kp = params.iter().find(|p| p.key == "kp").and_then(|p| p.value.clone());
        if simple && vto0 && kp.as_deref().and_then(spice_num).is_some() {
            let pch = params.iter().any(|p| p.key == "pchan");
            let mut np = vec![Param { key: "level".into(), value: Some("1".into()) }, Param { key: "vto".into(), value: Some("0".into()) }, Param { key: "kp".into(), value: kp }];
            if let Some(l) = params.iter().find(|p| p.key == "lambda") {
                np.push(l.clone());
            }
            params = np;
            mtype = if pch { "PMOS".into() } else { "NMOS".into() };
            cx.rule("VDMOS Vto=0 control FET->level-1 MOSFET (hard cut-off)");
            cx.note(k, format!(".model {name} VDMOS(Vto=0 Kp=..): ngspice's VDMOS conducts at Vgs = 0 (ksubthres). Written as a level-1 {mtype}, which has LTspice's hard cut-off."), line);
        }
    }
    // LTspice's VDMOS capacitances default to 0, ngspice's do not (Cgs and Cgd of hundreds of pF on a bare card): the LT op-amp
    // macros drive their output VDMOS followers from a 1 Meg node, so a card like `VDMOS(vto=-100m kp=70m)` got a pole near 400 Hz
    // (LT1013 follower GBW 21 kHz instead of 0.7 MHz, phase margin about 0, slew 14 kV/s whatever the part). The body diode's Cjo too: a common-source stage on `VDMOS(vto=300m kp=120m rd=4)` into 1 k reads 24.4 dB flat in LTspice up to 100 MHz, in ngspice 14 dB at 1 MHz and -15 dB at 100 MHz until cjo=0 (LTC6252: unity gain 45 MHz instead of LTspice's 135).
    if mtype == "VDMOS" && cx.dialect == "ltspice" {
        for key in ["cgs", "cgdmax", "cgdmin", "cjo"] {
            if !params.iter().any(|p| p.key == key) {
                params.push(Param { key: key.into(), value: Some("0".into()) });
                cx.rule("VDMOS capacitances default to 0 as in LTspice");
            }
        }
    }
    // VDMOS ksubthres below what ngspice's exp() survives (LTspice-only AOS cards): raised, see VDMOS_KSUBTHRES_MIN
    if mtype == "VDMOS" {
        for p in params.iter_mut() {
            if p.key != "ksubthres" {
                continue;
            }
            let Some(v) = p.value.as_deref().and_then(spice_num) else { continue };
            if v < VDMOS_KSUBTHRES_MIN {
                p.value = Some(fmt_num(VDMOS_KSUBTHRES_MIN));
                cx.rule("VDMOS ksubthres raised (ngspice exp() overflow)");
                cx.note(k, format!(".model {name} VDMOS: ksubthres={} overflows ngspice's subthreshold exp() above Vgs = Vto + {:.2} V. Raised to {}.", fmt_num(v), 690.0 * v.max(0.0), fmt_num(VDMOS_KSUBTHRES_MIN)), line);
            }
        }
    }
    // ngspice's diode junction law divides by (1 - M): a PSpice card with M = 1 (`D(... M=1)`, TI hot-swap models)
    // stalls the transient at t = 0 ("timestep too small ... trouble with d..."). With no CJO (the usual PSpice card)
    // M only scales a zero capacitance, so it is dropped; a card with a CJO takes 0.999, the same capacitance within 0.2 %
    // down to -4 V. A card with M above 1 (a hyperabrupt junction) runs in ngspice and keeps its value.
    if mtype == "D" {
        if let Some(i) = params.iter().position(|p| p.key == "m") {
            if params[i].value.as_deref().and_then(spice_num).is_some_and(|m| (m - 1.0).abs() < 1e-4) {
                let cjo = params.iter().find(|p| p.key == "cjo").and_then(|p| p.value.as_deref()).and_then(spice_num).unwrap_or(0.0);
                if cjo <= 0.0 {
                    params.remove(i);
                    cx.rule("diode grading M=1 dropped (no CJO)");
                } else {
                    params[i].value = Some("0.999".into());
                    cx.rule("diode grading M=1->0.999");
                }
            }
        }
    }
    // ngspice reads a model card in order: `level` (and `version`) must come before the parameters of that level, or
    // the card is a level-1 MOSFET and its bin limits (`lmin lmax wmin wmax level=54`, the SkyWater RF cells) are
    // unknown ("could not find a valid modelname")
    if params.iter().position(|p| p.key == "level").map(|i| i > 0).unwrap_or(false) || params.iter().position(|p| p.key == "version").map(|i| i > 0).unwrap_or(false) {
        let mut first: Vec<Param> = vec![];
        for key in ["level", "version"] {
            if let Some(i) = params.iter().position(|p| p.key == key) {
                first.push(params.remove(i));
            }
        }
        first.extend(params.drain(..));
        params = first;
        cx.rule(".model level/version moved first");
    }
    // RKM numbers in the card (`Lambda=1m2`): LTspice reads 1.2m, ngspice and PSpice read 1m. See model_number_text.
    let plist: Vec<String> = params.iter().map(|p| match &p.value {
        Some(v) => match model_number_text(cx.dialect, v) {
            Some((t, true)) => {
                cx.rule(RKM_MODEL_RULE);
                format!("{}={}", p.key, t)
            }
            Some((_, false)) => format!("{}={}", p.key, v),
            // (ngspice reads VERSION as text: `3.2.4` stays whole)
            None => match crate::map::ngspice_number_prefix_text(v).filter(|_| !(p.key == "version" && is_version(v))) {
                // `VTO=-5.00-5` (2N3993 / 2N3994 / JN3993 cards): ngspice reads -5.00, numparam would make it the expression -10
                Some(t) => {
                    cx.rule("number with a stray +n / -n suffix->leading number");
                    format!("{}={}", p.key, t)
                }
                None => format!("{}={}", p.key, model_value(cx, k, v)),
            },
        },
        None => p.key.clone(),
    }).collect();
    cx.emit(k, format!(".model {} {}({})", name, mtype, plist.join(" ")));
}

/// Index of the token after the node list of an element (`E1 a b c d ...` -> after a b).
fn tokens(line: &str) -> Vec<String> {
    split_tokens(line)
}

fn strip_braces(s: &str) -> String {
    let t = s.trim();
    if t.starts_with('{') && t.ends_with('}') && balanced(&t[1..t.len() - 1]) {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn balanced(s: &str) -> bool {
    let mut d = 0i32;
    for c in s.chars() {
        match c {
            '{' => d += 1,
            '}' => {
                d -= 1;
                if d < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    d == 0
}

/// PSpice reads `IF {a, b, c}` and `LIMIT{x, lo, hi}` as calls (UCC27200, LM5176); ngspice wants the parentheses. None when
/// there is no such call: a braced group after a name counts when it holds a comma of its own.
fn call_braces(e: &str) -> Option<String> {
    let mut c: Vec<char> = e.chars().collect();
    let mut found = false;
    for i in 0..c.len() {
        let word = c[..i].iter().rev().skip_while(|x| x.is_whitespace()).take_while(|x| x.is_ascii_alphanumeric() || **x == '_').last();
        if c[i] != '{' || !word.is_some_and(|x| x.is_ascii_alphabetic()) {
            continue;
        }
        let (mut d, mut comma, mut end) = (0i32, false, None);
        for (j, x) in c.iter().enumerate().skip(i) {
            match x {
                '{' | '(' => d += 1,
                '}' | ')' => d -= 1,
                ',' if d == 1 => comma = true,
                _ => {}
            }
            if d == 0 {
                end = Some(j);
                break;
            }
        }
        if let (true, Some(j)) = (comma, end.filter(|j| c[*j] == '}')) {
            c[i] = '(';
            c[j] = ')';
            found = true;
        }
    }
    found.then(|| c.into_iter().collect())
}

/// Behavioural expression for a B-source: braces removed, functions mapped, TEMP -> temper.
fn bexpr(cx: &mut Ctx, k: usize, e: &str) -> String {
    if let Some(out) = call_braces(e) {
        cx.rule("function arguments in braces->parentheses");
        return bexpr(cx, k, &out);
    }
    // LTspice's `smallsig()` (ADA4097-1 `B8 0 AC I=1m*Smallsig()`, AD8304, ADG switches), 1 in a small-signal analysis only, is a syntax error in ngspice
    // ("parsing stopped ... ) in"). ngspice has no such flag: the large-signal value 0 is the one that holds in DC and transient
    let low = e.to_ascii_lowercase();
    if low.contains("smallsig()") {
        let mut out = String::new();
        let mut at = 0;
        while let Some(i) = low[at..].find("smallsig()") {
            out.push_str(&e[at..at + i]);
            out.push('0');
            at += i + "smallsig()".len();
        }
        out.push_str(&e[at..]);
        cx.rule("LTspice smallsig()->0");
        return bexpr(cx, k, &out);
    }
    let mut rules = vec![];
    let mut bad = vec![];
    // SIMetrix / Micro-Cap `FREQ` (the AC frequency, Coilcraft skin-effect inductors `V = TIME > 0 ? ... : FREQ+1e-20 > 0
    // ? ...`, ~100 entries) is ngspice's `hertz`; a `{freq}` parameter inside braces stays. A ternary chain without
    // its last else (`a ? b : c ? d`) gets `: 0`.
    let e = {
        let mut out = String::with_capacity(e.len());
        let mut depth = 0i32;
        let mut word = String::new();
        let flush = |w: &mut String, out: &mut String, depth: i32, cx: &mut Ctx| {
            if !w.is_empty() {
                if depth == 0 && w.eq_ignore_ascii_case("freq") && !cx.env.contains_key("freq") {
                    out.push_str("hertz");
                    cx.rule("FREQ->hertz");
                } else {
                    out.push_str(w);
                }
                w.clear();
            }
        };
        for c in e.chars() {
            if c.is_ascii_alphanumeric() || c == '_' {
                word.push(c);
                continue;
            }
            flush(&mut word, &mut out, depth, cx);
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            out.push(c);
        }
        flush(&mut word, &mut out, depth, cx);
        let (mut q, mut co, mut par) = (0, 0, 0i32);
        for c in out.chars() {
            match c {
                '(' | '{' => par += 1,
                ')' | '}' => par -= 1,
                '?' if par == 0 => q += 1,
                ':' if par == 0 => co += 1,
                _ => {}
            }
        }
        if q > co {
            out.push_str(" : 0");
            cx.rule("ternary without else->: 0");
        }
        out
    };
    let e = strip_braces(&e);
    let e = aux_calls(cx, k, &e);
    let r = rewrite_functions(&e, &mut rules, &mut bad);
    let r = fix_booleans(&r, &mut rules);
    for x in rules {
        cx.rule(x);
    }
    for b in bad {
        cx.err(k, format!("`{b}` in a behavioural source has no ngspice equivalent."), &e.clone());
    }
    let (r, guarded) = guard_negative_powers(&r);
    if guarded {
        cx.rule("x^-c->pow(max(x,1e-30),-c)");
    }
    let mut map: Vec<(&str, &str)> = vec![("temp", "temper"), ("time", "time")];
    map.extend(PHYS_CONSTS.iter().copied().filter(|(n, _)| !cx.env.contains_key(*n)));
    let out = replace_ident(&r, &map);
    if out.contains("pwl(") && !cx.scope.is_empty() {
        let b = brace_params(&out, &cx.scope);
        if b != out {
            cx.rule("parameters inside pwl() expressions->braced");
            return paren_braces(cx, &b);
        }
    }
    paren_braces(cx, &out)
}

/// ngspice puts the value of a `{expr}` into a B-source expression as plain text, without parentheses: `x / {2*(a-b)}`
/// divides by 2 and multiplies by (a-b) (Harris PSW2 switch, `V(3,4)/{2* (VOFF-VON)}`: 4 times the exponent, the switch
/// never leaves its on state smoothly). A braced group that holds an operator gets its own parentheses.
fn paren_braces(cx: &mut Ctx, e: &str) -> String {
    let c: Vec<char> = e.chars().collect();
    let mut out = String::with_capacity(e.len() + 8);
    let mut i = 0;
    let mut changed = false;
    while i < c.len() {
        if c[i] == '{' {
            let mut d = 0i32;
            let mut j = i;
            while j < c.len() {
                match c[j] {
                    '{' => d += 1,
                    '}' => {
                        d -= 1;
                        if d == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            if j < c.len() {
                let inner: String = c[i + 1..j].iter().collect();
                let t = inner.trim();
                let has_op = t.char_indices().any(|(k, ch)| "+-*/^<>?:&|=%".contains(ch) && !(k == 0 && ch == '-') && !(ch == '-' && t[..k].ends_with(['e', 'E']) && t[..k].chars().rev().nth(1).map(|x| x.is_ascii_digit()).unwrap_or(false)));
                if has_op {
                    out.push_str("({");
                    out.push_str(&inner);
                    out.push_str("})");
                    changed = true;
                } else {
                    out.push('{');
                    out.push_str(&inner);
                    out.push('}');
                }
                i = j + 1;
                continue;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    if changed {
        cx.rule("braced expression in a B-source parenthesised");
    }
    out
}

/// Integrators and delays inside a behavioural expression, which ngspice B-sources lack: LTspice `idt(x[, ic])`,
/// PSpice `SDT(x)` / LTspice `sdt(x[, ic])` -> an XSPICE `int` code model (exact in DC: the output is ic, AC:
/// 1/s, and transient) fed by a B-source; `delay(x, td)` / `absdelay(x, td)` with a constant td -> a matched
/// lossless line driven by an ideal source (v_out(t) = x(t - td) exactly; AC exp(-s·td)). The call becomes
/// V(aux node). Reset arguments and variable delays stay unsupported (reported by `rewrite_functions`).
fn aux_calls(cx: &mut Ctx, k: usize, e: &str) -> String {
    let c: Vec<char> = e.chars().collect();
    let mut out = String::with_capacity(e.len());
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_alphabetic() || c[i] == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w: String = c[st..i].iter().collect::<String>().to_ascii_lowercase();
            let prev_ok = st == 0 || !(c[st - 1] == '.' || c[st - 1].is_ascii_alphanumeric());
            let mut j = i;
            while j < c.len() && c[j] == ' ' {
                j += 1;
            }
            if prev_ok && matches!(w.as_str(), "idt" | "sdt" | "idtmod" | "delay" | "absdelay") && c.get(j) == Some(&'(') {
                // arguments at depth 1
                let mut depth = 0;
                let mut args: Vec<String> = vec![];
                let mut cur = String::new();
                let mut end = None;
                for (q, &ch) in c.iter().enumerate().skip(j) {
                    match ch {
                        '(' | '{' => {
                            depth += 1;
                            if depth > 1 {
                                cur.push(ch);
                            }
                        }
                        ')' | '}' => {
                            depth -= 1;
                            if depth == 0 {
                                args.push(cur.trim().to_string());
                                end = Some(q);
                                break;
                            }
                            cur.push(ch);
                        }
                        ',' if depth == 1 => args.push(std::mem::take(&mut cur).trim().to_string()),
                        _ => cur.push(ch),
                    }
                }
                if let Some(end) = end {
                    let mut args: Vec<String> = args;
                    if let Some(a0) = args.first().cloned() {
                        args[0] = bexpr(cx, k, &a0);
                    }
                    let n = cx.aux;
                    let node = format!("aux{n}_{}", w);
                    let done = match (w.as_str(), args.len()) {
                        ("idt" | "sdt", 1 | 2) => {
                            cx.aux += 1;
                            let ic = args.get(1).cloned().unwrap_or_else(|| "0".into());
                            let ic = if spice_num(&ic).is_some() { ic } else { format!("{{{ic}}}") };
                            cx.emit(k, format!("B{node}_in {node}_in 0 V={}", args[0]));
                            cx.emit(k, format!("A{node} {node}_in {node} {node}_m"));
                            cx.emit(k, format!(".model {node}_m int(gain=1 out_ic={ic} out_lower_limit=-1e30 out_upper_limit=1e30)"));
                            cx.rule("idt()/sdt()->XSPICE int");
                            true
                        }
                        ("idtmod", 3 | 4) => {
                            // idtmod(x, ic, m[, off]) = the integral of x from ic wrapped into [off, off+m): the same
                            // int model, its output (never wrapped, so no reset is needed) folded by floor()
                            cx.aux += 1;
                            let ic = if spice_num(&args[1]).is_some() { args[1].clone() } else { format!("{{{}}}", args[1]) };
                            let m = bexpr(cx, k, &args[2]);
                            let off = args.get(3).map(|a| bexpr(cx, k, a)).unwrap_or_else(|| "0".into());
                            cx.emit(k, format!("B{node}_in {node}_in 0 V={}", args[0]));
                            cx.emit(k, format!("A{node} {node}_in {node} {node}_m"));
                            cx.emit(k, format!(".model {node}_m int(gain=1 out_ic={ic} out_lower_limit=-1e30 out_upper_limit=1e30)"));
                            cx.rule("idtmod()->XSPICE int + floor() wrap");
                            out.push_str(&format!("(V({node})-({m})*floor((V({node})-({off}))/({m})))"));
                            i = end + 1;
                            continue;
                        }
                        ("delay" | "absdelay", 2) if !has_v_or_i(&args[1]) => {
                            cx.aux += 1;
                            let td = if spice_num(&args[1]).is_some() { args[1].clone() } else { format!("{{{}}}", args[1]) };
                            cx.emit(k, format!("B{node}_in {node}_in 0 V={}", args[0]));
                            cx.emit(k, format!("T{node} {node}_in 0 {node} 0 Z0=1 TD={td}"));
                            cx.emit(k, format!("R{node} {node} 0 1"));
                            cx.rule("delay()->matched lossless line");
                            true
                        }
                        _ => false,
                    };
                    if done {
                        out.push_str(&format!("V({node})"));
                        i = end + 1;
                        continue;
                    }
                }
            }
            out.push_str(&c[st..i].iter().collect::<String>());
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// The expression reads a node voltage or a branch current.
fn has_v_or_i(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    let b = l.as_bytes();
    (0..b.len()).any(|i| (b[i] == b'v' || b[i] == b'i') && b.get(i + 1) == Some(&b'(') && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')))
}

/// `base^-c` with a non-integer constant c: ngspice stops on 0^-c ("0, -0.32209 out of range for ^") even in a
/// term that is multiplied by 0, which Micro-Cap / LTspice evaluate to 0 (Ayumi tube models gate such terms with
/// U()). The base is clamped to 1e-30 (a negative base is an error for a non-integer power anyway).
fn guard_negative_powers(s: &str) -> (String, bool) {
    let mut c: Vec<char> = s.chars().collect();
    let mut changed = false;
    let mut i = 0;
    while i < c.len() {
        // `^` or `**` (LTspice / PSpice power operators)
        let oplen = if c[i] == '^' { 1 } else if c[i] == '*' && c.get(i + 1) == Some(&'*') { 2 } else { 0 };
        if oplen == 0 {
            i += 1;
            continue;
        }
        // exponent: optional spaces, an optional '-', a number literal (with a fraction or an exponent); a
        // positive one only when below 1 (x**0.76 at x = 0: "0, -0.24 out of range for pwr", photo-resistors)
        let mut j = i + oplen;
        while j < c.len() && c[j] == ' ' {
            j += 1;
        }
        let neg = j < c.len() && c[j] == '-';
        // an exponent that is a parameter (`(v/Vj)**M`, Wolfspeed SiC capacitances: "0, -0.47 out of range for pwr"): its
        // sign is unknown, so the base is kept off zero
        let ident_exp = {
            let q = if neg { j + 1 } else { j };
            q < c.len() && (c[q].is_ascii_alphabetic() || c[q] == '_') && {
                let mut e = q;
                while e < c.len() && (c[e].is_ascii_alphanumeric() || c[e] == '_') {
                    e += 1;
                }
                // not a function call (`x**sqrt(y)`) and not a number with a unit
                c.get(e) != Some(&'(') && !c[q..e].iter().all(|ch| ch.is_ascii_digit())
            }
        };
        // a parenthesised exponent (`**(1-nd)`, Infineon OptiMOS L1 Cds: "0, -0.2 out of range for ^"): sign unknown too
        let paren_exp = !neg && j < c.len() && c[j] == '(';
        let ident_exp = ident_exp || paren_exp;
        if j >= c.len() || !(neg || c[j].is_ascii_digit() || c[j] == '.' || ident_exp) {
            i += oplen;
            continue;
        }
        let ns = j;
        if neg {
            j += 1;
        }
        let (num, ident_num) = if paren_exp {
            let mut depth = 0;
            while j < c.len() {
                if c[j] == '(' {
                    depth += 1;
                } else if c[j] == ')' {
                    depth -= 1;
                    if depth == 0 {
                        j += 1;
                        break;
                    }
                }
                j += 1;
            }
            (c[ns..j].iter().collect::<String>(), true)
        } else if ident_exp {
            while j < c.len() && (c[j].is_ascii_alphanumeric() || c[j] == '_') {
                j += 1;
            }
            (c[ns..j].iter().collect::<String>(), true)
        } else {
            while j < c.len() && (c[j].is_ascii_digit() || c[j] == '.' || c[j] == 'e' || c[j] == 'E' || ((c[j] == '-' || c[j] == '+') && matches!(c[j - 1], 'e' | 'E'))) {
                j += 1;
            }
            (c[ns..j].iter().collect::<String>(), false)
        };
        let digits = if neg { &num[1..] } else { &num[..] };
        let integer = digits.chars().all(|d| d.is_ascii_digit());
        let val = crate::text::spice_num(&num);
        // (a letter right after the number is a unit or a name: not a plain exponent)
        let glued = !ident_num && c.get(j).map(|ch| ch.is_ascii_alphabetic() || *ch == '_').unwrap_or(false);
        if !ident_num && (digits.is_empty() || integer || val.is_none() || glued || (!neg && val.unwrap() >= 1.0)) {
            i += oplen;
            continue;
        }
        // base: a parenthesised group (with its function name) or an identifier / number token
        let mut b = i;
        while b > 0 && c[b - 1] == ' ' {
            b -= 1;
        }
        let end = b;
        if b > 0 && c[b - 1] == ')' {
            let mut depth = 0;
            let mut p = b;
            while p > 0 {
                p -= 1;
                if c[p] == ')' {
                    depth += 1;
                } else if c[p] == '(' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            b = p;
            while b > 0 && (c[b - 1].is_ascii_alphanumeric() || c[b - 1] == '_') {
                b -= 1;
            }
        } else {
            while b > 0 && (c[b - 1].is_ascii_alphanumeric() || c[b - 1] == '_' || c[b - 1] == '.') {
                b -= 1;
            }
        }
        if b == end {
            i += 1;
            continue;
        }
        let base: String = c[b..end].iter().collect();
        let rep: Vec<char> = if ident_num { format!("pow(((abs({base}) < 1e-30) ? 1e-30 : ({base})), {num})") } else { format!("pow(max({base}, 1e-30), {num})") }.chars().collect();
        // iterative, scanning on after the replacement (a recursive rescan was quadratic on long expressions)
        let n = rep.len();
        c.splice(b..j, rep);
        i = b + n;
        changed = true;
    }
    (if changed { c.into_iter().collect() } else { s.to_string() }, changed)
}

fn replace_ident(s: &str, map: &[(&str, &str)]) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_alphabetic() || c[i] == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w: String = c[st..i].iter().collect();
            let next_paren = c.get(i) == Some(&'(');
            let prev_ok = st == 0 || !(c[st - 1] == '.' || c[st - 1].is_ascii_alphanumeric());
            match map.iter().find(|(a, _)| a.eq_ignore_ascii_case(&w)) {
                Some((_, b)) if !next_paren && prev_ok => out.push_str(b),
                _ => out.push_str(&w),
            }
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Rename calls `f(` of the functions `from` (case-insensitive, whole word) to `to(`.
fn rename_calls(s: &str, from: &[&str], to: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_alphabetic() || c[i] == '_' {
            let st = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let w: String = c[st..i].iter().collect();
            let prev_ok = st == 0 || !(c[st - 1] == '.' || c[st - 1].is_ascii_alphanumeric());
            if prev_ok && c.get(i) == Some(&'(') && from.iter().any(|f| f.eq_ignore_ascii_case(&w)) {
                out.push_str(to);
            } else {
                out.push_str(&w);
            }
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// `s` contains the identifier `id` (case-insensitive, whole word, not a function call).
fn has_ident(s: &str, id: &str) -> bool {
    replace_ident(s, &[(id, "\u{1}")]).contains('\u{1}')
}

/// Find a keyword (case-insensitive, whole word) and return the text after it.
fn after_keyword<'a>(line: &'a str, kw: &str) -> Option<(usize, &'a str)> {
    let l = line.to_ascii_lowercase();
    let mut from = 0;
    while let Some(p) = l[from..].find(kw) {
        let i = from + p;
        let before_ok = i == 0 || matches!(l.as_bytes()[i - 1], b' ' | b'\t');
        let after = i + kw.len();
        let after_ok = after >= l.len() || matches!(l.as_bytes()[after], b' ' | b'\t' | b'=' | b'{' | b'(');
        if before_ok && after_ok {
            return Some((i, &line[after..]));
        }
        from = i + 1;
    }
    None
}

/// First `{...}` group of `s` (outer braces removed) and the rest.
fn brace_group(s: &str) -> Option<(String, &str)> {
    let t = s.trim_start().trim_start_matches('=').trim_start();
    if !t.starts_with('{') {
        // single token expression; an unbraced expression with spaces (`VALUE=({Ka}+{Kb}*V(1,2))* POW(V(1,2)+{EPS},{EX})`,
        // LTspice) goes on while the parentheses are open or an operator ends / starts the next word
        let ops = |c: char| "*+-/^<>?:&|=!,".contains(c);
        let mut end = t.find(char::is_whitespace).unwrap_or(t.len());
        loop {
            let head = &t[..end];
            let open = head.matches('(').count() as i32 - head.matches(')').count() as i32;
            let rest = t[end..].trim_start();
            let more = open > 0 || (!rest.is_empty() && !rest.contains('=') && (head.ends_with(ops) || rest.starts_with(ops)));
            if !more || rest.is_empty() {
                break;
            }
            let start = t.len() - rest.len();
            end = rest.find(char::is_whitespace).map(|p| start + p).unwrap_or(t.len());
        }
        return if end == 0 { None } else { Some((t[..end].to_string(), &t[end..])) };
    }
    let mut d = 0;
    for (i, c) in t.char_indices() {
        if c == '{' {
            d += 1;
        } else if c == '}' {
            d -= 1;
            if d == 0 {
                return Some((t[1..i].to_string(), &t[i + 1..]));
            }
        }
    }
    None
}

/// LTspice's Chan core inductor `Lp n1 n2 Hc=14 Bs=0.51 Br=0.1 A=71u Lm=70.4m Lg=40u N=11` (Würth WE-FLEX+ / WE-SLM
/// transformers, 64 catalog entries): ngspice has no such inductor (its J-A `CORE` model takes other parameters). Chan's
/// B(H) = Bs (H + Hc) / (|H + Hc| + Hc (Bs/Br - 1)) has the initial slope dB/dH = Br (Bs - Br) / (Hc Bs) at H = 0, so
/// mu_r = Br (Bs - Br) / (Hc Bs mu0) and the winding is L = N^2 mu0 A / (Lg + Lm / mu_r). The model keeps that
/// small-signal inductance; saturation and hysteresis are dropped (approximate, noted).
fn chan_core(cx: &mut Ctx, k: usize, line: &str) -> bool {
    let toks = tokens(line);
    if toks.len() < 4 || !toks[0].to_ascii_lowercase().starts_with('l') {
        return false;
    }
    let kv: HashMap<String, String> = toks[3..].iter().filter_map(|t| t.split_once('=')).map(|(a, b)| (a.to_ascii_lowercase(), strip_braces(b.trim()))).collect();
    let get = |key: &str| kv.get(key).filter(|v| !v.is_empty()).map(|v| format!("({v})"));
    let (Some(hc), Some(bs), Some(br), Some(a), Some(lm), Some(n)) = (get("hc"), get("bs"), get("br"), get("a"), get("lm"), get("n")) else { return false };
    let lg = get("lg").unwrap_or_else(|| "(0)".into());
    let mu0 = "1.25663706212e-6";
    let l = format!("{{{n}**2*{mu0}*{a}/({lg}+{lm}*{hc}*{bs}*{mu0}/({br}*({bs}-{br})))}}");
    cx.rule("LTspice Chan core inductor->linear inductor (initial permeability)");
    cx.note(k, format!("{}: LTspice's Chan core (Hc / Bs / Br / A / Lm / Lg / N) has no ngspice equivalent. The winding is the small-signal inductance N^2 mu0 A / (Lg + Lm / mu_r) with mu_r from the Chan curve at H = 0, saturation and hysteresis are not modelled.", toks[0]), line);
    cx.emit(k, format!("{} {} {} {}", toks[0], toks[1], toks[2], l));
    true
}

/// Strip parentheses that enclose the whole text.
fn strip_outer_parens(s: &str) -> &str {
    let mut t = s.trim();
    while t.starts_with('(') && t.ends_with(')') {
        let mut depth = 0i32;
        let mut whole = true;
        for (i, ch) in t.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 && i + 1 < t.len() {
                        whole = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !whole {
            break;
        }
        t = t[1..t.len() - 1].trim();
    }
    t
}

/// `if(c, t, f)` or `(c) ? (t) : (f)` as (c, t, f).
fn if_then_else(s: &str) -> Option<(String, String, String)> {
    let t = strip_outer_parens(s);
    let args_of = |body: &str| -> Option<Vec<String>> {
        let (mut depth, mut cur, mut args) = (0i32, String::new(), vec![]);
        for ch in body.chars() {
            match ch {
                '(' | '{' => depth += 1,
                ')' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    args.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(ch);
        }
        args.push(cur);
        (depth == 0).then_some(args)
    };
    let low = t.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("if") {
        let rest_t = rest.trim_start();
        if rest_t.starts_with('(') && rest_t.ends_with(')') {
            let off = t.len() - rest_t.len();
            let inner = strip_outer_parens(&t[off..]);
            if t[off..].trim_start().starts_with('(') && inner.len() + 2 == t[off..].trim().len() {
                let a = args_of(inner)?;
                if a.len() == 3 {
                    return Some((a[0].trim().into(), a[1].trim().into(), a[2].trim().into()));
                }
            }
        }
    }
    let (mut depth, mut q, mut colon, mut nest) = (0i32, None, None, 0i32);
    for (i, ch) in t.char_indices() {
        match ch {
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            '?' if depth == 0 => {
                if q.is_none() {
                    q = Some(i);
                } else {
                    nest += 1;
                }
            }
            ':' if depth == 0 && q.is_some() => {
                if nest == 0 {
                    colon = Some(i);
                    break;
                }
                nest -= 1;
            }
            _ => {}
        }
    }
    let (q, c) = (q?, colon?);
    Some((t[..q].trim().into(), t[q + 1..c].trim().into(), t[c + 1..].trim().into()))
}

/// `x > a` / `x <= a` as (x, is_greater, a), whitespace removed and lower-cased. One top-level comparison only.
fn comparison(s: &str) -> Option<(String, bool, String)> {
    let t: String = strip_outer_parens(s).chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    let (mut depth, mut at) = (0i32, vec![]);
    for (i, ch) in t.char_indices() {
        match ch {
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            '<' | '>' if depth == 0 => at.push(i),
            _ => {}
        }
    }
    if at.len() != 1 {
        return None;
    }
    let i = at[0];
    let gt = t.as_bytes()[i] == b'>';
    let rhs = t[i + 1..].trim_start_matches('=');
    Some((t[..i].to_string(), gt, rhs.to_string()))
}

/// PSpice `STATE(n, x)` is the value of `x` at the previous time step. The one use in the wild (`nvt4858hk.lib`,
/// 27 power-clamp / IO models) is the edge-time latch
///   `E<S> S ref VALUE={IF(V(X) > a, IF(STATE(1, V(X)) < a, TIME, STATE(1, V(S))), STATE(1, V(S)))}`
/// (the latch holds its own previous value, takes `val` when `X` has just risen through `a`; the falling form has
/// the two comparisons reversed). ngspice B-sources cannot read a previous step, and an edge test through a
/// delayed copy would miss any edge shorter than a step, so the latch becomes a track-and-hold: a capacitor on S
/// charged to `val` whenever `X` is not past the threshold and left alone otherwise. At the last step before the
/// edge S therefore equals `val` at that step, as with STATE. (Before the first edge S follows TIME instead of
/// staying 0; the models only use S together with `X` past the threshold, where both agree.) A 1e15 Ohm resistor
/// gives S its value at an operating point past the threshold.
fn state_latch(cx: &mut Ctx, k: usize, name: &str, np: &str, nm: &str, e: &str, line: &str) -> bool {
    let norm = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase() };
    let Some((c1, t1, f1)) = if_then_else(e) else { return false };
    let Some((c2, val, h1)) = if_then_else(&t1) else { return false };
    let hold = |h: &str| -> bool {
        let h = norm(strip_outer_parens(h));
        let own = [format!("v({})", np.to_ascii_lowercase()), format!("v({},0)", np.to_ascii_lowercase())];
        h.strip_prefix("state(").and_then(|r| r.strip_suffix(')')).and_then(|r| r.split_once(',')).is_some_and(|(n, x)| n.parse::<u32>().is_ok() && own.iter().any(|o| o == x))
    };
    if !hold(&h1) || !hold(&f1) {
        return false;
    }
    let (Some((x1, gt1, a1)), Some((x2, gt2, a2))) = (comparison(&c1), comparison(&c2)) else { return false };
    let Some(prev) = x2.strip_prefix("state(").and_then(|r| r.strip_suffix(')')).and_then(|r| r.split_once(',')) else { return false };
    if prev.1 != x1 || a1 != a2 || gt1 == gt2 || prev.0.parse::<u32>().is_err() {
        return false;
    }
    if val.to_ascii_lowercase().contains("state") || val.contains(&format!("({np})")) {
        return false;
    }
    let ex = bexpr(cx, k, &format!("IF({}, 0, ({}) - V({}))", c1, val, np));
    cx.rule("PSpice STATE() edge latch->track-and-hold capacitor");
    cx.note(k, format!("{name}: STATE() edge latch replaced by a capacitor that follows {val} while the input is not past the threshold and holds it after the edge."), line);
    cx.renames.push((name.to_string(), format!("B{name}")));
    cx.emit(k, format!("B{name} {nm} {np} I={ex}"));
    cx.emit(k, format!("C{name}_hold {np} {nm} 1p"));
    // the held node needs a value at DC: 0, as PSpice's latch before its first edge (without it "singular matrix"; it
    // leaks 0.1 % a second)
    cx.emit(k, format!("R{name}_hold {np} {nm} 1e15"));
    true
}

/// The largest argument `exp()` of a node voltage may take in a converted B source (e^300 = 2e130). Far above anything a
/// leakage fit means (the same card's `exp(vc3*v)` is e^20 at its breakdown voltage), and 50 was too tight: it sent a
/// bidirectional TVS (P4SMAJ6P5CA) to a false solution of -1e10 V that the unclamped card did not have.
pub const EXP_CLAMP: f64 = 300.0;

/// `exp(x)` in a B-source expression where `x` reads a node voltage (`v(` ...) or one of `vars` (the parameters of a `.func`),
/// written `exp(min(x, 300))`: a vendor leakage term `vc2*exp(vc3*v(K,A))` (Panjit zeners, TVS diodes and rectifiers, 1,292 files)
/// overflows once Newton steps the node far past the knee (a current source into a node with nothing but a leakage conductance:
/// the first step is I/G, megavolts), and ngspice stops on the false solution (BZT52-C5V1 driven by 5 mA read 5.7 MV with no
/// warning). Returns the new text and whether anything was wrapped; an argument with neither (a temperature term) or one that is
/// already clamped is left alone.
fn clamp_exp_args(ex: &str, vars: &[String]) -> (String, bool) {
    let lower = ex.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let mut out = String::with_capacity(ex.len() + 16);
    let (mut i, mut done, mut last) = (0usize, false, 0usize);
    while i + 4 <= lb.len() {
        if &lb[i..i + 4] == b"exp(" && (i == 0 || !(lb[i - 1].is_ascii_alphanumeric() || lb[i - 1] == b'_' || lb[i - 1] == b'.')) {
            // matching close parenthesis
            let (mut depth, mut j) = (0i32, i + 3);
            let mut close = None;
            while j < lb.len() {
                match lb[j] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(j);
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            let Some(c) = close else { break };
            let arg = &lower[i + 4..c];
            let already = arg.trim_start().starts_with("min(");
            let reads_var = arg.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_')).any(|t| vars.iter().any(|v| v.eq_ignore_ascii_case(t)));
            if !already && (arg.contains("v(") || reads_var) {
                out.push_str(&ex[last..i + 4]);
                out.push_str(&format!("min({}, {})", &ex[i + 4..c], EXP_CLAMP));
                last = c;
                done = true;
            }
            i = c + 1;
            continue;
        }
        i += 1;
    }
    out.push_str(&ex[last..]);
    (out, done)
}

/// The parameter names of a `.func name(a, b) {body}` line.
fn func_params(line: &str) -> Vec<String> {
    let Some(o) = line.find('(') else { return vec![] };
    let Some(c) = line[o..].find(')') else { return vec![] };
    line[o + 1..o + c].split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// `Bg1 K A I=irpwr(v(K,A))` where `.func irpwr(v) {... v**vc2 ...}` (Panjit zeners, 108 files): a leakage conductance across its own
/// terminals, defined for the reverse voltage only. `v**1.2` of a negative base is NaN in ngspice, and a current source into the node
/// sends the first Newton step to a negative megavolt (BZT52-C4V7 read -17 MV). The control is floored at 0, which is the only side
/// the vendor's fit means. Applies to a call of a `.func` whose body has a power, with the source's own voltage as the argument.
fn floor_self_control(cx: &Ctx, np: &str, nm: &str, ex: &str) -> Option<String> {
    let norm = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase() };
    let e = norm(ex);
    let arg = format!("(v({},{}))", norm(np), norm(nm));
    let f = e.strip_suffix(&arg)?;
    if f.is_empty() || !f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let def = format!(".func{f}(");
    let powered = cx.src.lines.iter().any(|l| {
        let t = norm(l);
        t.starts_with(&def) && (t.contains("**") || t.contains('^') || t.contains("pow("))
    });
    powered.then(|| format!("{}(max(v({},{}), 0))", &ex.trim()[..f.len()], np, nm))
}

/// A `.func` of the deck whose body has an `exp()` or a power is called in `ex`.
fn calls_overflowing_func(cx: &Ctx, ex: &str) -> bool {
    let e = ex.to_ascii_lowercase();
    cx.src.lines.iter().any(|l| {
        let t = l.to_ascii_lowercase();
        let t = t.trim_start();
        let Some(rest) = t.strip_prefix(".func") else { return false };
        let name: String = rest.trim_start().chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        !name.is_empty() && e.contains(&format!("{name}(")) && (rest.contains("exp(") || rest.contains("**") || rest.contains('^') || rest.contains("pow("))
    })
}

/// Every `v(a,b)` in `ex` is the source's own terminal voltage (`v(np,nm)` or `v(nm,np)`), and there is at least one: a conductance
/// across its own terminals, with no other node or temperature pin in it (Infineon's `Gs s1 s VALUE={V(s1,s)/(Rs*(1+...V(Tj)...))}` has one).
fn reads_only_own_voltage(ex: &str, np: &str, nm: &str) -> bool {
    let lower = ex.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let (np, nm) = (np.to_ascii_lowercase(), nm.to_ascii_lowercase());
    let mut n = 0;
    let mut i = 0;
    while i + 2 <= lb.len() {
        if &lb[i..i + 2] == b"v(" && (i == 0 || !(lb[i - 1].is_ascii_alphanumeric() || lb[i - 1] == b'_')) {
            let Some(c) = lower[i..].find(')') else { return false };
            let args: Vec<&str> = lower[i + 2..i + c].split(',').map(|a| a.trim()).collect();
            if args.len() != 2 || !((args[0] == np && args[1] == nm) || (args[0] == nm && args[1] == np)) {
                return false;
            }
            n += 1;
            i += c;
        }
        i += 1;
    }
    n > 0
}

/// A diode element of the subcircuit that holds line `k` sits across the same two nodes as the source `np nm`.
fn parallel_to_diode(cx: &Ctx, k: usize, np: &str, nm: &str) -> bool {
    let lines = &cx.src.lines;
    let start = (0..=k.min(lines.len().saturating_sub(1))).rev().find(|&i| first_lower(&lines[i]) == ".subckt").unwrap_or(0);
    let end = (k..lines.len()).find(|&i| first_lower(&lines[i]) == ".ends").unwrap_or(lines.len());
    lines[start..end].iter().any(|l| {
        if !first_lower(l).starts_with('d') {
            return false;
        }
        let t = tokens(l);
        t.len() > 3 && ((t[1].eq_ignore_ascii_case(np) && t[2].eq_ignore_ascii_case(nm)) || (t[1].eq_ignore_ascii_case(nm) && t[2].eq_ignore_ascii_case(np)))
    })
}

fn convert_eg(cx: &mut Ctx, k: usize, line: &str) {
    let toks = tokens(line);
    if toks.len() < 3 {
        cx.emit(k, line.to_string());
        return;
    }
    let name = toks[0].clone();
    let is_g = name.to_ascii_lowercase().starts_with('g');
    let (np, nm) = (toks[1].clone(), toks[2].clone());
    // a voltage source across one node (TLV4062: `eout x x value=...` inside a TI macro): "instance e.xdut...eout is a shorted VCVS"; it can only ever read 0 = 0
    if !is_g && np.eq_ignore_ascii_case(&nm) && name.to_ascii_lowercase().starts_with('e') && !current_is_read(cx, &name) {
        cx.rule("voltage source across one node removed");
        cx.emit(k, format!("* {line}"));
        return;
    }
    let lower = line.to_ascii_lowercase();
    if lt_controlled_source(cx, k, &toks, is_g) {
        return;
    }
    // VALUE= / VOL= / CUR=
    for kw in ["value", "vol", "cur"] {
        if let Some((_, rest)) = after_keyword(line, kw) {
            // a node named so is no keyword: `EVOL VOL VEE TABLE { V(VIMONINV) } = ...` (TI OPA858, THS4531A) became BEVOL VOL VEE V=VEE, "Undefined parameter [vee]"
            if kw != "value" && !rest.trim_start().starts_with(['=', '{', '\'']) {
                continue;
            }
            if lower.contains(" poly") {
                break;
            }
            let Some((e, _)) = brace_group(rest) else { break };
            if !is_g && e.to_ascii_lowercase().contains("state") && state_latch(cx, k, &name, &np, &nm, &e, line) {
                return;
            }
            let ex = bexpr(cx, k, &e);
            let (ex, clamped) = clamp_exp_args(&ex, &[]);
            if clamped {
                cx.rule("exp() of a node voltage clamped (overflow)");
            }
            let mut floored = false;
            let ex = if is_g { floor_self_control(cx, &np, &nm, &ex).map(|x| { cx.rule("leakage conductance control floored at 0 (power of a negative base)"); floored = true; x }).unwrap_or(ex) } else { ex };
            if is_g && (clamped || floored || calls_overflowing_func(cx, &ex)) && reads_only_own_voltage(&ex, &np, &nm) && parallel_to_diode(cx, k, &np, &nm) {
                cx.rule(LEAK_OVERFLOW_RULE);
            }
            cx.rule("E/G VALUE->B");
            cx.renames.push((name.clone(), format!("B{name}")));
            cx.emit(k, format!("B{} {} {} {}={}", name, np, nm, if is_g { "I" } else { "V" }, ex));
            return;
        }
    }
    if after_keyword(line, "table").is_some() {
        let (e, pts) = match table_parts(line) {
            Ok(t) => {
                if t.dropped_word {
                    cx.rule("TABLE trailing word dropped");
                    cx.note(k, format!("{name}: a word after the last TABLE pair was ignored."), line);
                }
                if t.closed_points > 0 {
                    cx.rule("TABLE point without its closing bracket");
                    cx.note(k, format!("{name}: a TABLE point has no closing bracket. It was added."), line);
                }
                (t.expr, t.pts)
            }
            Err(TableErr::NoInput) => {
                cx.err(k, format!("{name}: TABLE without an input expression."), line);
                cx.emit(k, format!("* unsupported: {line}"));
                return;
            }
            Err(TableErr::Bracket) => {
                cx.err(k, format!("{name}: a TABLE point has no closing bracket and its x values do not rise."), line);
                cx.emit(k, format!("* unsupported: {line}"));
                return;
            }
            Err(TableErr::Odd(n)) => {
                cx.err(k, format!("{name}: TABLE has {n} values. It needs (x, y) pairs."), line);
                cx.emit(k, format!("* unsupported: {line}"));
                return;
            }
        };
        let ex = bexpr(cx, k, &e);
        let pts: Vec<String> = pts.iter().map(|p| if spice_num(p).is_some() { p.clone() } else { bexpr(cx, k, p) }).collect();
        cx.rule("TABLE->pwl");
        cx.renames.push((name.clone(), format!("B{name}")));
        cx.emit(k, format!("B{} {} {} {}={}", name, np, nm, if is_g { "I" } else { "V" }, crate::expr::table_expr(&ex, &pts)));
        return;
    }
    if let Some((li, rest)) = after_keyword(line, "laplace") {
        // LTspice 4-node form `E1 out 0 in 0 Laplace=1/(1+s*tau)` / `laplace(H)`: input V(nc+, nc-)
        let head = split_tokens(&line[..li]);
        if head.len() >= 5 {
            let h = rest.trim().trim_start_matches('=').trim();
            let h = strip_braces(h);
            cx.renames.push((name.clone(), format!("B{name}")));
            laplace(cx, k, line, &name, &np, &nm, is_g, &format!("V({},{})", head[3], head[4]), &h);
            return;
        }
        let Some((input, rest)) = brace_group(rest) else {
            cx.err(k, format!("{name}: LAPLACE without an input expression."), line);
            cx.emit(k, format!("* unsupported: {line}"));
            return;
        };
        let Some((h, _)) = brace_group(rest) else {
            cx.err(k, format!("{name}: LAPLACE without a transfer function."), line);
            cx.emit(k, format!("* unsupported: {line}"));
            return;
        };
        cx.renames.push((name.clone(), format!("B{name}")));
        laplace(cx, k, line, &name, &np, &nm, is_g, &input, &h);
        return;
    }
    if after_keyword(line, "chebyshev").is_some() {
        cx.err(k, format!("{name}: PSpice CHEBYSHEV filter has no ngspice equivalent."), line);
        cx.emit(k, format!("* unsupported: {line}"));
        return;
    }
    // `POLY 1 ...` (count without parentheses) -> `POLY(1) ...`
    if let Some((i, rest)) = after_keyword(line, "poly") {
        let r = rest.trim_start();
        let n: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !n.is_empty() && !r.starts_with('(') {
            cx.rule("POLY n->POLY(n)");
            let l2 = format!("{}POLY({}){}", &line[..i], n, &r[n.len()..]);
            let l3 = poly_pad(cx, &l2, 2);
            cx.emit(k, l3);
            return;
        }
        let l3 = poly_pad(cx, line, 2);
        cx.emit(k, l3);
        return;
    }
    if after_keyword(line, "freq").is_some() {
        cx.rule("FREQ kept (ngspice xfer)");
    }
    // `E_U5_E1 out 0 in 0 1/32` (TI LM26480 exports): PSpice takes an arithmetic gain without braces, ngspice reads
    // "unknown parameter (/)"
    if toks.len() == 6 && spice_num(&toks[5]).is_none() && !toks[5].contains(['{', '=', '(']) && toks[5].starts_with(|c: char| c.is_ascii_digit() || c == '.') && toks[5].contains(['/', '*']) {
        cx.rule("E/G gain expression->{expr}");
        cx.emit(k, format!("{} {} {} {} {} {{{}}}", toks[0], toks[1], toks[2], toks[3], toks[4], toks[5]));
        return;
    }
    cx.emit(k, line.to_string());
}

/// LTspice instance parameters on linear and POLY(1) E/G sources: `G7 3 N6 5 3 10m vto=-10m dir=1` (a
/// one-sided transconductance: conducts only past the threshold, in the direction of `dir`) and `max=` /
/// `min=` output limits (`g0 17 0 poly(1) 303 0 0 1.71e-06 -3.3e-07 max=3e-06 min=-1e-06`), in LTspice's
/// own models of ADI / LT parts (~150 failing decks: "MIF-ERROR ... Bad real value"). ngspice has neither;
/// the source becomes a B-source. LTspice does not document vto / dir, so that part is approximate.
fn lt_controlled_source(cx: &mut Ctx, k: usize, toks: &[String], is_g: bool) -> bool {
    let kv = |key: &str| toks.iter().find_map(|t| t.split_once('=').filter(|(a, _)| a.eq_ignore_ascii_case(key)).map(|(_, b)| b.to_string()));
    let (vto, dir, mx, mn) = (kv("vto"), kv("dir"), kv("max"), kv("min"));
    if vto.is_none() && dir.is_none() && mx.is_none() && mn.is_none() {
        return false;
    }
    let pos: Vec<&String> = toks.iter().filter(|t| !t.contains('=')).collect();
    let name = &toks[0];
    let (np, nm) = (&toks[1], &toks[2]);
    let num = |t: &str| if spice_num(t).is_some() { t.to_string() } else { format!("({})", strip_braces(t)) };
    let y = if pos.get(3).map(|t| t.to_ascii_lowercase() == "poly(1)").unwrap_or(false) && pos.len() >= 7 {
        let x = format!("V({},{})", pos[4], pos[5]);
        let terms: Vec<String> = pos[6..].iter().enumerate().map(|(i, c)| match i {
            0 => num(c),
            1 => format!("{}*{x}", num(c)),
            _ => format!("{}*pow({x},{i})", num(c)),
        }).collect();
        terms.join(" + ")
    } else if pos.len() == 6 && spice_num(pos[5]).is_some() || (pos.len() == 6 && pos[5].starts_with('{')) {
        let x = format!("V({},{})", pos[3], pos[4]);
        let g = num(pos[5]);
        match (&vto, &dir) {
            (None, None) => format!("{g}*{x}"),
            _ => {
                let vt = vto.clone().map(|v| num(&v)).unwrap_or_else(|| "0".into());
                let d = dir.clone().and_then(|d| spice_num(&d)).unwrap_or(1.0);
                cx.rule("LTspice E/G vto/dir->B-source (approximate)");
                if d < 0.0 {
                    format!("{g}*min({x}-{vt},0)")
                } else {
                    format!("{g}*max({x}-{vt},0)")
                }
            }
        }
    } else {
        return false;
    };
    let mut y = y;
    if let Some(m) = &mx {
        y = format!("min({y},{})", num(m));
    }
    if let Some(m) = &mn {
        y = format!("max({y},{})", num(m));
    }
    cx.rule("LTspice E/G max/min/vto->B-source");
    cx.renames.push((name.clone(), format!("B{name}")));
    cx.emit(k, format!("B{name} {np} {nm} {}={y}", if is_g { "I" } else { "V" }));
    true
}

/// An E / G `TABLE` card split into its input expression and point list ([`table_parts`]).
pub(crate) struct TableCard {
    /// tokens before the keyword (`E1 out 0` or the 4-node `G1 0 N2 4 N2`)
    pub head: Vec<String>,
    /// input expression (`V(nc+,nc-)` for the 4-node form), without its braces
    pub expr: String,
    pub pts: Vec<String>,
    /// the 4-node LTspice form `E1 out 0 in 0 table(x1 y1 ...)`
    pub four_node: bool,
    /// a bare word after the last pair was dropped
    pub dropped_word: bool,
    /// points that got their missing closing bracket ([`close_points`])
    pub closed_points: usize,
}

pub(crate) enum TableErr {
    NoInput,
    Odd(usize),
    /// a point without its closing bracket whose repair gives x values that do not rise
    Bracket,
}

/// Close a TABLE point that the next one follows without a bracket: `(1,3)(1.2,2.8(1.5,2.7)` (TPS61220) reads
/// `(1,3)(1.2,2.8)(1.5,2.7)`. Only where a whole number stands right before the bracket and is the second value of its
/// group: `x2(`, `V1(` and `2*(` are expressions and stay. Returns the list and how many points were closed.
fn close_points(list: &str) -> (String, usize) {
    let mut out = String::with_capacity(list.len() + 1);
    // where the open groups start in `out`
    let mut open: Vec<usize> = vec![];
    let mut closed = 0;
    for ch in list.chars() {
        if ch == '(' {
            if let Some(&at) = open.last() {
                let group = &out[at..];
                let values: Vec<&str> = group.split(|c: char| c == ',' || c.is_whitespace()).filter(|v| !v.is_empty()).collect();
                if group.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '.') && values.len() == 2 && values.iter().all(|v| spice_num(v).is_some()) {
                    out.push(')');
                    open.pop();
                    closed += 1;
                }
            }
            out.push(ch);
            open.push(out.len());
            continue;
        }
        if ch == ')' {
            open.pop();
        }
        out.push(ch);
    }
    (out, closed)
}

/// Parse the `TABLE` of an E / G card: PSpice `TABLE {expr} [=] (x1,y1) (x2,y2) ...` (also `((x,y)...)`, stray or
/// missing closing parentheses) and the LTspice / PSpice 4-node form `G1 0 N2 4 N2 table(0 0 10 {2*slew*Cout})`.
pub(crate) fn table_parts(line: &str) -> Result<TableCard, TableErr> {
    let Some((ti, rest)) = after_keyword(line, "table") else { return Err(TableErr::NoInput) };
    // LTspice / PSpice 4-node form `G1 0 N2 4 N2 table(0 0 10 {2*slew*Cout})`, `TABLE=(...)`, `TABLE={...}`:
    // the input is V(nc+, nc-) and everything after the keyword is the point list
    let head = split_tokens(&line[..ti]);
    let four_node = head.len() >= 5;
    let (e, list) = if four_node {
        (format!("V({},{})", head[3], head[4]), rest.to_string())
    } else {
        let Some((e, rest)) = brace_group(rest) else { return Err(TableErr::NoInput) };
        (e, rest.to_string())
    };
    let (list, closed_points) = close_points(&list);
    // a stray closing parenthesis after the last pair (`((-1,-1n)(0,0)(2.00,1n))(2.2,1))`, Bordodynov MCP65xx_my)
    let list = {
        let (mut d, mut out) = (0i32, String::with_capacity(list.len()));
        for ch in list.chars() {
            match ch {
                '(' | '{' => d += 1,
                ')' | '}' => {
                    if d == 0 {
                        continue;
                    }
                    d -= 1;
                }
                _ => {}
            }
            out.push(ch);
        }
        // (and an unclosed one, `((-2.2,-1)((-2.00,-1n)(0,0)(1,1n))`)
        for _ in 0..d.max(0) {
            out.push(')');
        }
        out
    };
    let mut pts = table_points(list.trim().trim_start_matches('=').trim());
    // a bare word after the last pair (`+ VT` closing the IBIS-generated tables of the NVT4858HK models)
    let mut dropped_word = false;
    if pts.len() % 2 == 1 && pts.last().map(|w| w.chars().all(|c| c.is_ascii_alphabetic())).unwrap_or(false) {
        pts.pop();
        dropped_word = true;
    }
    if pts.len() < 2 || pts.len() % 2 != 0 {
        return Err(TableErr::Odd(pts.len()));
    }
    if closed_points > 0 {
        let x: Vec<Option<f64>> = pts.iter().step_by(2).map(|p| spice_num(p)).collect();
        if !x.windows(2).all(|w| matches!((w[0], w[1]), (Some(a), Some(b)) if a < b)) {
            return Err(TableErr::Bracket);
        }
    }
    Ok(TableCard { head, expr: e, pts, four_node, dropped_word, closed_points })
}

/// The values of a TABLE point list: `(0,0) (1,1m)`, `0.0, 0.0 1e-10, 2.6e-10`, `(5 0,7 96.2m)`,
/// `{((-limit),(limit),0,0,(limit),(limit))}`, `(0 0 10 {2*slew*Cout})`. Groups that hold several items are
/// dissolved; a group with one item (`(limit)`, `{2*slew*Cout}`) is an expression and kept.
fn table_points(s: &str) -> Vec<String> {
    fn items(s: &str) -> Vec<String> {
        let c: Vec<char> = s.chars().collect();
        let mut out = vec![];
        let mut cur = String::new();
        let mut depth = 0i32;
        for &ch in &c {
            match ch {
                '(' | '{' => {
                    // adjacent groups `(0, 0)(500M,16E-18)` are separate items
                    if depth == 0 && (cur.ends_with(')') || cur.ends_with('}')) {
                        out.push(std::mem::take(&mut cur));
                    }
                    depth += 1;
                    cur.push(ch);
                }
                ')' | '}' => {
                    depth -= 1;
                    cur.push(ch);
                }
                ',' | ' ' | '\t' if depth == 0 => {
                    if !cur.trim().is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                }
                _ => cur.push(ch),
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur);
        }
        out
    }
    let mut res = vec![];
    for it in items(s) {
        let t = it.trim();
        let grouped = (t.starts_with('(') && t.ends_with(')')) || (t.starts_with('{') && t.ends_with('}'));
        if grouped && t.len() >= 2 {
            let inner = &t[1..t.len() - 1];
            // the outer group must enclose the whole item
            let mut d = 0i32;
            let encloses = t.char_indices().all(|(i, ch)| {
                match ch {
                    '(' | '{' => d += 1,
                    ')' | '}' => d -= 1,
                    _ => {}
                }
                d > 0 || i == t.len() - 1
            });
            if encloses {
                let sub = items(inner);
                // a brace group is an expression unless it holds a comma list (`{2 * slew}` stays whole)
                let mut d = 0i32;
                let top_comma = inner.chars().any(|ch| {
                    match ch {
                        '(' | '{' => d += 1,
                        ')' | '}' => d -= 1,
                        _ => {}
                    }
                    ch == ',' && d == 0
                });
                let brace = t.starts_with('{');
                if sub.len() > 1 && (!brace || top_comma) {
                    res.extend(table_points(inner));
                    continue;
                }
                // `TABLE {V(x)} ( (-10,0.74, 0,0.74, 10,1.82) )` (TI TPS6301x): a group wrapping the one group of values
                if sub.len() == 1 && sub[0].trim().starts_with('(') {
                    let r = table_points(inner);
                    if r.len() > 1 {
                        res.extend(r);
                        continue;
                    }
                }
            }
        }
        res.push(t.to_string());
    }
    res
}

/// `POLY 4 ...` -> `POLY(4) ...`; None when the line has no count without parentheses.
fn poly_count_parens(line: &str) -> Option<String> {
    let (i, rest) = after_keyword(line, "poly")?;
    let r = rest.trim_start();
    let n: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
    (!n.is_empty()).then(|| format!("{}POLY({}){}", &line[..i], n, &r[n.len()..]))
}

/// `POLY(n)` with a single coefficient (`E_ICCSAT_HIGH ICC_OUT_HIGH 0 POLY(1) VCCP VCCN 0`, ST op-amp
/// macromodels): ngspice's XSPICE poly needs at least two ("Too few values for parameter 'coef' ... fatal").
/// The missing coefficients are 0, so a zero is appended. `per_input` = control tokens per input (2 nodes for
/// E/G, 1 source name for F/H).
fn poly_pad(cx: &mut Ctx, line: &str, per_input: usize) -> String {
    let toks = split_tokens(line);
    let Some(pi) = toks.iter().position(|t| t.to_ascii_lowercase().starts_with("poly(")) else { return line.to_string() };
    let ninp: usize = toks[pi][5..].trim_end_matches(')').trim().parse().unwrap_or(0);
    if ninp == 0 {
        return line.to_string();
    }
    let start = pi + 1 + ninp * per_input;
    // node pairs written as `(a,b)` would shift the count: leave those alone
    if start > toks.len() || toks[pi + 1..start].iter().any(|t| t.contains(['(', ','])) {
        return line.to_string();
    }
    let coefs = toks[start..].iter().take_while(|t| !t.contains('=')).count();
    if coefs == 1 {
        cx.rule("POLY single coefficient->padded with 0");
        let mut t2 = toks.clone();
        t2.insert(start + 1, "0".into());
        return t2.join(" ");
    }
    line.to_string()
}

/// `H(s) = K / sqrt(s)` (EPCOS / TDK SIMID inductors, skin effect: `LAPLACE {V(3,B)*(1/Rxa)} =
/// {1/sqrt(s/(2*3.14159))}`, 222 entries): K when H(s)·sqrt(s) is the same constant at several s.
fn inv_sqrt_gain(h: &str, env: &HashMap<String, f64>) -> Option<f64> {
    let mut k0: Option<f64> = None;
    for s in [0.5, 7.0, 1e3, 3e5] {
        let mut e = env.clone();
        e.insert("s".into(), s);
        let v = eval_const(h, &e).ok()? * f64::sqrt(s);
        if !v.is_finite() || v == 0.0 {
            return None;
        }
        match k0 {
            None => k0 = Some(v),
            Some(k) if ((v - k) / k).abs() < 1e-9 => {}
            _ => return None,
        }
    }
    k0
}

/// Realise `K / sqrt(s)` driven by `input`: 1/sqrt(s) = (1/π)∫ x^-½/(s+x) dx, sampled at two poles per decade
/// from 2π·1 nHz to 2π·100 PHz (trapezoid rule in ln x), each pole a first-order B-source/capacitor state
/// scaled to the input's magnitude. Within 0.04 % in magnitude from 0.1 Hz to 1 THz (DC: a finite but very
/// large gain where the exact one is infinite). An approximation, so marked as such.
#[allow(clippy::too_many_arguments)]
fn inv_sqrt_s(cx: &mut Ctx, k: usize, name: &str, np: &str, nm: &str, is_g: bool, input: &str, gain: f64) {
    let inp = bexpr(cx, k, input);
    let h = std::f64::consts::LN_10 / 2.0;
    let (lo, hi) = ((2.0 * std::f64::consts::PI * 1e-9f64).ln(), (2.0 * std::f64::consts::PI * 1e17f64).ln());
    let pre = format!("{name}_sq");
    let mut terms = vec![];
    let mut u = lo;
    let mut i = 0;
    while u <= hi + 1e-9 {
        let p = u.exp();
        let c = h / std::f64::consts::PI * (u / 2.0).exp();
        // C dV/dt = u - V with C = 1/p: V = u·p/(s+p); the term c/(s+p)·u is (c/p)·V
        cx.emit(k, format!("B{pre}{i} 0 {pre}{i} I=({inp})-V({pre}{i})"));
        cx.emit(k, format!("C{pre}{i} {pre}{i} 0 {}", fmt_num(1.0 / p)));
        terms.push(format!("{}*V({pre}{i})", fmt_num(gain * c / p)));
        u += h;
        i += 1;
    }
    cx.rule("LAPLACE K/sqrt(s)->pole ladder (approximate)");
    cx.emit(k, format!("B{name} {np} {nm} {}={}", if is_g { "I" } else { "V" }, terms.join("+")));
}

/// Realise H(s) driven by `input` as a controllable-canonical state-space network of B-sources
/// and capacitors (frequency-scaled for conditioning). Exact at DC, in AC and transient.
#[allow(clippy::too_many_arguments)]
fn laplace(cx: &mut Ctx, k: usize, line: &str, name: &str, np: &str, nm: &str, is_g: bool, input: &str, h: &str) {
    // coefficients that use the open subcircuit's own parameters are evaluated per instance by ngspice: frozen at the
    // header's defaults, `XA1 IL ILS S_XFER PARAMS: c2_den=6.48e-14 c1_den=0.0` (TI LMR14203X) ran the default
    // c2_den=1.58e-13 c1_den=-2.58e-7, and `PARAMS: c1_den={c1_den}` (LMZ13608 and five more) ignored the value set from
    // the module's VIN and VOUT
    let own: std::collections::HashSet<String> = cx.scope.iter().filter(|n| !cx.globals.contains(*n) && n.as_str() != "pi").map(|n| n.to_ascii_lowercase()).collect();
    if !own.is_empty() {
        if let Ok(r) = crate::expr::eval_rational_sym(h, &cx.env, &own) {
            if r.num.0.iter().chain(r.den.0.iter()).any(|c| matches!(c, crate::expr::Sym::E(_))) && eval_rational(h, &cx.env, true).is_ok() {
                laplace_params(cx, k, line, name, np, nm, is_g, input, h, &r);
                return;
            }
        }
    }
    let r = match eval_rational(h, &cx.env, true) {
        Ok(r) => r,
        Err(_) if inv_sqrt_gain(h, &cx.env).is_some() => {
            inv_sqrt_s(cx, k, name, np, nm, is_g, input, inv_sqrt_gain(h, &cx.env).unwrap());
            return;
        }
        Err(e) => {
            cx.err(k, format!("{name}: LAPLACE transfer function `{}` is not a rational function of s ({e}). Approximate it (Padé) by hand.", super::parse::shorten(h, 80)), line);
            cx.emit(k, format!("* unsupported: {line}"));
            return;
        }
    };
    let (num, den) = (r.num.0.clone(), r.den.0.clone());
    let n = den.len() - 1;
    let m = num.len() - 1;
    if m > n {
        cx.err(k, format!("{name}: LAPLACE `{}` has a numerator of higher order ({m}) than the denominator ({n}). It is not realisable.", super::parse::shorten(h, 80)), line);
        cx.emit(k, format!("* unsupported: {line}"));
        return;
    }
    let inp = bexpr(cx, k, input);
    let out_kw = if is_g { "I" } else { "V" };
    cx.rule("LAPLACE->state-space");
    if n == 0 {
        let g = num[0] / den[0];
        cx.emit(k, format!("B{name} {np} {nm} {out_kw}={}*({inp})", fmt_num(g)));
        return;
    }
    // frequency scale w0 = |a0/an|^(1/n) (geometric mean of the pole magnitudes), 1 if degenerate
    let an = den[n];
    let mut w0 = if den[0] != 0.0 { (den[0] / an).abs().powf(1.0 / n as f64) } else { 1.0 };
    if !w0.is_finite() || w0 == 0.0 {
        w0 = 1.0;
    }
    // p = s / w0: coefficient of p^i = c_i * w0^i
    let a: Vec<f64> = (0..=n).map(|i| den[i] * w0.powi(i as i32) / (an * w0.powi(n as i32))).collect();
    let b: Vec<f64> = (0..=n).map(|i| num.get(i).copied().unwrap_or(0.0) * w0.powi(i as i32) / (an * w0.powi(n as i32))).collect();
    let pre = format!("{}_lx", name);
    let cap = fmt_num(1.0 / w0);
    for i in 1..n {
        cx.emit(k, format!("B{pre}{i} 0 {pre}{i} I=V({pre}{})", i + 1));
        cx.emit(k, format!("C{pre}{i} {pre}{i} 0 {cap}"));
        cx.emit(k, format!("R{pre}{i} {pre}{i} 0 1e15"));
    }
    let fb: Vec<String> = (0..n).filter(|&i| a[i] != 0.0).map(|i| format!("{}*V({pre}{})", fmt_num(a[i]), i + 1)).collect();
    let fb = if fb.is_empty() { "0".to_string() } else { fb.join("+") };
    cx.emit(k, format!("B{pre}{n} 0 {pre}{n} I=({inp})-({fb})"));
    cx.emit(k, format!("C{pre}{n} {pre}{n} 0 {cap}"));
    cx.emit(k, format!("R{pre}{n} {pre}{n} 0 1e15"));
    // y = sum (b_i - b_n a_i) x_{i+1} + b_n u
    let mut terms: Vec<String> = (0..n).filter_map(|i| {
        let c = b[i] - b[n] * a[i];
        if c == 0.0 { None } else { Some(format!("{}*V({pre}{})", fmt_num(c), i + 1)) }
    }).collect();
    if b[n] != 0.0 {
        terms.push(format!("{}*({inp})", fmt_num(b[n])));
    }
    let y = if terms.is_empty() { "0".to_string() } else { terms.join("+") };
    cx.emit(k, format!("B{name} {np} {nm} {out_kw}={y}"));
}

/// [`laplace`] for a transfer function whose coefficients use the subcircuit's own parameters: the same
/// controllable-canonical network, its normalised coefficients and frequency scale as `.param`s of the subcircuit, so
/// each instance gets its own H(s). The degrees are the ones the header's defaults give (checked numerically by the
/// caller), a coefficient that an instance makes 0 is fine except the leading one of the denominator.
#[allow(clippy::too_many_arguments)]
fn laplace_params(cx: &mut Ctx, k: usize, line: &str, name: &str, np: &str, nm: &str, is_g: bool, input: &str, h: &str, r: &crate::expr::SymRational) {
    use crate::expr::Sym;
    let (num, den) = (&r.num.0, &r.den.0);
    let n = den.len() - 1;
    let m = num.len() - 1;
    if m > n {
        cx.err(k, format!("{name}: LAPLACE `{}` has a numerator of higher order ({m}) than the denominator ({n}). It is not realisable.", super::parse::shorten(h, 80)), line);
        cx.emit(k, format!("* unsupported: {line}"));
        return;
    }
    let inp = bexpr(cx, k, input);
    let out_kw = if is_g { "I" } else { "V" };
    cx.rule("LAPLACE->state-space");
    cx.rule("LAPLACE of subckt parameters->per-instance coefficients");
    let pre = format!("{}_lx", name);
    let p = |s: &str| format!("{}{s}", pre.to_ascii_lowercase());
    // A leading denominator coefficient that is a parameter can be 0 in an instance (or in the header's defaults:
    // `PARAMS: c1=1m c2=0` for 1 / (1 + c1 s + c2 s^2)), where PSpice runs the lower-order H(s) and the division by it
    // gave inf / NaN (HP5). Then the network is normalised by the highest coefficient that is not 0 (`an`, of degree
    // `kd`), and the last state's capacitor is scaled by its own normalised coefficient: 0 when the leading one is 0,
    // so that node holds the lower-order denominator as a constraint (a descriptor form), 1 otherwise (the same network
    // as before, value for value).
    let lead_param = matches!(den[n], Sym::E(_));
    let an = if lead_param {
        let mut chain = String::new();
        let mut open = 0;
        for i in (0..=n).rev() {
            match &den[i] {
                Sym::N(x) if *x == 0.0 && i > 0 => continue,
                Sym::N(_) => {
                    chain.push_str(&den[i].expr());
                    break;
                }
                Sym::E(_) if i == 0 => chain.push_str(&den[i].expr()),
                Sym::E(_) => {
                    let e = den[i].expr();
                    chain.push_str(&format!("((abs({e})>0) ? ({e}) : "));
                    open += 1;
                }
            }
        }
        chain.push_str(&")".repeat(open));
        let mut deg = String::new();
        let mut open = 0;
        for i in (0..=n).rev() {
            match &den[i] {
                Sym::N(x) if *x == 0.0 && i > 0 => continue,
                Sym::E(_) if i > 0 => {
                    deg.push_str(&format!("((abs({})>0) ? {i} : ", den[i].expr()));
                    open += 1;
                }
                _ => {
                    deg.push_str(&i.to_string());
                    break;
                }
            }
        }
        deg.push_str(&")".repeat(open));
        cx.emit(k, format!(".param {}={{{chain}}}", p("an")));
        cx.emit(k, format!(".param {}={{{deg}}}", p("kd")));
        p("an")
    } else {
        den[n].expr()
    };
    if n == 0 {
        cx.emit(k, format!(".param {}={{({})/({an})}}", p("g"), num[0].expr()));
        cx.emit(k, format!("B{name} {np} {nm} {out_kw}={}*({inp})", p("g")));
        return;
    }
    // frequency scale w0 = |a0/an|^(1/n), 1 when a0 is 0 (as the numeric realisation)
    let a0 = den[0].expr();
    let w0 = if matches!(den[0], Sym::N(x) if x == 0.0) {
        "1".to_string()
    } else if lead_param {
        format!("(({kd}>0) ? ((abs({a0})>0) ? pow(abs(({a0})/({an})),1/{kd}) : 1) : 1)", kd = p("kd"))
    } else {
        format!("((abs({a0})>0) ? pow(abs(({a0})/({an})),{}) : 1)", 1.0 / n as f64)
    };
    cx.emit(k, format!(".param {}={{{w0}}}", p("w0")));
    let w = p("w0");
    // c_i w0^i / (a_n w0^n), as the numeric realisation (w0^(i - kd) / an with a parameter leading coefficient)
    let kd = p("kd");
    let norm = |c: &Sym, i: usize| if lead_param { format!("({})*pow({w},{i}-{kd})/({an})", c.expr()) } else { format!("({})*pow({w},{})/({an})", c.expr(), i as i32 - n as i32) };
    for i in 0..n {
        cx.emit(k, format!(".param {}={{{}}}", p(&format!("a{i}")), norm(&den[i], i)));
    }
    if lead_param {
        cx.emit(k, format!(".param {}={{{}}}", p(&format!("a{n}")), norm(&den[n], n)));
    }
    let zero = Sym::N(0.0);
    for i in 0..=n {
        let c = num.get(i).unwrap_or(&zero);
        cx.emit(k, format!(".param {}={{{}}}", p(&format!("b{i}")), if c == &zero { "0".to_string() } else { norm(c, i) }));
    }
    let cap = format!("{{1/{w}}}");
    for i in 1..n {
        cx.emit(k, format!("B{pre}{i} 0 {pre}{i} I=V({pre}{})", i + 1));
        cx.emit(k, format!("C{pre}{i} {pre}{i} 0 {cap}"));
        cx.emit(k, format!("R{pre}{i} {pre}{i} 0 1e15"));
    }
    let fb: Vec<String> = (0..n).map(|i| format!("{}*V({pre}{})", p(&format!("a{i}")), i + 1)).collect();
    cx.emit(k, format!("B{pre}{n} 0 {pre}{n} I=({inp})-({})", fb.join("+")));
    let cap_n = if lead_param { format!("{{{}/{w}}}", p(&format!("a{n}"))) } else { cap };
    cx.emit(k, format!("C{pre}{n} {pre}{n} 0 {cap_n}"));
    cx.emit(k, format!("R{pre}{n} {pre}{n} 0 1e15"));
    // y = sum (b_i - b_n a_i) x_{i+1} + b_n u
    let bn = p(&format!("b{n}"));
    let mut terms: Vec<String> = (0..n).map(|i| format!("({}-{bn}*{})*V({pre}{})", p(&format!("b{i}")), p(&format!("a{i}")), i + 1)).collect();
    terms.push(format!("{bn}*({inp})"));
    cx.emit(k, format!("B{name} {np} {nm} {out_kw}={}", terms.join("+")));
}

fn convert_b(cx: &mut Ctx, k: usize, line: &str) {
    let toks = tokens(line);
    if toks.len() < 4 {
        cx.emit(k, line.to_string());
        return;
    }
    let name = toks[0].clone();
    let (np, nm) = (toks[1].clone(), toks[2].clone());
    let mut kind = String::new();
    let mut ex = String::new();
    let mut extras = vec![];
    let mut lap = None;
    for t in &toks[3..] {
        let lower = t.to_ascii_lowercase();
        if let Some((key, v)) = t.split_once('=') {
            match key.to_ascii_lowercase().as_str() {
                "v" | "i" if kind.is_empty() => {
                    kind = key.to_ascii_uppercase();
                    ex = v.to_string();
                }
                "rpar" | "cpar" if spice_num(v) == Some(0.0) => {} // 0 = not there (LTspice)
                "rpar" | "cpar" => extras.push((key.to_ascii_lowercase(), v.to_string())),
                "laplace" => lap = Some(v.to_string()),
                "tripdv" | "tripdt" | "window" | "nfft" | "mtol" | "ic" | "noiseless" => {
                    cx.rule("LTspice B options removed");
                }
                _ => {
                    if kind.is_empty() {
                        ex.push_str(t);
                    } else {
                        ex.push(' ');
                        ex.push_str(t);
                    }
                }
            }
        } else if !kind.is_empty() && matches!(lower.as_str(), "nojacob" | "noiseless") {
            // flags of LTspice's solver, which ngspice reads as part of the expression (UCC27710)
            cx.rule("LTspice B options removed");
        } else {
            ex.push(' ');
            ex.push_str(t);
        }
    }
    if kind.is_empty() {
        cx.emit(k, line.to_string());
        return;
    }
    if let Some(h) = lap {
        laplace(cx, k, line, &name[1..].to_string(), &np, &nm, kind == "I", &ex, &h);
    } else {
        let e = bexpr(cx, k, &ex);
        cx.emit(k, format!("{name} {np} {nm} {kind}={e}"));
    }
    for (key, v) in extras {
        cx.rule("LTspice Rpar/Cpar->elements");
        let el = if key == "rpar" { 'R' } else { 'C' };
        cx.emit(k, format!("{el}{}_{} {np} {nm} {}", name, key, fix_value(&v)));
    }
}

/// SIMetrix / Micro-Cap instance parameters in one brace group (`X1 1 2 SIOV {T=1+TOL/100 C=400pF L=12nH}`, the
/// EPCOS SIOV varistors and Siemens inductors: about 650 catalog entries) -> ngspice `k=v` instance parameters,
/// expressions in braces.
fn convert_x(cx: &mut Ctx, k: usize, line: &str) {
    // `X_U2_U19 a b D_D1` where D_D1 is a diode `.model` and no subcircuit (TI TPS6217x / LM4360x exports: PSpice takes the
    // X card for the diode of that model, ngspice stops with "unknown subckt"): a diode element
    {
        let mut t = split_tokens(line);
        // a bare trailing `PARAMS:` (the TI generator writes it after every instance) carries nothing
        if t.len() == 5 && t[4].eq_ignore_ascii_case("params:") {
            t.pop();
        }
        if t.len() == 4 && !t.iter().any(|x| x.contains('=')) {
            let m = t[3].to_ascii_lowercase();
            let is_sub = cx.src.lines.iter().any(|l| first_lower(l) == ".subckt" && l.split_whitespace().nth(1).is_some_and(|n| n.eq_ignore_ascii_case(&m)));
            if !is_sub && cx.models.get(&m).is_some_and(|x| x.0.eq_ignore_ascii_case("d")) {
                cx.rule("X card naming a diode model->D element");
                cx.emit(k, format!("D{} {} {} {}", &t[0][1..], t[1], t[2], t[3]));
                return;
            }
        }
    }
    // `PARAMS: Av_feedback=550, R1_Value=3060` (cadlab x_LM78XX instances): PSpice takes commas between the
    // assignments, ngspice reads `550,` as an expression ("; sign expected")
    if line.contains(',') {
        // split_tokens separates at the commas outside braces / parens and keeps the ones inside
        let fixed = split_tokens(line).join(" ");
        if fixed.matches(',').count() < line.matches(',').count() {
            cx.rule("commas between instance params removed");
            return convert_x(cx, k, &fixed);
        }
    }
    // the group glued to the subcircuit name (`XS1a 24 12 13 8 PSW2{RON=1e-5 ROFF=0.1 VON=-2.48 VOFF=-0.48}`,
    // Harris / KiCad spice_complete power MOSFETs): split it off
    let toks: Vec<String> = split_tokens(line)
        .into_iter()
        .flat_map(|t| match t.find('{') {
            Some(i) if i > 0 && t.ends_with('}') && !t[..i].contains('=') && t[i..].contains('=') => vec![t[..i].to_string(), t[i..].to_string()],
            _ => vec![t],
        })
        .collect();
    let group = |t: &str| t.len() > 2 && t.starts_with('{') && t.ends_with('}') && split_tokens(&t[1..t.len() - 1]).iter().all(|kv| kv.split_once('=').map(|(a, _)| !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).unwrap_or(false));
    if !toks.iter().skip(2).any(|t| group(t)) {
        cx.emit(k, line.to_string());
        return;
    }
    let mut out: Vec<String> = vec![];
    for t in &toks {
        if out.len() >= 2 && group(t) {
            for kv in split_tokens(&t[1..t.len() - 1]) {
                let (a, b) = kv.split_once('=').unwrap();
                let b = if spice_num(b).is_some() || (b.starts_with('{') && b.ends_with('}')) { b.to_string() } else { format!("{{{b}}}") };
                out.push(format!("{a}={b}"));
            }
        } else {
            out.push(t.clone());
        }
    }
    cx.rule("{k=v} instance params->k=v");
    cx.emit(k, out.join(" "));
}

fn fix_value(v: &str) -> String {
    match spice_num(v) {
        Some(x) if v.chars().any(|c| c.is_ascii_digit()) => {
            // keep vendor text when it is already plain, rewrite RKM forms (4k7)
            let lower = v.to_ascii_lowercase();
            let rkm = lower.chars().skip_while(|c| c.is_ascii_digit()).skip(1).any(|c| c.is_ascii_digit()) && !lower.contains('.') && !lower.contains('e');
            if rkm {
                fmt_num(x)
            } else {
                v.to_string()
            }
        }
        _ => v.to_string(),
    }
}

/// How far from the temperature of its values (T_MEASURED, TNOM) a part with a PSpice card runs at 27 C, in kelvin, and whether
/// T_ABS holds it there at every circuit temperature. T_REL_GLOBAL is an offset to the circuit temperature.
pub(crate) fn card_temperature_offset(get: impl Fn(&str) -> Option<f64>) -> (f64, bool) {
    let from = get("tnom").or_else(|| get("t_measured")).unwrap_or(27.0);
    let own = get("t_abs");
    (own.unwrap_or(27.0 + get("t_rel_global").unwrap_or(0.0)) - from, own.is_some())
}

/// LTspice reads `tc=a b c d` as the polynomial 1 + a*dT + b*dT^2 + c*dT^3 + d*dT^4 of the temperature offset (measured with
/// LTspice 26: 1k with `tc=0 1m 1u 1p` at 127 C gives 12.01 times the resistance; Linear Technology's LT1389 / LT1634 references carry
/// `tc = 0 -.60u -2n 40p`). ngspice takes tc1 and tc2 only, so the later terms are dropped: they do not change the 27 C nominal
/// point (and are 2 to 4 mOhm per ohm at +-100 K in those models). Returns how many tokens the extra terms took.
fn skip_tc_terms(rest: &[String], cx: &mut Ctx) -> usize {
    let n = rest.iter().take_while(|t| !t.contains('=') && spice_num(t).is_some()).count();
    if n > 0 {
        cx.rule("TC terms after the second dropped (ngspice has tc1, tc2 only)");
    }
    n
}

fn convert_passive(cx: &mut Ctx, k: usize, line: &str) {
    let toks = tokens(line);
    if toks.len() < 3 {
        cx.emit(k, line.to_string());
        return;
    }
    let name = toks[0].clone();
    let first = name.chars().next().unwrap().to_ascii_lowercase();
    // a zero-volt source with both terminals on one node (a Micro-Cap current-probe leftover, `V_F 811 811 0` in the National LMC7215 / LMC7225): ngspice stops on
    // "instance v.xdut.v_f is a shorted VSRC". Nothing reads its current, so it is dropped.
    if first == 'v' && toks.len() >= 3 && toks[1].eq_ignore_ascii_case(&toks[2]) && !current_is_read(cx, &name) {
        let val: Vec<&String> = toks[3..].iter().filter(|t| !t.eq_ignore_ascii_case("dc")).collect();
        if val.is_empty() || (val.len() == 1 && spice_num(val[0]) == Some(0.0)) {
            cx.rule("zero-volt source across one node removed");
            cx.emit(k, format!("* {line}"));
            return;
        }
    }
    // RKM numbers in a source's arguments (`I1 Ri COM PULSE(1m1 0 0 1n 1n 1k 2k)`, the Bordodynov UC384x models: "Misplaced operator"):
    // 1m1 is 1.1m in LTspice, PSpice and HSPICE read 1m
    if matches!(first, 'v' | 'i') && toks.len() > 3 && !matches!(cx.dialect, "pspice" | "hspice") {
        let mut t2 = toks.clone();
        let mut any = false;
        for t in t2.iter_mut().skip(3) {
            let b = t.as_bytes();
            let st = t.rfind(['(', ',']).map(|i| i + 1).unwrap_or(0);
            let en = t.trim_end_matches([')', ',']).len();
            if st < en && b[st].is_ascii_digit() {
                if let Some((int, sc, frac)) = rkm_token(&t[st..en]) {
                    *t = format!("{}{int}.{frac}{sc}{}", &t[..st], &t[en..]);
                    any = true;
                }
            }
        }
        if any {
            cx.rule("RKM number in a source (1m1)->1.1m");
            return convert_passive(cx, k, &t2.join(" "));
        }
    }
    // an LTspice behavioural resistor, unbraced: `R23 ATNfilt 3 R=1k*V(RATN,3)` (AD8336, MAX41400): "mal formed resistor instance"
    if first == 'r' && toks.len() == 4 && toks[3].len() > 2 && toks[3][..2].eq_ignore_ascii_case("r=") && !toks[3][2..].starts_with(['{', '\'']) && has_v_or_i(&toks[3][2..]) {
        let ex = bexpr(cx, k, &toks[3][2..]);
        cx.rule("LTspice R=expr of node voltages->B-source");
        cx.renames.push((name.clone(), format!("B{name}")));
        cx.emit(k, format!("B{name} {a} {b} I=V({a},{b})/({ex})", a = toks[1], b = toks[2]));
        return;
    }
    // another element reads the resistor's current (`B7 vcc com I=... i(r3) ...`, Micro-Cap CS517x): ngspice can probe the current of a
    // voltage source only, so a zero-volt source in series carries it and the reads follow it
    if first == 'r' && toks.len() > 3 && toks[1] != format!("{name}_m") && current_is_read(cx, &name) {
        cx.emit(k, format!("V{name}_i {} {name}_m 0", toks[1]));
        cx.renames.push((name.clone(), format!("V{name}_i")));
        cx.rule("I(R) read->zero-volt source in series");
        let mut t2 = toks.clone();
        t2[1] = format!("{name}_m");
        return convert_passive(cx, k, &t2.join(" "));
    }
    // LTspice value written as a bare parenthesised expression (`rg gatein gate (.6*1077/aWg)`, EPC GaN FETs):
    // ngspice needs braces
    if matches!(first, 'r' | 'c' | 'l') && toks.len() > 3 && toks[3].starts_with('(') && toks[3].ends_with(')') && !toks[3].contains('{') && spice_num(&toks[3]).is_none() {
        let mut t2 = toks.clone();
        t2[3] = format!("{{{}}}", &toks[3]);
        cx.rule("(expr) value->{(expr)}");
        return convert_passive(cx, k, &t2.join(" "));
    }
    // arithmetic without braces as the value (`V_U7_V3 n 0 1.2*1.006`, `R_REN2GND in 0 1/gmin`, TI LM2648x / TPS6124x / LM2511x
    // exports): PSpice evaluates it, ngspice stops with "unknown parameter (*)"
    if matches!(first, 'r' | 'c' | 'l' | 'v' | 'i')
        && toks.len() > 3
        && toks[3].starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && toks[3].contains(['*', '/'])
        && toks[3].chars().all(|c| c.is_ascii_alphanumeric() || "._*/+-()".contains(c))
        && spice_num(&toks[3]).is_none()
    {
        let mut t2 = toks.clone();
        // the option / constant names (`1/gmin`) are values here, as in a braced value
        let consts: Vec<(&str, &str)> = PHYS_CONSTS.iter().copied().filter(|(n, _)| !cx.env.contains_key(*n)).collect();
        t2[3] = format!("{{{}}}", replace_ident(&toks[3], &consts));
        cx.rule("bare arithmetic value->{expr}");
        return convert_passive(cx, k, &t2.join(" "));
    }
    let (a, b) = (toks[1].clone(), toks[2].clone());
    // a start-up step written as a bare two-level pulse (`V2 7 0 PULSE 0 2`, ON Semi NCP511 / NCP551: the enable logic waits
    // for V(7) > 1): its DC value is the first level, so every operating point and DC sweep keeps the regulator off. The DC
    // value becomes the second level (the settled state); a transient still starts from the pulse's first level.
    if first == 'v' && toks.len() >= 4 && !toks[3..].iter().any(|t| t.eq_ignore_ascii_case("dc") || t.to_ascii_lowercase().starts_with("dc=")) {
        let rest = toks[3..].join(" ");
        let lr = rest.to_ascii_lowercase();
        if let Some(args) = lr.strip_prefix("pulse") {
            let vals: Vec<&str> = args.trim().trim_start_matches('(').trim_end_matches(')').split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).collect();
            if vals.len() == 2 && vals.iter().all(|v| spice_num(v).is_some()) {
                cx.rule("bare two-level PULSE start-up->DC at the second level");
                cx.emit(k, format!("{name} {a} {b} DC {} PULSE({} {})", vals[1], vals[0], vals[1]));
                return;
            }
        }
    }
    // LTspice current source given as a table of the voltage across it (`ICC VP VN tbl(0 0 2 180u 100v 185u)`,
    // LTspice's LM324 / LM393 supply-current models: "unknown parameter (tbl)")
    if first == 'i' {
        let rest_s = toks[3..].join(" ");
        let rest = rest_s.trim();
        let lr = rest.to_ascii_lowercase();
        if let Some(body) = ["tbl=", "tbl", "table=", "table"].iter().find_map(|p| lr.strip_prefix(p).map(|_| rest[p.len()..].trim())) {
            let pts = table_points(body.trim_start_matches('='));
            if pts.len() >= 2 && pts.len() % 2 == 0 {
                let pts: Vec<String> = pts.iter().map(|p| if spice_num(p).is_some() { p.clone() } else { bexpr(cx, k, p) }).collect();
                cx.rule("LTspice I tbl=(V,I)->B-source");
                cx.renames.push((name.clone(), format!("B{name}")));
                cx.emit(k, format!("B{name} {a} {b} I={}", crate::expr::table_expr(&format!("V({a},{b})"), &pts)));
                return;
            }
        }
    }
    // V / I source whose value uses the temperature (`TEMP` became `temper` in `lexical`): ngspice evaluates
    // source values once and does not know `temper` there ("Undefined parameter [temper]"); a B-source keeps the
    // temperature dependence. Other source forms fall back to the nominal 27 °C.
    if (first == 'v' || first == 'i') && toks[3..].iter().any(|t| t.contains('{') && has_ident(t, "temper")) {
        let val = match &toks[3..] {
            [v] => Some(v.clone()),
            [dc, v] if dc.eq_ignore_ascii_case("dc") => Some(v.clone()),
            _ => None,
        };
        if let Some(v) = val.filter(|v| v.starts_with('{') && v.ends_with('}')) {
            let e = bexpr(cx, k, &v);
            cx.rule("V/I {TEMP}->B-source");
            cx.renames.push((name.clone(), format!("B{name}")));
            // I sources: current flows from n+ through the source to n-, as in a B-source
            cx.emit(k, format!("B{name} {a} {b} {}={e}", if first == 'v' { "V" } else { "I" }));
            return;
        }
        let l2 = replace_ident(line, &[("temper", "27")]);
        cx.rule("temper/pi in parameter expressions->constants");
        return convert_passive(cx, k, &l2);
    }
    let mut rest: Vec<String> = vec![];
    let mut rser = None;
    let mut lser = None;
    let mut rpar = None;
    let mut cpar = None;
    let mut changed = false;
    let mut idx = 3;
    while idx < toks.len() {
        let t = &toks[idx];
        idx += 1;
        let lower = t.to_ascii_lowercase();
        if let Some((key, v)) = t.split_once('=') {
            let key = key.to_ascii_lowercase();
            // LTspice reads Rser=0 / Rpar=0 / Lser=0 / Cpar=0 as "not there" (Würth / TDK inductors carry
            // `rpar=0 rser=0`); emitting a 0 Ω parallel resistor shorted the inductor (singular matrix)
            if (first == 'c' && key == "q") || (first == 'l' && key == "flux") {
                changed = true;
            }
            if matches!(key.as_str(), "rser" | "lser" | "rpar" | "cpar") && spice_num(v) == Some(0.0) {
                changed = true;
                continue;
            }
            match key.as_str() {
                "rser" => {
                    rser = Some(v.to_string());
                    changed = true;
                    continue;
                }
                "lser" => {
                    lser = Some(v.to_string());
                    changed = true;
                    continue;
                }
                "rpar" => {
                    rpar = Some(v.to_string());
                    changed = true;
                    continue;
                }
                "cpar" => {
                    cpar = Some(v.to_string());
                    changed = true;
                    continue;
                }
                "mfg" | "pn" | "type" => {
                    changed = true;
                    cx.rule("LTspice instance metadata removed");
                    continue;
                }
                "ipk" | "rlshunt" | "vser" | "ilimit" | "tol" | "pwr" | "ppm" | "irms" | "vpk" | "rmsm" if first != 'v' && first != 'i' => {
                    changed = true;
                    cx.rule("LTspice instance metadata removed");
                    continue;
                }
                // ngspice R, C and L all take tc1 / tc2 (TI `C_C1 0 N1 75p TC=0,0`: "unknown parameter (tc)")
                "tc" if matches!(first, 'r' | 'c' | 'l') => {
                    rest.push(format!("tc1={v}"));
                    // TC=a,b: the tokenizer split b off at the comma
                    if idx < toks.len() && !toks[idx].contains('=') && spice_num(&toks[idx]).is_some() {
                        rest.push(format!("tc2={}", toks[idx]));
                        idx += 1;
                        idx += skip_tc_terms(&toks[idx..], cx);
                    }
                    cx.rule("TC=a,b->TC1/TC2");
                    changed = true;
                    continue;
                }
                _ => {}
            }
        }
        if lower == "noiseless" || lower.starts_with("noiseless=") {
            changed = true;
            continue;
        }
        // LTspice current source flag `I1 vcc gnd 30u load` (marks a load for the .loadbias dump; no effect on the
        // circuit): "unknown parameter (load)"
        if lower == "load" && first == 'i' {
            changed = true;
            cx.rule("LTspice I ... load flag removed");
            continue;
        }
        // `Rd 20 4 6m T=0.0056` (Fairchild NDP MOSFETs, next to `Ra 4 2 22m TC=0.0056`): T is the temperature
        // coefficient there
        if first == 'r' && lower.starts_with("t=") && !toks.iter().any(|x| x.to_ascii_lowercase().starts_with("tc")) {
            rest.push(format!("tc1={}", &t[2..]));
            cx.rule("R T=->tc1");
            changed = true;
            continue;
        }
        // `R21 3 11 1 TC 504u 2.33u` (Microchip): TC as a keyword followed by the coefficients
        if lower == "tc" && matches!(first, 'r' | 'c' | 'l') && toks.get(idx).map(|n| spice_num(n).is_some()).unwrap_or(false) {
            rest.push(format!("tc1={}", toks[idx]));
            idx += 1;
            if let Some(n) = toks.get(idx).filter(|n| !n.contains('=') && spice_num(n).is_some()) {
                rest.push(format!("tc2={n}"));
                idx += 1;
                idx += skip_tc_terms(&toks[idx..], cx);
            }
            cx.rule("TC=a,b->TC1/TC2");
            changed = true;
            continue;
        }
        // `RG mid 0 inf` (Micro-Cap open circuit)
        if first == 'r' && rest.is_empty() && lower == "inf" {
            rest.push("1e30".into());
            cx.rule("R inf->1e30");
            changed = true;
            continue;
        }
        rest.push(t.clone());
    }
    // value before the model name (`RE 13 20 .78 RMODE`, `R1 4 3 .018 RTEMP` with `.model RTEMP R(tc1=...)`,
    // Micro-Cap / Siliconix): ngspice 47 takes only `R a b model value` ("unknown parameter (rmode)")
    if matches!(first, 'r' | 'c' | 'l') && rest.len() >= 2 && !rest[0].contains('=') && !rest[1].contains('=') {
        let is_pmodel = |t: &str| cx.models.get(&t.to_ascii_lowercase()).map(|(mt, _)| matches!(mt.as_str(), "RES" | "CAP" | "IND" | "R" | "C" | "L")).unwrap_or(false);
        if is_pmodel(&rest[1]) && !is_pmodel(&rest[0]) {
            rest.swap(0, 1);
            changed = true;
            cx.rule("R/C/L value model->model value");
        }
    }
    // PSpice RES/CAP/IND model on R/C/L: R1 a b RMOD 1k
    if matches!(first, 'r' | 'c' | 'l') && rest.len() >= 2 {
        if let Some((mt, ps)) = cx.models.get(&rest[0].to_ascii_lowercase()).cloned() {
            if matches!(mt.as_str(), "RES" | "CAP" | "IND") {
                let key = match mt.as_str() {
                    "RES" => "r",
                    "CAP" => "c",
                    _ => "l",
                };
                let mult = ps.iter().find(|p| p.key == key).and_then(|p| p.value.clone()).unwrap_or_else(|| "1".into());
                let val = rest[1].clone();
                let num = |k: &str| ps.iter().find(|p| p.key == k).and_then(|p| p.value.as_ref()).and_then(|v| spice_num(&strip_braces(v)));
                let (dt, fixed) = card_temperature_offset(num);
                let given = |k: &str| ps.iter().find(|p| p.key == k).and_then(|p| p.value.clone());
                let tcs: Vec<(&str, String)> = ["tc1", "tc2", "tce"].iter().filter(|k| **k != "tce" || first == 'r').filter_map(|k| given(k).map(|v| (*k, v))).collect();
                // the factor of the part's value at 27 C, and its coefficients around 27 C
                let mut factor = String::new();
                let mut coef: Vec<(&str, String)> = vec![];
                if dt != 0.0 || fixed {
                    let tc = |k: &str| tcs.iter().find(|t| t.0 == k).map(|t| spice_num(&strip_braces(&t.1)));
                    let (at, around) = match (tc("tc1").unwrap_or(Some(0.0)), tc("tc2").unwrap_or(Some(0.0)), tc("tce")) {
                        (_, _, Some(Some(e))) => (1.01f64.powf(e * dt), vec![("tce", e)]),
                        (Some(a), Some(b), None) => {
                            let at = 1.0 + a * dt + b * dt * dt;
                            (at, vec![("tc1", (a + 2.0 * b * dt) / at), ("tc2", b / at)])
                        }
                        // a coefficient that is a formula: its text, and the value at 27 C
                        _ => (f64::NAN, vec![]),
                    };
                    if at.is_finite() {
                        if at != 1.0 {
                            factor = format!("*({})", fmt_num(at));
                        }
                        coef = around.into_iter().filter(|(_, v)| *v != 0.0).map(|(k, v)| (k, fmt_num(v))).collect();
                    } else {
                        let t = |k: &str| tcs.iter().find(|t| t.0 == k).map_or("0".to_string(), |t| strip_braces(&t.1));
                        factor = match tcs.iter().any(|t| t.0 == "tce") {
                            true => format!("*exp({}*({})*({}))", fmt_num(1.01f64.ln()), t("tce"), fmt_num(dt)),
                            false => format!("*(1+({})*({d})+({})*({d})*({d}))", t("tc1"), t("tc2"), d = fmt_num(dt)),
                        };
                        coef = tcs.clone();
                    }
                    if fixed {
                        coef.clear();
                    }
                } else {
                    coef = tcs;
                }
                // ngspice's PSpice mode reads T_ABS and T_MEASURED, but drops the second beside the first
                let both = given("t_abs").is_some() && given("t_measured").is_some() && !factor.is_empty();
                if !matches!(cx.dialect, "ltspice" | "hspice") && (spice_num(&strip_braces(&mult)) != Some(1.0) || both) {
                    cx.rule(PASSIVE_MULT_RULE);
                }
                let value = format!("({})*({}){factor}", strip_braces(&val), strip_braces(&mult));
                // CAP's VC1, VC2 and IND's IL1, IL2: `C (1 + VC1 V + VC2 V^2)` is the slope of a charge, the inductance that of a flux
                let (k1, k2) = if first == 'c' { ("vc1", "vc2") } else { ("il1", "il2") };
                let bent: Vec<String> = [k1, k2].iter().map(|k| given(k).map_or("0".to_string(), |v| strip_braces(&v))).collect();
                let mut nr = if first != 'r' && bent.iter().any(|v| spice_num(v) != Some(0.0)) {
                    let t = |k: &str| coef.iter().find(|t| t.0 == k).map_or("0".to_string(), |t| strip_braces(&t.1));
                    let temp = if coef.is_empty() { String::new() } else { format!("*(1+({})*(temper-27)+({})*(temper-27)*(temper-27))", t("tc1"), t("tc2")) };
                    coef.clear();
                    vec![format!("{}={value}{temp}*(x+({})/2*x*x+({})/3*x*x*x)", if first == 'c' { "q" } else { "flux" }, bent[0], bent[1])]
                } else {
                    vec![format!("{{{value}}}")]
                };
                for (key, v) in &coef {
                    // ngspice rejects `tc1={Tc}` with a subcircuit parameter ("Undefined parameter [tc1]"; Diotec 2N7002A):
                    // a bare parameter name is accepted
                    let inner = strip_braces(v);
                    let bare = !inner.is_empty() && inner.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                    nr.push(format!("{key}={}", if bare { inner } else { v.clone() }));
                }
                nr.extend(rest[2..].iter().cloned());
                rest = nr;
                changed = true;
                cx.rule("RES/CAP/IND model folded");
            }
        }
    }
    // HSPICE positional temperature coefficients `R1 D 3 1.504e-02 6.679e-03 2.023e-05` (Vishay MOSFET models,
    // 199 catalog entries): ngspice wants tc1= / tc2=
    if first == 'r' && (2..=3).contains(&rest.len()) && spice_num(&rest[0]).is_some() && rest[1..].iter().all(|t| !t.contains('=') && spice_num(t).is_some()) {
        let mut nr = vec![rest[0].clone(), format!("tc1={}", rest[1])];
        if let Some(t2) = rest.get(2) {
            nr.push(format!("tc2={t2}"));
        }
        rest = nr;
        changed = true;
        cx.rule("positional TC->tc1/tc2");
    }
    if let Some(v) = rest.first().cloned() {
        let f = fix_value(&v);
        if f != v {
            rest[0] = f;
            changed = true;
            cx.rule("RKM value");
        }
    }
    if !changed {
        cx.emit(k, line.to_string());
        return;
    }
    cx.rule("LTspice Rser/Rpar/Cpar->elements");
    // LTspice charge / flux forms: `C1 a b Q=f(x)` (x = V(a,b); Würth / TDK MLCC models with DC bias,
    // ~550 entries) and `L1 a b flux=f(x)` (x = I(L1); Vishay IHLP and Coilcraft saturating inductors, ~600
    // entries): ngspice has neither ("Undefined parameter [x]", "no such parameter"). Exact B-source forms:
    // i = d/dt Q(V(a,b)), and v = d/dt flux(I) with a 0 V sense source for the current.
    let qf = rest.first().and_then(|t| t.split_once('=')).filter(|(k, _)| (first == 'c' && k.eq_ignore_ascii_case("q")) || (first == 'l' && k.eq_ignore_ascii_case("flux"))).map(|(_, v)| v.to_string());
    let charge_form = qf.map(|v0| {
        let mut e = v0;
        for t in rest.iter().skip(1).take_while(|t| !t.contains('=')) {
            e.push(' ');
            e.push_str(t);
        }
        e
    });
    let emit_main = |cx: &mut Ctx, top: &str, bottom: &str, rest: &[String]| {
        if let Some(e) = &charge_form {
            // B-source ddt() has no AC part in ngspice (measured: an RC with Q=1u*x showed no corner), so the
            // derivative is taken by a 1 F capacitor / 1 H inductor on an auxiliary node, which is exact in DC,
            // AC and transient
            if first == 'c' {
                let ex = bexpr(cx, k, &replace_ident(e, &[("x", &format!("V({top},{bottom})"))]));
                cx.emit(k, format!("B{name}_q {name}_q 0 V={ex}"));
                cx.emit(k, format!("V{name}_s {name}_q {name}_c 0"));
                cx.emit(k, format!("C{name}_1 {name}_c 0 1"));
                cx.emit(k, format!("F{name} {top} {bottom} V{name}_s 1"));
                // (`I(C1)` elsewhere in the subcircuit is the current of the sense source)
                cx.renames.push((name.clone(), format!("V{name}_s")));
                cx.rule("LTspice C Q=f(x)->charge network");
            } else {
                let ex = bexpr(cx, k, &replace_ident(e, &[("x", &format!("I(V{name}_i)"))]));
                cx.emit(k, format!("V{name}_i {top} {name}_m 0"));
                cx.emit(k, format!("B{name}_f 0 {name}_l I={ex}"));
                cx.emit(k, format!("L{name}_1 {name}_l 0 1"));
                cx.emit(k, format!("E{name} {name}_m {bottom} {name}_l 0 1"));
                cx.renames.push((name.clone(), format!("V{name}_i")));
                cx.rule("LTspice L flux=f(x)->flux network");
            }
        } else {
            cx.emit(k, format!("{name} {top} {bottom} {}", rest.join(" ")));
        }
    };
    // series chain: a -> element -> [Lser] -> [Rser] -> b
    let mut top = a.clone();
    let mut bottom = b.clone();
    if rser.is_some() || lser.is_some() {
        bottom = format!("{name}_s1");
    }
    if first == 'v' || first == 'i' {
        // series R on the + side for sources
        if let Some(r) = &rser {
            let mid = format!("{name}_s1");
            cx.emit(k, format!("{name} {mid} {b} {}", rest.join(" ")));
            cx.emit(k, format!("R{name}_ser {a} {mid} {}", fix_value(r)));
        } else {
            cx.emit(k, format!("{name} {a} {b} {}", rest.join(" ")));
        }
        if let Some(c) = &cpar {
            cx.emit(k, format!("C{name}_par {a} {b} {}", fix_value(c)));
        }
        return;
    }
    emit_main(cx, &top, &bottom, &rest);
    if let Some(l) = &lser {
        let next = if rser.is_some() { format!("{name}_s2") } else { b.clone() };
        cx.emit(k, format!("L{name}_ser {bottom} {next} {}", fix_value(l)));
        top = next;
    } else {
        top = bottom.clone();
    }
    if let Some(r) = &rser {
        cx.emit(k, format!("R{name}_ser {top} {b} {}", fix_value(r)));
    }
    if let Some(r) = &rpar {
        cx.emit(k, format!("R{name}_par {a} {b} {}", fix_value(r)));
    }
    if let Some(c) = &cpar {
        cx.emit(k, format!("C{name}_par {a} {b} {}", fix_value(c)));
    }
}

/// LTspice OTA A-device (`A in1- in1+ in2+ in2- nc rail iout gnd OTA G= Iout= Isrc= Isink= asym linear Ref= Ioffset= PowerUp=
/// Vhigh= Vlow= Rclamp= Epsilon= Rout= Cout= ...`). The equations are the ones LTwiki's "Undocumented LTspice" page gives for
/// the OTA (the LTspice help lists the same parameters and defaults: Iout 10 uA, Isink -Iout, Vhigh 2 V, Vlow 0 V, Rclamp 1 Ohm,
/// Epsilon 0 V, Rout infinite), and they agree with the single-device runs of LTspice 26 made on 1 and 6 November 2026 (sign,
/// multiplier, default clamp, asym limits):
/// - `Vdiff = (Ref - V(1,2)) * V(3,4)` (the second pair only when its two nodes differ, else the factor is 1), `Iraw = G * Vdiff`;
/// - Isrc (or Isource, default Iout) is the sourcing limit, Isink (a negative number, default -Iout) the sinking limit;
/// - no flag: `Io = Isat * tanh(Iraw / Isat) + Idc` with `Isat = (Isink - Isrc) / 2`, `Idc = (Isink + Isrc) / 2`, so the current
///   stays between Isink and Isrc and is Idc (not 0) at zero input when the limits differ;
/// - `asym`: `Io = Vdiff > 0 ? Isrc * tanh(Iraw / Isrc) : Isink * tanh(Iraw / Isink)`;
/// - `linear`: `Io = Iraw` (no limit);
/// - then `+ Ioffset`, and everything times `buf(PowerUp)` (PowerUp below 0.5 turns the output current off);
/// - Io is the current INTO the output node (pin 7): a positive V(1,2) pulls the output down;
/// - the output is held to `Vlow..Vhigh` (measured against pin 8) through Rclamp: `(V - Vhigh) / Rclamp` leaves above Vhigh,
///   `(Vlow - V) / Rclamp` enters below Vlow. Epsilon (the range over which Rclamp is switched in gradually) has no documented
///   shape: the clamp stays the Epsilon = 0 one, and the note says so;
/// - Rout / Cout go to pin 8. Noise parameters (en, enk, in, ink, incm, incmk) and EAclk (steady-state detection) do not act on a
///   DC, AC or transient run and are dropped.
/// An OTA's `Rout={Ro}` / `Cout={Cout}` loses its braces on the way in: the element's value needs them back (AD8310, MCP601_AB: "unknown parameter (cout)").
fn ota_value(v: &str) -> String {
    if spice_num(v).is_some() { v.to_string() } else { format!("{{{v}}}") }
}

/// LTspice's `buf(x)` of an OTA PowerUp expression as an ngspice expression: 1 when x > 0.5, else 0. A leading `!` is LTspice's
/// boolean NOT (`!x` = 1 when x <= 0.5), which is not ngspice's `!` (true for any nonzero x), so it is written out.
fn ota_powerup(v: &str) -> String {
    let t = strip_braces(v.trim());
    match t.strip_prefix('!') {
        Some(x) => format!("(({}) > 0.5 ? 0 : 1)", x.trim()),
        None => format!("(({t}) > 0.5 ? 1 : 0)"),
    }
}

/// A constant OTA parameter as a number (a literal or a `.param` the subcircuit defines).
fn ota_num(cx: &Ctx, x: &str) -> Option<f64> {
    let x = x.trim();
    spice_num(x).or_else(|| eval_const(x, &cx.env).ok())
}

fn convert_ota(cx: &mut Ctx, k: usize, line: &str) {
    let t = tokens(line);
    let name = &t[0];
    let (p1, n1, p2, n2, out, gnd) = (&t[1], &t[2], &t[3], &t[4], &t[7], &t[8]);
    let mut g = 0.0f64;
    let mut iout: Option<String> = None;
    let mut vh: Option<String> = None;
    let mut vl: Option<String> = None;
    let mut rout: Option<String> = None;
    let mut cout: Option<String> = None;
    let mut linear = false;
    let mut asym = false;
    let (mut isrc, mut isink): (Option<String>, Option<String>) = (None, None);
    let mut reftxt: Option<String> = None;
    let mut rclamp: Option<String> = None;
    let mut ioffset: Option<String> = None;
    let mut powerup: Option<String> = None;
    let mut epsilon: Option<String> = None;
    let mut gtxt = "0".to_string();
    for tok in &t[10..] {
        let low = tok.to_ascii_lowercase();
        if low == "linear" {
            linear = true;
            continue;
        }
        if low == "asym" {
            asym = true;
            continue;
        }
        let Some((key, v)) = tok.split_once('=') else { continue };
        let v = strip_braces(v);
        match key.to_ascii_lowercase().as_str() {
            "g" => {
                gtxt = v.clone();
                g = ota_num(cx, &v).unwrap_or(1.0);
            }
            "iout" => iout = Some(v),
            // `Isrc` and `Isource` are one parameter (the UC3842 / UC3843 / LT3843 error amplifiers write Isrc)
            "isrc" | "isource" => isrc = Some(v),
            "isink" => isink = Some(v),
            // the differential input at which Iraw is zero (LT1117 `Ref=1.259`: the 1.25 V reference of the regulator;
            // LT1490 `ref=-30m`: an input offset)
            "ref" => reftxt = Some(v),
            "rclamp" => rclamp = Some(v),
            "ioffset" => ioffset = Some(v),
            "powerup" => powerup = Some(v),
            "epsilon" => epsilon = Some(v),
            "vhigh" => vh = Some(v),
            "vlow" => vl = Some(v),
            "rout" => rout = Some(v),
            "cout" => cout = Some(v),
            _ => {}
        }
    }
    cx.rule("LTspice OTA->B-source (approximate)");
    // the limits: Iout defaults to 10 uA, Isrc to Iout, Isink to -Iout
    let iout_t = iout.clone().unwrap_or_else(|| "10u".to_string());
    let src_t = isrc.clone().unwrap_or_else(|| iout_t.clone());
    let snk_t = isink.clone().unwrap_or_else(|| match ota_num(cx, &iout_t) {
        Some(v) => format!("{:e}", -v),
        None => format!("-({iout_t})"),
    });
    let (src_n, snk_n) = (ota_num(cx, &src_t), ota_num(cx, &snk_t));
    // Idc = (Isink + Isrc) / 2 is a current at zero input when the two limits differ (no flag only)
    let idc_flows = !linear && !asym && !matches!((src_n, snk_n), (Some(a), Some(b)) if a + b == 0.0);
    // an output tied to its own reference (the noise generators `A3 0 1 0 0 0 0 0 0 OTA in=2p`), or no input, no offset and
    // no Idc: only noise, nothing that acts on DC, AC or a transient
    let no_input = g == 0.0 || (p1 == n1 && reftxt.is_none());
    if out.eq_ignore_ascii_case(gnd) || (no_input && ioffset.is_none() && !idc_flows) {
        if let Some(r) = &rout {
            if !out.eq_ignore_ascii_case(gnd) {
                cx.emit(k, format!("R{name}_out {out} {gnd} {}", ota_value(r)));
            }
        }
        cx.emit(k, format!("* noise-only OTA dropped: {}", super::parse::shorten(line, 100)));
        return;
    }
    // Vdiff = (Ref - V(in1)) * V(in2)  (the second pair only when its nodes differ)
    let mut vd = match &reftxt {
        Some(r) => format!("(({r})-V({p1},{n1}))"),
        None => format!("(-V({p1},{n1}))"),
    };
    if p2 != n2 {
        vd = format!("({vd}*V({p2},{n2}))");
    }
    let iraw = format!("(({gtxt})*{vd})");
    let (src, snk) = (format!("({src_t})"), format!("({snk_t})"));
    let mut io = if linear {
        iraw.clone()
    } else if asym {
        format!("({vd} > 0 ? {src}*tanh({iraw}/{src}) : {snk}*tanh({iraw}/{snk}))")
    } else {
        // Isat = (Isink - Isrc) / 2, Idc = (Isink + Isrc) / 2, written as numbers when they are
        match (src_n, snk_n) {
            (Some(a), Some(b)) => {
                let (isat, idc) = ((b - a) / 2.0, (b + a) / 2.0);
                let core = if isat == 0.0 { "0".to_string() } else { format!("({isat:e})*tanh({iraw}/({isat:e}))") };
                if idc == 0.0 { format!("({core})") } else { format!("({core}+({idc:e}))") }
            }
            _ => {
                let isat = format!("(({snk}-{src})/2)");
                format!("({isat}*tanh({iraw}/{isat})+({snk}+{src})/2)")
            }
        }
    };
    if let Some(o) = &ioffset {
        io = format!("({io}+({o}))");
    }
    if let Some(pu) = &powerup {
        io = format!("({io}*{})", ota_powerup(pu));
    }
    // excess current leaves through Rclamp (1 Ohm by default); LTspice clamps to 0..2 V when Vlow / Vhigh are not given
    let gcl = match &rclamp {
        Some(r) => format!("(1/({r}))"),
        None => "1".to_string(),
    };
    let h = vh.clone().unwrap_or_else(|| "2".to_string());
    let l = vl.clone().unwrap_or_else(|| "0".to_string());
    let mut expr = format!("{io}-{gcl}*max(V({out},{gnd})-({h}),0)");
    expr = format!("{expr}+{gcl}*max(({l})-V({out},{gnd}),0)");
    cx.emit(k, format!("B{name} {gnd} {out} I={expr}"));
    if let Some(r) = &rout {
        cx.emit(k, format!("R{name}_out {out} {gnd} {}", ota_value(r)));
    }
    if let Some(c) = &cout {
        cx.emit(k, format!("C{name}_out {out} {gnd} {}", ota_value(c)));
    }
    let eps = epsilon.as_deref().map(|e| ota_num(cx, e).map(|x| x != 0.0).unwrap_or(true)).unwrap_or(false);
    if eps {
        cx.note(k, format!("{name}: LTspice OTA converted to a behavioural transconductor with LTspice's current limits and Rclamp clamp. Epsilon (a gradual clamp) has no documented shape, so the clamp is the sharp one: approximate near Vhigh and Vlow only."), line);
    } else {
        cx.note(k, format!("{name}: LTspice OTA converted to a behavioural transconductor (LTspice's tanh current limits, Vhigh / Vlow clamp through Rclamp). Noise sources are not converted."), line);
    }
}

/// LTspice SCHMITT and AND/OR/XOR/BUF/INV A-devices (pins in1..in5 (SCHMITT: inp inn nc nc nc), outn,
/// outp, common), best-effort: SCHMITT = ngspice hysteresis switch on V(inp,inn) (on at Vt+Vh,
/// off at Vt-Vh); gates = smooth logic on the inputs not tied to the common pin with threshold
/// Ref (default (Vhigh+Vlow)/2). Outputs Vlow..Vhigh (defaults 0 / 1 V) through Rout (1 Ω) with
/// an RC edge from Trise. Td, Tau and Vh of gates are not modelled.
fn convert_ltgate(cx: &mut Ctx, k: usize, line: &str) {
    let t = tokens(line);
    let name = t[0].clone();
    let ty = t[9].to_ascii_lowercase();
    let pins: Vec<String> = t[1..9].to_vec();
    let pv = |key: &str| -> Option<String> {
        t[10..].iter().find_map(|tok| tok.split_once('=').filter(|(a, _)| a.eq_ignore_ascii_case(key)).map(|(_, v)| strip_braces(v)))
    };
    let vhigh = pv("vhigh").unwrap_or_else(|| "1".into());
    let vlow = pv("vlow").unwrap_or_else(|| "0".into());
    let rout = pv("rout").unwrap_or_else(|| "1".into());
    let trise = pv("trise").or_else(|| pv("tfall"));
    let gnd = pins[7].clone();
    let (outn, outp) = (pins[5].clone(), pins[6].clone());
    let x = format!("{name}_lx");
    if ty == "schmitt" {
        let vt = pv("vt").unwrap_or_else(|| "0.5".into());
        let vh = pv("vh").unwrap_or_else(|| "0".into());
        cx.emit(k, format!("V{x}hi {x}hi {gnd} {{{vhigh}}}"));
        cx.emit(k, format!("V{x}lo {x}lo {gnd} {{{vlow}}}"));
        cx.emit(k, format!("R{x}pd {x}h {x}lo 1meg"));
        cx.emit(k, format!("S{x} {x}h {x}hi {} {} {x}sw", pins[0], pins[1]));
        cx.emit(k, format!(".model {x}sw SW(VT={{{vt}}} VH={{abs({vh})}} RON=1 ROFF=1e12)"));
    } else {
        let refv = pv("ref").unwrap_or_else(|| format!("(({vhigh})+({vlow}))/2"));
        let used: Vec<&String> = pins[..5].iter().filter(|p| **p != gnd).collect();
        if used.is_empty() {
            cx.emit(k, format!("* LTspice {ty} gate without inputs dropped: {line}"));
            return;
        }
        let st = |p: &str| format!("(0.5+0.5*tanh((V({p},{gnd})-({refv}))/1m))");
        let f = match ty.as_str() {
            "and" => used.iter().map(|p| st(p)).collect::<Vec<_>>().join("*"),
            "or" => format!("(1-{})", used.iter().map(|p| format!("(1-{})", st(p))).collect::<Vec<_>>().join("*")),
            "xor" => {
                // parity of soft bits: x XOR y = x + y - 2xy, folded
                let mut acc = st(used[0]);
                for p in &used[1..] {
                    let b = st(p);
                    acc = format!("(({acc})+({b})-2*({acc})*({b}))");
                }
                acc
            }
            "inv" => format!("(1-{})", st(used[0])),
            _ => st(used[0]),
        };
        cx.emit(k, format!("B{x} {x}h {gnd} V=({vlow})+(({vhigh})-({vlow}))*{f}"));
    }
    // outputs through Rout (+ RC edge)
    let cap = trise.map(|tr| format!("{{({tr})/2.2/({rout})}}"));
    for (o, inverted) in [(&outp, false), (&outn, true)] {
        if *o == gnd {
            continue;
        }
        // Rhigh / Rlow (LT1964 SHDN window: two SCHMITTs on one node, Rhigh=1 Rlow=1K): the output resistance depends on the state, so a
        // high output beats a low one on the same node (a single Rout made the node settle at 0.5)
        if pv("rhigh").is_some() || pv("rlow").is_some() {
            let rh = pv("rhigh").unwrap_or_else(|| rout.clone());
            let rl = pv("rlow").unwrap_or_else(|| rout.clone());
            let fh = format!("((V({x}h,{gnd})-({vlow}))/(({vhigh})-({vlow})))");
            let fh = if inverted { format!("(1-{fh})") } else { fh };
            cx.emit(k, format!("B{x}{} {gnd} {o} I={fh}*(({vhigh})-V({o},{gnd}))/({rh})+(1-{fh})*(({vlow})-V({o},{gnd}))/({rl})", if inverted { "on" } else { "op" }));
            if let Some(c) = &cap {
                cx.emit(k, format!("C{x}{} {o} {gnd} {c}", if inverted { "cn" } else { "cp" }));
            }
            continue;
        }
        let src = if inverted { format!("B{x}n {x}o_n {gnd} V=({vhigh})+({vlow})-V({x}h,{gnd})") } else { format!("E{x}p {x}o_p {gnd} {x}h {gnd} 1") };
        let node = if inverted { format!("{x}o_n") } else { format!("{x}o_p") };
        cx.emit(k, src);
        cx.emit(k, format!("R{x}{} {node} {o} {{{rout}}}", if inverted { "rn" } else { "rp" }));
        if let Some(c) = &cap {
            cx.emit(k, format!("C{x}{} {o} {gnd} {c}", if inverted { "cn" } else { "cp" }));
        }
    }
    cx.rule("LTspice SCHMITT/gate->switch/B-source (approximate)");
    cx.note(k, format!("{name}: LTspice {} A-device converted to a behavioural equivalent (thresholds, levels, Rout and Trise kept, Td/Tau not modelled). Approximate.", ty.to_ascii_uppercase()), line);
}

/// Whether any line of the source reads the current of element `name` as `I(name)`.
fn current_is_read(cx: &Ctx, name: &str) -> bool {
    let pat = format!("i({})", name.to_ascii_lowercase());
    cx.src.lines.iter().any(|l| {
        let l = l.to_ascii_lowercase();
        l.match_indices(&pat).any(|(p, _)| p == 0 || !l.as_bytes()[p - 1].is_ascii_alphanumeric())
    })
}

/// LTspice `SW` with a negative `Vh`: the resistance moves smoothly between `Ron` and `Roff` over `Vt - |Vh| .. Vt + |Vh|` (measured in
/// LTspice 26: `ln R = ln Roff + (ln Ron - ln Roff) * s(t)`, `s` the smoothstep `3t^2 - 2t^3`, `t = (Vc - Vt + |Vh|) / (2|Vh|)`; 10 Ohm /
/// 100 MOhm gives 31.6 kOhm at `Vt`). ngspice's switch reads the negative `Vh` as an inverted hysteresis band: it is closed for any control
/// above `Vt - |Vh|`, so the LTC3025 / LTC3026 gate-drive switches latched and the operating point never converged. `Ilimit` is
/// `I*tanh(V/(R*I))`; `Vser` (the LTC302x charge-pump switches) makes the switch a diode that conducts from n2 to n1 once V(n2,n1) exceeds
/// `Vser` (measured: n2 = n1 + Vser + I*R). `Level=2` has a wider, non-compact transition in LTspice, approximated by the same law.
/// Returns false (nothing written) when a parameter is not a number.
fn ltspice_smooth_switch(cx: &mut Ctx, k: usize, toks: &[String], ps: &[Param]) -> bool {
    // (a parameter expression counts: `Roff={RH}`, `Vt={-Vmin-100m}` on AD8041's shutdown switch used to fall back to the defaults here, 1e12 and 0, which took
    // the macro's gain-setting resistor away: 181 dB open-loop gain, datasheet about 94)
    let num = |key: &str| ps.iter().find(|p| p.key == key).and_then(|p| p.value.as_deref()).and_then(|v| spice_num(v).or_else(|| eval_const(v, &cx.env).ok()));
    let given = |key: &str| ps.iter().any(|p| p.key == key && p.value.is_some());
    let (Some(vh), Some(vt)) = (num("vh"), num("vt").or(Some(0.0))) else { return false };
    if vh >= 0.0 {
        return false;
    }
    if ["vt", "ron", "roff"].iter().any(|key| given(key) && num(key).is_none()) {
        return false;
    }
    let (ron, roff) = (num("ron").unwrap_or(1.0), num("roff").unwrap_or(1e12));
    let (il, vser) = (num("ilimit").filter(|v| *v > 0.0), num("vser"));
    if ron <= 0.0 || roff <= 0.0 || (given("ilimit") && il.is_none()) || (given("vser") && vser.is_none()) {
        return false;
    }
    let (a, b, cp, cn) = (&toks[1], &toks[2], &toks[3], &toks[4]);
    let vh = vh.abs();
    let t = format!("min(max((V({cp},{cn})-({})+{})/{},0),1)", fmt_num(vt), fmt_num(vh), fmt_num(2.0 * vh));
    let g = format!("exp(-({}+({})*({t}*{t}*(3-2*{t}))))", fmt_num(roff.ln()), fmt_num(ron.ln() - roff.ln()));
    // positive part of V(b,a) - Vser, smoothed over 1 mV so the diode has no kink at its knee
    let v = match vser {
        Some(vs) => {
            let d = format!("(V({b},{a})-({}))", fmt_num(vs));
            format!("(-0.5*({d}+sqrt({d}*{d}+1e-6)))")
        }
        None => format!("V({a},{b})"),
    };
    let name = &toks[0];
    // another element reads the switch current (`I(S1)`: the LTC3026 supply-current monitor): a zero-volt source in series carries it
    let a_node = if current_is_read(cx, name) {
        cx.emit(k, format!("V{name}_i {a} {name}_m 0"));
        cx.renames.push((name.clone(), format!("V{name}_i")));
        format!("{name}_m")
    } else {
        a.clone()
    };
    match il {
        Some(il) => cx.emit(k, format!("B{name} {a_node} {b} I={}*tanh({v}*{g}/{})", fmt_num(il), fmt_num(il))),
        None => cx.emit(k, format!("B{name} {a_node} {b} I={v}*{g}")),
    }
    cx.rule(match (il.is_some(), vser.is_some()) {
        (false, false) => "LTspice SW negative Vh->smooth B-source",
        (true, false) => "LTspice SW negative Vh->smooth B-source with ilimit",
        (false, true) => "LTspice SW negative Vh->smooth B-source with Vser",
        (true, true) => "LTspice SW negative Vh->smooth B-source with ilimit and Vser",
    });
    true
}

fn convert_switch(cx: &mut Ctx, k: usize, line: &str) {
    // PSpice node pairs `Sbg (100,101) (Input,Ground) Sbg1` (cadlab x_LM78XX): plain nodes, or the line was passed
    // through with its VSWITCH model already rewritten ("Unable to find definition of model sbg1")
    let plain;
    let line = if line.contains('(') && !line.contains('{') {
        plain = line.replace(['(', ')', ','], " ");
        plain.as_str()
    } else {
        line
    };
    let toks = tokens(line);
    let name = toks[0].clone();
    let is_w = name.to_ascii_lowercase().starts_with('w');
    let need = if is_w { 5 } else { 6 };
    if toks.len() < need - 1 {
        cx.emit(k, line.to_string());
        return;
    }
    // S n+ n- nc+ nc- model [on|off] ; W n+ n- vctl model
    let midx = if is_w { 4 } else { 5 };
    let Some(model) = toks.get(midx) else {
        cx.emit(k, line.to_string());
        return;
    };
    let (mt, ps) = cx.models.get(&model.to_ascii_lowercase()).cloned().unwrap_or_default();
    // ngspice 47's XSPICE aswitch does not hold r_on / r_off beyond the thresholds, it keeps interpolating
    // (measured, cntl_off=0.4 cntl_on=0.5 r_on=5: 1e-9 Ω at a control of 1 V, 3e32 Ω below the off
    // threshold), where PSpice's VSWITCH / ISWITCH hold RON / ROFF. The switch is a B-source with PSpice's law.
    let pv = |key: &str, d: f64| {
        let v = ps.iter().find(|p| p.key == key).and_then(|p| p.value.clone()).unwrap_or_else(|| fmt_num(d));
        // a number with a unit (`VON=0.5V`) is written plainly: a B-source expression reads "0.5V" as a number and a node.
        // `Von=0.5.0V` (a typo in the TI TPS5410 export): the number up to the second point, as PSpice reads it
        let v = match v.match_indices('.').nth(1) {
            Some((i, _)) if v[..i].bytes().all(|c| c.is_ascii_digit() || c == b'.') && v[i + 1..].bytes().next().is_some_and(|c| c.is_ascii_digit()) => v[..i].to_string(),
            _ => v,
        };
        match spice_num(&v) {
            Some(x) => fmt_num(x),
            None => format!("{{{}}}", strip_braces(&v)),
        }
    };
    let ctl = if mt == "VSWITCH" && !is_w {
        Some((format!("V({},{})", toks[3], toks[4]), pv("von", 1.0), pv("voff", 0.0)))
    } else if mt == "ISWITCH" && is_w {
        Some((format!("I({})", toks[3]), pv("ion", 1e-3), pv("ioff", 0.0)))
    } else {
        None
    };
    match ctl {
        Some((x, on, off)) => {
            // PSpice's own switch law (PSpice reference, VSWITCH / ISWITCH): with Lm = ln(sqrt(RON·ROFF)),
            // Lr = ln(RON/ROFF), Vm = (VON+VOFF)/2, Vd = VON-VOFF and u = (Vc-Vm)/Vd held to ±1/2,
            // R = exp(Lm + Lr·(1.5u - 2u³)): RON / ROFF beyond the thresholds and a continuous slope at them (a
            // log-linear aswitch with a clamped control stalled the transient of TI / ADI latch models)
            let (ron, roff) = (pv("ron", 1.0), pv("roff", 1e6));
            let u = format!("min(max((({x})-(({on})+({off}))/2)/(({on})-({off})), -0.5), 0.5)");
            // as a conductance, exp(-ln R / 2) squared: Simulate runs ngspice with ngbehavior=ltpsa, where a B source's
            // exp(x) is linear above x = 14 (measured, ngspice 47: exp(15) = 2.405e6 against e^15 = 3.269e6, exp(27.63) =
            // e^14 x 14.63 = 1.759e7), and R = exp(ln R) made a 1 Tohm ROFF 17.6 Mohm: a TI OPA2990 stage's output clamp
            // switches (RON 10 mohm, ROFF 1 Tohm) leaked 0.11 uA and moved its output by 1.7 mV from PSpice's 2.00035259 V.
            // As a conductance the argument is -ln R / 2, below 14 for any ROFF and for RON down to e^-28 ohm
            let l = format!("0.5*ln(({ron})*({roff})) + ln(({ron})/({roff}))*(1.5*{u} - 2*pow({u},3))");
            cx.emit(k, format!("B{name} {} {} I=V({},{})*exp(-0.5*({l}))*exp(-0.5*({l}))", toks[1], toks[2], toks[1], toks[2]));
            cx.rule(if is_w { "ISWITCH->B-source (PSpice switch law)" } else { "VSWITCH->B-source (PSpice switch law)" });
        }
        None if mt == "SW" && !is_w && toks.len() >= 6 && ltspice_smooth_switch(cx, k, &toks, &ps) => {}
        None => {
            // LTspice `SW(... ilimit=I)`: the switch current saturates at +-I (measured in LTspice 26: I*tanh(V/(R*I)); the LTC2066
            // supply switch `ilimit=5.883u` is its 6 uA quiescent current, without the limit it drew 1.8 mA at 1.8 V). ngspice's SW has
            // no ilimit: a 1 mOhm tanh limiter in series with the switch gives min(V/Ron, I)
            let il = if mt == "SW" && !is_w { ps.iter().find(|p| p.key == "ilimit").and_then(|p| p.value.clone()) } else { None };
            match il {
                Some(il) if toks.len() >= 6 => {
                    let il = if spice_num(&il).is_some() { il } else { format!("{{{}}}", strip_braces(&il)) };
                    let mid = format!("{}_il", toks[0]);
                    let mut t = toks.clone();
                    t[2] = mid.clone();
                    cx.emit(k, t.join(" "));
                    cx.emit(k, format!("B{}_il {mid} {} I=({il})*tanh(V({mid},{})/(1m*({il})))", toks[0], toks[2], toks[2]));
                    cx.rule("LTspice SW ilimit->series tanh limiter");
                }
                _ => cx.emit(k, line.to_string()),
            }
        }
    }
}

/// The curve of an ideal-diode card with a constant threshold below zero, as an expression of `v(2,3)` ([`LOW_THRESHOLD_RULE`]).
fn low_threshold_curve(cx: &Ctx, model: &str) -> Option<String> {
    let (_, params) = cx.models.get(&model.to_ascii_lowercase())?;
    let low = |key: &str| params.iter().any(|p| p.key == key && p.value.as_deref().and_then(spice_num).is_some_and(|v| v < 0.0));
    if !low("vfwd") && !low("vrev") {
        return None;
    }
    let mut keep: Vec<String> = params.iter().filter(|p| IDEAL_DIODE.contains(&p.key.as_str())).filter_map(|p| p.value.as_ref().map(|v| format!("{}={v}", p.key))).collect();
    ltspice_ilimit_diode(&mut keep);
    let card: Vec<Param> = keep.iter().filter_map(|s| s.split_once('=')).map(|(key, v)| Param { key: key.into(), value: Some(v.into()) }).collect();
    crate::equiv_multi::network::ideal_diode(&card, &cx.env)?.ok()
}

fn convert_diode(cx: &mut Ctx, k: usize, line: &str) {
    let toks = tokens(line);
    if toks.len() >= 4 {
        let model = &toks[3];
        let ideal = cx.models.get(&model.to_ascii_lowercase()).map(|(t, p)| t == "D" && p.iter().any(|x| IDEAL_DIODE.contains(&x.key.as_str()))).unwrap_or(false);
        if let Some(curve) = Some(()).filter(|_| ideal).and_then(|_| low_threshold_curve(cx, model)) {
            let (a, k2) = (toks[1].clone(), toks[2].clone());
            let mut from = a.clone();
            if current_is_read(cx, &toks[0]) {
                from = format!("{}_m", toks[0]);
                cx.emit(k, format!("V{}_i {a} {from} 0", toks[0]));
                cx.renames.push((toks[0].clone(), format!("V{}_i", toks[0])));
            }
            cx.rule(LOW_THRESHOLD_RULE);
            cx.emit(k, format!("B{} {from} {k2} I={}", toks[0], curve.replace("v(2,3)", &format!("V({from},{k2})"))));
            return;
        }
        if ideal {
            // `I(D1)` read elsewhere (LTC3026): a zero-volt source in series carries the current
            if current_is_read(cx, &toks[0]) {
                cx.emit(k, format!("V{}_i {} {}_m 0", toks[0], toks[1], toks[0]));
                cx.renames.push((toks[0].clone(), format!("V{}_i", toks[0])));
                cx.emit(k, format!("A{} %gd({}_m {}) {}", toks[0], toks[0], toks[2], model));
            } else {
                cx.emit(k, format!("A{} %gd({} {}) {}", toks[0], toks[1], toks[2], model));
            }
            return;
        }
        // LTspice's series count on the instance (`D19 X1 MID DSI N=.36 temp=27`, LTC6226: the voltage across one of n diodes in series is
        // V/n, "unknown parameter (n)" in ngspice): the same curve from a card of its own with N, RS, BV and VJ times n, CJO over n
        if let Some(at) = toks.iter().position(|t| t.len() > 2 && t.is_char_boundary(2) && t[..2].eq_ignore_ascii_case("n=")) {
            let found = cx.models.get(&model.to_ascii_lowercase()).filter(|(t, _)| t == "D").map(|(_, p)| p.clone());
            if let (Some(ps), Ok(n)) = (found, eval_const(&toks[at][2..], &cx.env)) {
                let card = format!("{model}_n{}", toks[0].to_ascii_lowercase());
                let mut items: Vec<String> = vec![];
                let mut has_n = false;
                for p in &ps {
                    let Some(v) = p.value.as_deref() else { continue };
                    let x = eval_const(v, &cx.env).ok();
                    has_n |= p.key == "n";
                    items.push(match (p.key.as_str(), x) {
                        ("n" | "rs" | "bv" | "vj", Some(x)) => format!("{}={}", p.key, fmt_num(x * n)),
                        ("cjo" | "cj0", Some(x)) => format!("{}={}", p.key, fmt_num(x / n)),
                        _ => format!("{}={v}", p.key),
                    });
                }
                if !has_n {
                    items.push(format!("n={}", fmt_num(n)));
                }
                cx.rule("LTspice diode series count n=->scaled model card");
                cx.emit(k, format!(".model {card} D({})", items.join(" ")));
                let inst: Vec<String> = toks.iter().enumerate().filter(|(i, _)| *i != at).map(|(i, t)| if i == 3 { card.clone() } else { t.clone() }).collect();
                cx.emit(k, inst.join(" "));
                return;
            }
        }
        // a positional area (`DBD S D DBD 1838480u`, `D60 60 0 DN1 1000`) is read as the model name by ngspice 47,
        // whose diode takes an optional thermal node (`D n+ n- [tj] model`): "could not find a valid modelname"
        // (tested: `D1 n 0 DN1 1000` fails, `area=1000` runs). Write it as area=
        if toks.len() == 5 && !toks[4].contains('=') && spice_num(&toks[4]).is_some() && (cx.models.contains_key(&toks[3].to_ascii_lowercase()) || toks[4].chars().last().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)) {
            cx.rule("positional diode area->area=");
            cx.emit(k, format!("{} {} {} {} area={}", toks[0], toks[1], toks[2], toks[3], fmt_num(spice_num(&toks[4]).unwrap())));
            return;
        }
        // the same with a trailing instance option (`D3 VIN SENSE _D4_MOD 0.065 IC=0`, TI hot-swap models)
        if toks.len() >= 6 && !toks[4].contains('=') && spice_num(&toks[4]).is_some() && toks[5..].iter().all(|t| t.contains('=') || t.eq_ignore_ascii_case("off")) {
            cx.rule("positional diode area->area=");
            cx.emit(k, format!("{} {} {} {} area={} {}", toks[0], toks[1], toks[2], toks[3], fmt_num(spice_num(&toks[4]).unwrap()), toks[5..].join(" ")));
            return;
        }
        // the same with an expression (`D_DESD AN CAT model22 {area}`, TI ESD cells: 277 entries)
        if toks.len() == 5 && toks[4].starts_with('{') && toks[4].ends_with('}') && cx.models.contains_key(&toks[3].to_ascii_lowercase()) {
            cx.rule("positional diode area->area=");
            cx.emit(k, format!("{} {} {} {} area={}", toks[0], toks[1], toks[2], toks[3], toks[4]));
            return;
        }
    }
    cx.emit(k, line.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::closure;

    use std::path::Path;

    fn conv(text: &str, root: &str) -> Converted {
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/t.lib"), text);
        let r = lib.find(root).unwrap();
        let d = closure(&lib, r);
        let dialect = lib.files[0].features.dialect();
        convert(&lib, &d, dialect)
    }

    #[test]
    fn pspice_abm() {
        let c = conv(
            ".subckt AMP 1 2 3 PARAMS: G=10\nE1 3 0 VALUE={IF(V(1,2)>0, G*V(1,2), 0)}\nG2 3 0 TABLE {V(1)} = (0,0) (1,1m)\nE3 4 0 LAPLACE {V(1)} = {G/(1+s/1k)}\nR1 4 0 1k\n.ends\n",
            "AMP",
        );
        let t = c.deck.text();
        assert!(t.contains("BE1 3 0 V=((V(1,2)>0) ? (G*V(1,2)) : (0))"), "{t}");
        // (ngcompat writes the PSpice TABLE as a clamped pwl() VALUE first, so the converter sees VALUE= here)
        assert!(t.contains("BG2 3 0 I=pwl(min(max(V(1),0),1),0,0,1,1m)"), "{t}");
        assert!(t.contains("CE3_lx1 E3_lx1 0"), "{t}");
        assert!(c.rules.contains_key("LAPLACE->state-space"));
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
    }

    #[test]
    fn pspice_state_edge_latch_becomes_track_and_hold() {
        // nvt4858hk.lib: the rise / fall start latches read their own previous value through STATE(1, ...)
        let c = conv(
            ".subckt CLAMP INPUT REF
RI INPUT TRANSITION 1
EENABLERISE RISESTART REF VALUE={IF(V(TRANSITION) > 0.3, IF(STATE(1, V(TRANSITION)) < 0.3,
+ TIME, STATE(1, V(RISESTART))), STATE(1,V(RISESTART)))}
EENABLEFALL FALLSTART REF VALUE={IF(V(TRANSITION) < 0.93, IF(STATE(1, V(TRANSITION)) > 0.93,
+ TIME, STATE(1, V(FALLSTART))), STATE(1,V(FALLSTART)))}
EDELTARISING DELTARISING REF VALUE={TIME - V(RISESTART)}
.ends
",
            "CLAMP",
        );
        let t = c.deck.text();
        assert!(!t.to_ascii_lowercase().contains("state("), "{t}");
        assert!(t.contains("BEENABLERISE REF RISESTART I="), "{t}");
        assert!(t.contains("CEENABLERISE_hold RISESTART REF 1p"), "{t}");
        assert!(t.contains("BEENABLEFALL REF FALLSTART I="), "{t}");
        // charges towards TIME while the input is not past the threshold, nothing otherwise
        assert!(t.contains("I=(((V(TRANSITION) > 0.3)) ? (0) : (((time)) - V(RISESTART)))"), "{t}");
        assert!(t.contains("I=(((V(TRANSITION) < 0.93)) ? (0) : (((time)) - V(FALLSTART)))"), "{t}");
        assert!(c.rules.contains_key("PSpice STATE() edge latch->track-and-hold capacitor"));
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
    }

    #[test]
    fn header_default_naming_undefined_geometry_globals_gets_the_pdk_geometry() {
        // gf180mcu sm141064.ngspice: `.subckt npolyf_u 1 2 3 r_length=l r_width=w` with `l` / `w` defined by no file of the closure
        let c = conv(".subckt NPOLYF 1 2 3 r_length=l r_width=w s=1
R1 1 2 {r_length/r_width*100}
.ends
", "NPOLYF");
        let t = c.deck.text();
        assert!(t.contains("r_length=0.28u") && t.contains("r_width=2u") && t.contains("s=1"), "{t}");
        // a global that exists is left alone
        let c = conv(".param l=5u w=7u
.subckt NPOLYF 1 2 3 r_length=l r_width=w
R1 1 2 {r_length/r_width*100}
.ends
", "NPOLYF");
        assert!(!c.deck.text().contains("0.28u"), "{}", c.deck.text());
    }

    #[test]
    fn chan_core_inductor_becomes_its_small_signal_inductance() {
        // Wurth WE-FLEX+: `Lp N001 N004 Hc={Hc} Bs={Bs} Br={Br} A={A} Lm={Lm} Lg={Lg} N={Trn*PL}`
        let c = conv(".subckt TR 1 2
.param A=71u Lm=70.4m Hc=14 Bs=0.51 Br=0.1 Lg=40u Trn=11
Lp 1 2 Hc={Hc} Bs={Bs} Br={Br} A={A} Lm={Lm} Lg={Lg} N={Trn*1}
R1 2 0 1k
.ends
", "TR");
        let t = c.deck.text();
        assert!(t.contains("Lp 1 2 {(Trn*1)**2*1.25663706212e-6*(A)/((Lg)+(Lm)*(Hc)*(Bs)*1.25663706212e-6/((Br)*((Bs)-(Br))))}"), "{t}");
        assert!(c.rules.contains_key("LTspice Chan core inductor->linear inductor (initial permeability)"));
        // N^2 mu0 A / (Lg + Lm / mu_r) with mu_r = Br (Bs - Br) / (Hc Bs mu0): about 195 uH
        let mu0 = 1.25663706212e-6_f64;
        let mur = 0.1 * (0.51 - 0.1) / (14.0 * 0.51 * mu0);
        let l = 121.0 * mu0 * 71e-6 / (40e-6 + 70.4e-3 / mur);
        assert!((l - 195e-6).abs() < 5e-6, "{l}");
    }

    #[test]
    fn sky130_rf_cell_is_scaled_once_and_between_bins_uses_the_nearest_bin() {
        // sky130_fd_pr__rf_nfet_01v8_aM02W1p65L0p15: an extracted cell calling the standard nfet with 1.65 / 0.15 um in the
        // PDK's micron convention; the standard device has bins at 1.26 and 1.68 um (nothing at 1.65)
        let text = ".subckt sky130_fd_pr__nfet_01v8 d g s b
.param l = 1 w = 1 nf = 1.0
msky130_fd_pr__nfet_01v8 d g s b sky130_fd_pr__nfet_01v8__model l = {l} w = {w} nf = {nf}
.model sky130_fd_pr__nfet_01v8__model.0 nmos
+ lmin = 1.45e-07 lmax = 1.55e-07 wmin = 1.255e-06 wmax = 1.265e-6
+ level = 54 version = 4.5
.model sky130_fd_pr__nfet_01v8__model.1 nmos
+ lmin = 1.45e-07 lmax = 1.55e-07 wmin = 1.675e-06 wmax = 1.685e-6
+ level = 54 version = 4.5
.ends
.subckt sky130_fd_pr__rf_nfet_01v8_aM02W1p65L0p15 DRAIN GATE SOURCE SUBSTRATE
X0 SOURCE GATE DRAIN SUBSTRATE sky130_fd_pr__nfet_01v8 w=1.65e+06u l=150000u
.ends
";
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/sky130_fd_pr/t.spice"), text);
        let r = lib.find("sky130_fd_pr__rf_nfet_01v8_aM02W1p65L0p15").unwrap();
        let d = closure(&lib, r);
        let c = convert(&lib, &d, "generic");
        let t = c.deck.text();
        assert!(!t.contains(".option scale"), "{t}");
        assert!(t.contains("l={((l)>1e-3)?((l)*1e-6):(l)}"), "{t}");
        let bin1 = t.lines().find(|l| l.contains("model.1")).unwrap();
        assert!(bin1.contains("wmin=1.47e-6") || bin1.contains("wmin = 1.47e-6"), "{bin1}");
        assert!(c.rules.contains_key("binned model: gaps between bins closed (nearest bin)"));
    }

    #[test]
    fn a_param_card_without_an_equals_sign_runs_converted_only() {
        let c = conv_as(".subckt P a b\n.PARAM  pWidth  0.6\nR1 a b {pWidth}\n.ends\n", "P", "pspice");
        assert!(c.deck.text().contains(".param pWidth=0.6") && c.required() == Some(crate::digital::PARAM_VALUE_RULE), "{:?}\n{}", c.rules, c.deck.text());
        let c = conv_as(".subckt P a b\nR1 a b {uvlo}\n.PARAM: psrr=1.7m uvlo=2.7\n.ends\n", "P", "pspice");
        assert!(c.deck.text().contains("uvlo=2.7") && c.required() == Some(PARAM_COLON_RULE), "{}", c.deck.text());
        assert_eq!(conv_as(".subckt P a b\n.PARAM pWidth=0.6\nR1 a b {pWidth}\n.ends\n", "P", "pspice").required(), None);
    }

    /// N1-Schottky: natively ngspice reads the bracketed substrate `[s]` as a node of its own, open.
    #[test]
    fn a_substrate_node_in_brackets_is_the_pin() {
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/n1.lib"), ".subckt N1 c b e s\nQ1 c b e [s] N1s 2\n.model N1s NPN(IS=1f CJS=0.5p)\n.ends\n");
        let d = closure(&lib, lib.find("N1").unwrap());
        let t = convert(&lib, &d, "pspice").deck.text().to_ascii_lowercase();
        assert!(t.contains("q1 c b e s n1s"), "{t}");
    }

    #[test]
    fn a_version_of_three_parts_is_not_an_expression() {
        // `{3.2.4}` was "Misplaced operator / Cannot compute substitute" in ngspice, so the card never ran
        let c = conv_as(".model nch nmos level = 8\n+ version =  3.2.4  mobmod = 1 tox = 6.5e-9 vth0 = {2*0.25}\n", "nch", "generic");
        let t = c.deck.text();
        assert!(t.contains("version=3.2.4") || t.contains("version = 3.2.4"), "{t}");
        assert!(t.contains("{2*0.25}"), "{t}");
    }

    fn conv_as(text: &str, root: &str, dialect: &str) -> Converted {
        let mut lib = Library::new();
        lib.load_text(Path::new("mem/t.lib"), text);
        let r = lib.find(root).unwrap();
        let d = closure(&lib, r);
        convert(&lib, &d, dialect)
    }

    /// SF1600: `RF b c RFOR 1` with R = 2 on the card is 2 Ohm. The text as written runs with 1 Ohm in ngspice.
    #[test]
    fn a_passive_cards_multiplier_goes_into_the_value_once() {
        let sub = |part: &str, card: &str| format!(".subckt P a b\n.param x=3\n{part}\n.model RM {card}\n.ends\n");
        let value = |part: &str, card: &str| {
            let c = conv_as(&sub(part, card), "P", "pspice");
            let l = c.deck.lines.iter().find(|l| l.starts_with("R1 ") || l.starts_with("C1 ") || l.starts_with("L1 ")).unwrap().clone();
            (l, c.required())
        };
        let req = Some(PASSIVE_MULT_RULE);
        assert_eq!(value("R1 a b RM 1", "RES(R=2 TC1=-14m TC2=100u)"), ("R1 a b {(1)*(2)} tc1=-14m tc2=100u".into(), req));
        assert_eq!(value("R1 a b {x*2} RM", "RES(R=2)"), ("R1 a b {(x*2)*(2)}".into(), req));
        assert_eq!(value("R1 a b RM 1", "RES(R={x})"), ("R1 a b {(1)*(x)}".into(), req));
        assert_eq!(value("C1 a b RM 1n", "CAP(C=3)"), ("C1 a b {(1n)*(3)}".into(), req));
        assert_eq!(value("L1 a b RM 1u", "IND(L=0.5)"), ("L1 a b {(1u)*(0.5)}".into(), req));
        // TC1, TC2 and TCE stay, on a capacitor and an inductor too
        assert_eq!(value("C1 a b RM 1n", "CAP(TC1=1m TC2=2u)"), ("C1 a b {(1n)*(1)} tc1=1m tc2=2u".into(), None));
        assert_eq!(value("L1 a b RM 1u", "IND(TC2=2u)"), ("L1 a b {(1u)*(1)} tc2=2u".into(), None));
        assert_eq!(value("R1 a b RM 1k", "RES(TCE=0.5)"), ("R1 a b {(1k)*(1)} tce=0.5".into(), None));
        // measured at 17 C: 1 % more at 27 C, and the coefficient refers to that. Held at 37 C: 1 % more at every temperature, which ngspice reads on the card as well
        assert_eq!(value("R1 a b RM 1k", "RES(TC1=1m T_MEASURED=17)"), ("R1 a b {(1k)*(1)*(1.01)} tc1=9.90099009901e-4".into(), None));
        assert_eq!(value("R1 a b RM 1k", "RES(TC1=1m T_ABS=37)"), ("R1 a b {(1k)*(1)*(1.01)}".into(), None));
        assert_eq!(value("R1 a b RM 1k", "RES(TC1={x} T_ABS=37)"), ("R1 a b {(1k)*(1)*(1+(x)*(10)+(0)*(10)*(10))}".into(), None));
        assert_eq!(value("R1 a b RM 1k", "RES(TC1=1m T_ABS=37 T_MEASURED=17)"), ("R1 a b {(1k)*(1)*(1.02)}".into(), req));
        // (a card without a coefficient does not care: TI's R_NOISELESS at -273.15 C)
        assert_eq!(value("R1 a b RM 1k", "RES(T_ABS=-273.15)"), ("R1 a b {(1k)*(1)}".into(), None));
        // a multiplier of 1, or none: the text runs as written
        assert_eq!(value("R1 a b RM 5", "RES(R=1 TC1=1m)").1, None);
        assert_eq!(value("R1 a b RM 5", "RES(TC1=1m)").1, None);
        // converted text has no card left, so a second pass changes nothing
        let once = conv_as(&sub("R1 a b RM 1", "RES(R=2)"), "P", "pspice").deck.text();
        let twice = conv_as(&once, "P", "pspice");
        assert!(twice.deck.text().contains("R1 a b {(1)*(2)}") && twice.required().is_none(), "{}", twice.deck.text());
    }

    /// The three passives in ngspice. As written it ignores the number of an R, C or L card beside a value and knows no CAP and IND
    /// card at all. Converted, the value has the multiplier, the temperature and the voltage and current coefficients of PSpice.
    #[test]
    fn a_passive_card_converted_follows_pspices_formula_in_ngspice() {
        bs_ngspice::require_ngspice!();
        let run = |sub: &str, mode: crate::ng::Mode, bias: f64, temp: f64| -> Result<Vec<f64>, String> {
            let d = format!("* passives\n{}\nX1 p1 p2 p3 P\nV1 p1 0 ac 1\nV2 p2 0 dc {bias} ac 1\nI3 0 p3 dc {bias} ac 1\n.temp {temp}\n.ac lin 1 1k 1k\n.end\n", sub.trim());
            let p = crate::ng::run(&d.lines().map(String::from).collect::<Vec<_>>(), mode, std::time::Duration::from_secs(20)).map_err(|e| e.message)?;
            Ok(["i(v1)", "i(v2)", "v(p3)"].iter().map(|k| p.cget(k).unwrap()[0]).map(|(re, im)| re.hypot(im)).collect())
        };
        let w = 2e3 * std::f64::consts::PI;
        // R, C and L from the two currents and the voltage
        let close = |got: &[f64], want: [f64; 3]| {
            let got = [1.0 / got[0], got[1] / w, got[2] / w];
            assert!(got.iter().zip(want).all(|(g, x)| (g / x - 1.0).abs() < 1e-5), "{got:?}, not {want:?}");
        };
        let sub = |r: &str, c: &str, l: &str| format!(".subckt P a b c\nR1 a 0 RM 1\nC1 b 0 CM 1u\nL1 c 0 LM 1m\n.model RM {r}\n.model CM {c}\n.model LM {l}\n.ends\n");
        for mode in [crate::ng::Mode::Native, crate::ng::Mode::Ltpsa] {
            close(&run(&sub("RES(R=2)", "C(C=2)", "L(L=2)"), mode, 0.0, 27.0).unwrap(), [1.0, 1e-6, 1e-3]);
            assert!(run(&sub("RES(R=2)", "CAP(C=2)", "IND(L=2)"), mode, 0.0, 27.0).is_err());
        }
        let conv = |r: &str, c: &str, l: &str, bias: f64, temp: f64| run(&conv_as(&sub(r, c, l), "P", "pspice").deck.text(), crate::ng::Mode::Native, bias, temp).unwrap();
        close(&conv("RES(R=2)", "CAP(C=2)", "IND(L=2)", 0.0, 27.0), [2.0, 2e-6, 2e-3]);
        close(&conv("RES(R=2 TC1=1m TC2=10u)", "CAP(C=2 TC1=1m TC2=10u)", "IND(L=2 TC1=1m TC2=10u)", 0.0, 127.0), [2.4, 2.4e-6, 2.4e-3]);
        // measured at 7 C, at 107 C: 100 K
        close(&conv("RES(TC1=1m TC2=10u T_MEASURED=7)", "CAP(TC1=1m TC2=10u T_MEASURED=7)", "IND(TC1=1m TC2=10u T_MEASURED=7)", 0.0, 107.0), [1.2, 1.2e-6, 1.2e-3]);
        // held at 127 C whatever the circuit has
        close(&conv("RES(TC1=1m T_ABS=127)", "CAP(TC1=1m T_ABS=127)", "IND(TC1=1m T_ABS=127)", 0.0, 57.0), [1.1, 1.1e-6, 1.1e-3]);
        // 2 V and 2 A: 1 + 0.1 * 2 + 0.05 * 4 = 1.4, and 10 % more with the temperature
        close(&conv("RES(R=2)", "CAP(C=2 VC1=0.1 VC2=0.05)", "IND(L=2 IL1=0.1 IL2=0.05)", 2.0, 27.0), [2.0, 2.8e-6, 2.8e-3]);
        close(&conv("RES(R=2 TCE=1)", "CAP(VC1=0.1 VC2=0.05 TC1=1m)", "IND(IL1=0.1 IL2=0.05 TC1=1m)", 2.0, 127.0), [2.0 * 1.01f64.powi(100), 1.54e-6, 1.54e-3]);
    }

    #[test]
    fn a_mosfet_cards_drain_source_shunt_becomes_a_resistor() {
        // NJU7009: every current of the bias chain starts through RDS, which ngspice's level 3 ignores ("unrecognized parameter (rds)")
        let sub = |card: &str, m: &str| format!(".subckt P D G S B\nM_1 D G S B MX L=6u W=2.5m{m}\n.model MX PMOS ({card})\n.ends\n");
        let t = |card: &str, m: &str| conv(&sub(card, m), "P");
        let c = t("LEVEL=3 VTO=0 KP=1E-6 RDS=5E9 RG=5", "");
        assert_eq!(c.required(), Some(MOS_SHUNT_RULE));
        assert!(c.deck.text().contains("Rds_M_1 D S 5E9"), "{}", c.deck.text());
        // two devices side by side have half of it
        let c = t("LEVEL=1 VTO=-1 RDS=1meg", " M=2");
        assert!(c.deck.text().contains("Rds_M_1 D S {(1meg)/(2)}"), "{}", c.deck.text());
        // no shunt on the card, none in the text; a BSIM card has no RDS
        for card in ["LEVEL=3 VTO=0 KP=1E-6", "LEVEL=3 VTO=0 RDS=0", "LEVEL=8 VTH0=1 RDS=1meg"] {
            let c = t(card, "");
            assert!(!c.rules.contains_key(MOS_SHUNT_RULE) && !c.deck.text().contains("Rds_"), "{card}: {}", c.deck.text());
        }
    }

    #[test]
    fn rkm_numbers_in_model_cards_follow_the_dialect() {
        // J2SK389BL (JFET2.lib): LTspice reads Lambda=1m2 as 1.2m, Is=6f32 as 6.32f, Cgs=71p2 as 71.2p; ngspice and PSpice read 1m / 6f / 71p
        let card = ".model J2SK389BL NJF (Vto=-2.5 Beta=6m Lambda=1m2 Rd=4.95 Rs=4.45 Is=6f32 Pb=1 Fc=.5 Cgs=71p2 Cgd=18p9)
";
        for d in ["ltspice", "generic"] {
            let c = conv_as(card, "J2SK389BL", d);
            let t = c.deck.text().to_ascii_lowercase();
            assert!(t.contains("lambda=1.2m") && t.contains("is=6.32f") && t.contains("cgs=71.2p") && t.contains("cgd=18.9p"), "{d}: {t}");
            assert!(t.contains("beta=6m") && t.contains("vto=-2.5"), "{d}: {t}");
            assert!(c.rules.contains_key(RKM_MODEL_RULE), "{d}");
            // the raw text runs in ngspice with other values: the accurate path takes the converted text
            assert_eq!(c.required(), Some(RKM_MODEL_RULE), "{d}");
        }
        for d in ["pspice", "hspice"] {
            let c = conv_as(card, "J2SK389BL", d);
            let t = c.deck.text().to_ascii_lowercase();
            assert!(t.contains("lambda=1m2") && t.contains("is=6f32"), "{d}: {t}");
            assert!(!c.rules.contains_key(RKM_MODEL_RULE) && c.required().is_none(), "{d}");
        }
        // `VTO=-5.00-5` (2N3993 / JN3994, not RKM): the converted card reads -5.00, as ngspice reads the vendor text
        let c = conv_as(".MODEL JN3993 PJF (VTO=-5.00-5 BETA=7M LAMBDA=12.4M RD=14)
", "JN3993", "generic");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("vto=-5.00 ") && !t.contains("vto={"), "{t}");
        // what the live view reads
        assert_eq!(model_number_text("ltspice", "1m2"), Some(("1.2m".into(), true)));
        assert_eq!(model_number_text("generic", "-5k5"), Some(("-5.5k".into(), true)));
        assert_eq!(model_number_text("pspice", "1m2"), Some(("1m".into(), false)));
        assert_eq!(model_number_text("hspice", "6f32"), Some(("6f".into(), false)));
        // plain numbers, expressions and scale words are not RKM
        for v in ["1m", "1.2m", "2e-3", "10meg", "5mil", "1e3", "{1m2}", "6.32f", "4k7x", "m2"] {
            assert_eq!(model_number_text("ltspice", v), None, "{v}");
        }
    }

    #[test]
    fn vdmos_tiny_ksubthres_is_raised() {
        // AO4614B_N from LTspice's standard.mos: ksubthres=.0001 overflows ngspice's exp() at Vgs > 2.75 V
        let card = ".model AO4614B_N VDMOS(Kp=19.4363 Rs=0.006 Rd=0.0105 Rg=4.6 Vto=2.68 mtriode=1.2 Ksubthres=.0001 Lambda=0.14 Cgdmax=349p Cgdmin=17p Cgs=473p tt=26n A=0.24 Is=7.78E-15 N=0.896 Rb=0.007406 m=0.963 Vj=4.79 Cjo=190.0pF mfg=AOS Vds=40 Ron=24m Qg=4.3n)
";
        let c = conv(card, "AO4614B_N");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("ksubthres=0.04"), "{t}");
        assert!(!t.contains("ksubthres=0.0001") && !t.contains("ksubthres=.0001"), "{t}");
        assert!(t.contains("vto=2.68") && t.contains("kp=19.4363"), "{t}");
        assert!(c.rules.contains_key("VDMOS ksubthres raised (ngspice exp() overflow)"));
        // ngspice cannot run the card as written: the accurate path takes the converted text from the start
        assert_eq!(c.required(), Some("VDMOS ksubthres raised (ngspice exp() overflow)"));
        // zero (AOS AON6407-style) is raised too; a usable value is left alone
        let t = conv(".model Z VDMOS(Vto=2 Kp=10 Ksubthres=0)
", "Z").deck.text().to_ascii_lowercase();
        assert!(t.contains("ksubthres=0.04"), "{t}");
        let c = conv(".model K VDMOS(pchan Vto=-2 Kp=10 ksubthres=0.1)
", "K");
        assert!(c.deck.text().to_ascii_lowercase().contains("ksubthres=0.1"), "{}", c.deck.text());
        assert!(!c.rules.contains_key("VDMOS ksubthres raised (ngspice exp() overflow)"));
        assert_eq!(c.required(), None);
        assert_eq!(vdmos_ksubthres(0.0001), VDMOS_KSUBTHRES_MIN);
        assert_eq!(vdmos_ksubthres(0.2), 0.2);
    }

    #[test]
    fn ltspice_vdmos_capacitances_default_to_zero() {
        // the LT op-amp macros: `.model N VDMOS(vto=-100m kp=70m)` has no capacitance in LTspice, ngspice's default is hundreds of pF
        let card = ".model N VDMOS(vto=-100m kp=70m)
";
        let t = conv_as(card, "N", "ltspice").deck.text().to_ascii_lowercase();
        assert!(t.contains("cgs=0") && t.contains("cgdmax=0") && t.contains("cgdmin=0") && t.contains("cjo=0"), "{t}");
        // a card that gives them keeps its own, and only the missing one is written
        let c = conv_as(".model N2 VDMOS(vto=2 kp=10 cgs=473p cgdmax=349p)
", "N2", "ltspice");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("cgs=473p") && t.contains("cgdmax=349p") && t.contains("cgdmin=0") && !t.contains("cgs=0"), "{t}");
        // other dialects keep ngspice's own defaults
        let t = conv_as(card, "N", "pspice").deck.text().to_ascii_lowercase();
        assert!(!t.contains("cgs=0"), "{t}");
    }

    #[test]
    fn exp_of_a_node_voltage_in_a_value_source_is_clamped() {
        // Panjit zener leakage term: exp(vc3*v(K,A)) overflowed and ngspice stopped on a false solution (5.7 MV from a current source)
        let c = conv_as(".subckt Z A K
.param vc2 = 6.9e-11 vc3 = 3.4
d1 A K zen
g1 K A value = {vc2*exp(vc3*v(K,A))*(1.0+4e-3*(temp-25)*exp(7e-3*(temp-25)))}
.model zen d
.ends
", "Z", "pspice");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("exp(min(vc3*v(k,a), 300))"), "{t}");
        // the temperature term has no node voltage: untouched
        assert!(t.contains("exp(7e-3*(temper-25))"), "{t}");
        assert!(c.rules.contains_key("exp() of a node voltage clamped (overflow)"));
        // the same term behind a .func (Panjit TVS `irexp(v)`): the argument that reads the function's parameter
        let c = conv_as(".subckt T A K
.param vc3 = 1e-14 vc4 = 0.35 tc2 = 0.03
d1 A A1 zen
g1 A1 A value = {irexp(v(A1,A))}
.func irexp(v) {vc3*exp(vc4*v)*exp(tc2*(temp-25))}
.model zen d
.ends
", "T", "pspice");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("exp(min(vc4*v, 300))") && !t.contains("min(tc2"), "{t}");
        // helper: nested parentheses, two terms, an argument already clamped, a name that only ends in exp
        assert_eq!(clamp_exp_args("exp((v(a)-v(b))/0.026)+exp(v(c))", &[]).0, "exp(min((v(a)-v(b))/0.026, 300))+exp(min(v(c), 300))");
        assert!(!clamp_exp_args("exp(min(v(a),20))", &[]).1);
        assert!(!clamp_exp_args("dexp(v(a))+exp(2*temper)", &[]).1);
        assert_eq!(func_params(".func irexp(v, w) {v*w}"), vec!["v", "w"]);
    }

    #[test]
    fn a_diode_leakage_source_with_exp_makes_the_converted_text_required() {
        let card = ".subckt Z A K
.param vc2 = 6.9e-11 vc3 = 3.4
d1 A K zen
g1 K A value = {vc2*exp(vc3*v(K,A))}
.model zen d
.ends
";
        assert_eq!(conv_as(card, "Z", "pspice").required(), Some(LEAK_OVERFLOW_RULE));
        // the .func form and the power-law form
        let f = ".subckt Z A K
.param vc3 = 1e-14 vc4 = 0.35
d1 A A1 zen
g1 A1 A value = {irexp(v(A1,A))}
.func irexp(v) {vc3*exp(vc4*v)}
.model zen d
.ends
";
        assert_eq!(conv_as(f, "Z", "pspice").required(), Some(LEAK_OVERFLOW_RULE));
        let p = ".subckt Z A K
.param vc2 = 1.2
d1 A K zen
g1 K A value = {irpwr(v(K,A))}
.func irpwr(v) {v**vc2}
.model zen d
.ends
";
        assert_eq!(conv_as(p, "Z", "pspice").required(), Some(LEAK_OVERFLOW_RULE));
        // an exp() of a node voltage in a source that is no diode's leakage (MOSFET and behavioural models): clamped, not required
        let b = ".subckt M A K
R1 A K 1k
g1 K A value = {1e-3*exp(v(K,A))}
.ends
";
        let c = conv_as(b, "M", "pspice");
        assert!(c.rules.contains_key("exp() of a node voltage clamped (overflow)") && c.required().is_none(), "{:?}", c.rules);
    }

    #[test]
    fn a_leakage_conductance_with_a_power_law_is_floored_at_zero() {
        // Panjit BZT52-C4V7 style: irpwr(v) holds v**vc2, NaN for a negative base; the source is across its own terminals
        let c = conv_as(".subckt Z A K
.param vc0 = 1e-12 vc1 = 3.7e-10 vc2 = 1.2
d1 A K zen
g1 K A value = {irpwr(v(K,A))}
.func irpwr(v) {(vc0+vc1*v**vc2)}
.model zen d
.ends
", "Z", "pspice");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("i=irpwr(max(v(k,a), 0))"), "{t}");
        assert!(c.rules.contains_key("leakage conductance control floored at 0 (power of a negative base)"));
        // a function without a power, a control that is not the source's own terminals: untouched
        let c = conv_as(".subckt Z A K
.param vc0 = 1e-12
d1 A K zen
g1 K A value = {lin(v(K,A))}
g2 K A value = {irpwr(v(A,K))}
.func lin(v) {vc0*v}
.func irpwr(v) {v**1.2}
.model zen d
.ends
", "Z", "pspice");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(!t.contains("max(v("), "{t}");
    }

    #[test]
    fn ltspice_constructs() {
        let c = conv(
            ".subckt LT a b\nC1 a b 1u Rser=10m Rpar=1meg\nB1 a b V=uplim(V(a),5,0.1) Rpar=1k\nR1 a b 4k7\nD1 a b DI\n.model DI D(Ron=1 Roff=1meg Vfwd=0.6)\n.ends\n",
            "LT",
        );
        let t = c.deck.text();
        assert!(t.contains("C1 a C1_s1 1u"), "{t}");
        assert!(t.contains("RC1_ser C1_s1 b 10m"), "{t}");
        assert!(t.contains("RC1_par a b 1meg"), "{t}");
        assert!(t.contains("RB1_rpar a b 1k"), "{t}");
        assert!(t.contains("R1 a b 4700"), "{t}");
        assert!(t.contains("AD1 %gd(a b) DI") && t.contains("sidiode(ron=1 roff=1meg vfwd=0.6)"), "{t}");
    }

    #[test]
    fn positional_tc_and_brace_instance_params() {
        // Vishay *_HS MOSFET models; EPCOS SIOV varistors (SIMetrix brace groups)
        let c = conv(".subckt M D G S\nR1 D 3 1.504e-02 6.679e-03 2.023e-05\nM1 3 G S S NM\n.model NM NMOS(VTO=2 KP=1)\n.ends\n", "M");
        let t = c.deck.text();
        assert!(t.contains("R1 D 3 1.504e-02 tc1=6.679e-03 tc2=2.023e-05"), "{t}");
        let c = conv(".subckt SIOV 1 2 {T=1 C=1p}\nR1 1 2 {1k*T}\nC1 1 2 {C}\n.ends\n.subckt S10K130 1 2 {TOL=0}\nX1 1 2 SIOV {T=1+TOL/100 C=400pF}\n.ends\n", "S10K130");
        let t = c.deck.text();
        assert!(t.contains("X1 1 2 SIOV T={1+TOL/100} C=400pF"), "{t}");
    }

    #[test]
    fn node_voltage_params_are_inlined() {
        // Ayumi tube models (microcap-12/Ayumi_Triode.lib)
        let c = conv(".SUBCKT T A G K\n.param GG {(V(G,K)+0.5)}\n.param EP {URAMP(V(A,K))}\n.param IK {(U(GG)*EP)}\n.param RX=1k\nBIAK A K I=URAMP(IK)+1e-10*V(A,K)\nR1 A K {RX}\n.ENDS\n", "T");
        let t = c.deck.text();
        assert!(!t.lines().any(|l| l.to_ascii_lowercase().starts_with(".param gg") || l.to_ascii_lowercase().starts_with(".param ik")), "{t}");
        assert!(t.contains("V(G,K)") && t.contains("V(A,K)"), "macros expanded into the B-source: {t}");
        assert!(t.to_ascii_lowercase().contains("rx=1k"), "plain params stay: {t}");
        assert!(c.rules.contains_key("node-voltage .param->inlined"));
    }

    #[test]
    fn a_node_named_vol_is_no_hspice_keyword() {
        let c = conv(".subckt Q A VOL VEE\nEVOL VOL VEE TABLE { V(A) } = (0,1) (1,2)\nR1 A 0 1k\n.ends\n", "Q");
        let t = c.deck.text();
        assert!(t.contains("pwl") && !t.contains("V=VEE"), "{t}");
        // the HSPICE form itself stays
        let c = conv(".subckt Q A B\nE1 B 0 VOL='2*V(A)'\nR1 A 0 1k\n.ends\n", "Q");
        assert!(c.deck.text().contains("BE1 B 0 V="), "{}", c.deck.text());
    }

    #[test]
    fn model_named_like_its_device_is_renamed() {
        // Vishay *_HS MOSFETs: `DBD S D DBD 1838480u` with `.MODEL DBD D(...)` in the same subcircuit
        let c = conv(".subckt Q D G S\nM1 D G S S NM\nDBD S D DBD 2\n.model NM NMOS(VTO=2 KP=1)\n.MODEL DBD D(IS=1e-12)\n.ends\n", "Q");
        let t = c.deck.text();
        // ngspice 47 reads a positional diode area as the model: area=
        assert!(t.contains("DBD S D dbd_mdl area=2") && t.to_ascii_lowercase().contains(".model dbd_mdl d"), "{t}");
        let c = conv(".subckt Q D S\nD1 S D DB 1838480u\n.model DB D(IS=1e-12)\n.ends\n", "Q");
        assert!(c.deck.text().contains("D1 S D DB area=1.83848"), "{}", c.deck.text());
    }

    #[test]
    fn positional_diode_area_with_an_instance_option() {
        // TI LM25061 / LM5069 hot-swap models: `D3 VIN SENSE _D4_MOD 0.065 IC=0`; ngspice reads the bare 0.065 as
        // the model ("could not find a valid modelname") and takes the area as area=
        let c = conv(".subckt Q A B\nD3 A B _D4_MOD 0.065 IC=0\n.model _D4_MOD D(N=1.054)\n.ends\n", "Q");
        let t = c.deck.text();
        assert!(t.to_ascii_lowercase().contains("d3 a b _d4_mod area=0.065 ic=0"), "{t}");
        // a thermal-node diode (`D n+ n- tj model`) keeps its shape: the model is the last token, not a number
        let c = conv(".subckt Q A B\nD1 A B 27 DN\n.model DN D(IS=1e-12)\n.ends\n", "Q");
        assert!(!c.deck.text().contains("area="), "{}", c.deck.text());
    }

    #[test]
    fn a_diode_grading_of_exactly_one_runs_in_ngspice() {
        // TI hot-swap models: `.MODEL _D1_MOD D TT=0.1nS VJ=0.6 M=1`; ngspice's diode junction law divides by
        // (1 - M) and the transient stops at t = 0 ("timestep too small ... trouble with d...")
        let c = conv(".subckt Q A B\nD1 A B DM 1\n.model DM D(TT=0.1nS VJ=0.6 M=1)\n.ends\n", "Q");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains(".model dm d(tt=0.1ns vj=0.6)"), "{t}");
        // a card with a junction capacitance keeps its curve, just under 1
        let c = conv(".subckt Q A B\nD1 A B DM 1\n.model DM D(CJO=4p M=1)\n.ends\n", "Q");
        assert!(c.deck.text().to_ascii_lowercase().contains("m=0.999"), "{}", c.deck.text());
        // a hyperabrupt junction (M above 1) has no such division by zero and keeps its capacitance curve
        let c = conv(".subckt Q A B\nD1 A B DM 1\n.model DM D(CJO=100p M=1.5)\n.ends\n", "Q");
        assert!(c.deck.text().to_ascii_lowercase().contains("m=1.5"), "{}", c.deck.text());
        // a normal card is untouched
        let c = conv(".subckt Q A B\nD1 A B DM 1\n.model DM D(TT=0.1nS M=0.5)\n.ends\n", "Q");
        assert!(c.deck.text().to_ascii_lowercase().contains("m=0.5"), "{}", c.deck.text());
    }

    #[test]
    fn negative_fractional_powers_are_guarded() {
        assert_eq!(guard_negative_powers("((0.01*max(V(a),0))^-0.322)*2").0, "(pow(max((0.01*max(V(a),0)), 1e-30), -0.322))*2");
        assert_eq!(guard_negative_powers("x^-2 + y^2").0, "x^-2 + y^2", "integer powers stay");
        assert_eq!(guard_negative_powers("ep^-1.5e-1").0, "pow(max(ep, 1e-30), -1.5e-1)");
        // a parenthesised exponent of unknown sign
        assert_eq!(guard_negative_powers("a*(U0+x)**(1-nd)").0, "a*pow(((abs((U0+x)) < 1e-30) ? 1e-30 : ((U0+x))), (1-nd))");
    }

    #[test]
    fn numparam_constants_and_arctan() {
        let c = conv(".subckt T a b\n.param r0=1k\nR1 a b {r0*(1+0.004*(TEMP-27))}\nB1 a b I=arctan(V(a))*1m + 1m*TEMP\nC1 a b {1n*pi}\n.ends\n", "T");
        let t = c.deck.text();
        // R / C / L values are re-evaluated per temperature by ngspice: TEMP stays a temperature
        assert!(t.contains("R1 a b {r0*(1+0.004*(temper-27))}"), "{t}");
        assert!(t.contains("C1 a b {1n*3.141592653589793}"), "{t}");
        assert!(t.contains("atan(V(a))") && t.contains("temper"), "B-sources keep temper: {t}");
    }

    #[test]
    fn zero_rser_rpar_mean_absent() {
        // TDK B82472 (community-reg): `rpar=0 rser=0` became a 0 Ω resistor across the inductor
        let c = conv(".subckt IND a b\nL1 a b 150u rpar=0 rser=0\nB1 a b I=V(a)*1m Rpar=0\n.ends\n", "IND");
        let t = c.deck.text();
        assert!(t.contains("L1 a b 150u"), "{t}");
        assert!(!t.contains("_par") && !t.contains("_ser") && !t.contains("_rpar"), "{t}");
    }

    #[test]
    fn models_cleaned_and_switches() {
        let c = conv(
            ".model Q1 NPN(IS=1e-14 BF=200 mfg=Philips Vceo=40 Icrating=0.2)\n.model S1 VSWITCH(RON=1 ROFF=1MEG VON=2 VOFF=1)\n.model Q2 ako:Q1 NPN(BF=300)\n\
             .subckt X a b c\nQ1 a b c Q2\nS1 a 0 b 0 S1\n.ends\n",
            "X",
        );
        let t = c.deck.text();
        assert!(t.contains(".model Q2 NPN(is=1e-14 bf=300)"), "{t}");
        // the control is clamped to the threshold range (ngspice's aswitch extrapolates beyond it)
        assert!(t.contains("BS1 a 0 I=V(a,0)*exp(-0.5*(") && t.contains("V(b,0)"), "{t}");
        assert!(t.contains("aswitch(cntl_off=1 cntl_on=2 r_off=1MEG r_on=1 log=TRUE)"), "{t}");
    }

    #[test]
    fn ti_ic_with_undefined_parameter_and_arithmetic_gain() {
        // TPS5632xx: `.IC V(SS )={{SS}*1.2}` with SS defined nowhere; LM26480: `E1 o 0 i 0 1/32`
        let c = conv(".subckt TOP a b ss\n.param k=2\n.IC V(SS )={{SS}*1.2}\n.IC V(a)={k*0.5}\nE_U5_E1 b 0 a 0 1/32\nV_U7_V3 b 0 1.2*1.006\nR1 a 0 1k\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("* .IC V(SS)") || t.contains("* .IC V(SS )"), "{t}");
        assert!(t.to_ascii_lowercase().contains(".ic v(a)={k*0.5}"), "{t}");
        assert!(t.contains("E_U5_E1 b 0 a 0 {1/32}"), "{t}");
        assert!(t.contains("V_U7_V3 b 0 {1.2*1.006}"), "{t}");
    }

    #[test]
    fn x_card_naming_a_diode_model_is_a_diode() {
        let c = conv(".model D_D1 D(is=1e-15 rs=0.05)\n.subckt TOP a b\nX_U2_U19 a b D_D1\nR1 a b 1k\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("D_U2_U19 a b D_D1") && !t.contains("X_U2_U19"), "{t}");
        // LM43600: the TI generator writes an empty `PARAMS:` after the model name
        let c = conv(".model D_D1 D(is=1e-15 rs=0.05)\n.subckt TOP a b\nX_U2_D63 a b d_d1 PARAMS: \nR1 a b 1k\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("D_U2_D63 a b d_d1") && !t.contains("X_U2_D63"), "{t}");
    }

    #[test]
    fn ti_schematic_parameters_get_defaults_and_gmin_is_a_constant() {
        // TPS61322 / TPS563211 / LM5118: `IC={SS*1.5}`, `{0.7*60K/(VOUT-0.7)}`, `R .. 1/gmin` ("Undefined parameter [ss]" / "[vout]" / "[gmin]")
        let c = conv(".subckt TOP a b\nC1 a 0 1n IC={SS*1.5}\nR2 a b {0.7*60K/(VOUT-0.7)}\nR3 b 0 1/gmin\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains(".subckt TOP a b params: ss=0 vout=3.3"), "{t}");
        assert!(!t.to_ascii_lowercase().contains("gmin"), "{t}");
        // a node of that name inside V(..) is not a parameter; a header default is kept
        let c = conv(".subckt T2 a ss\nR2 a ss {V(ss)*2}\n.ends\n.subckt T3 a b params: SS=1\nC1 a b 1n IC={SS}\n.ends\n", "T2");
        assert!(!c.deck.text().to_ascii_lowercase().contains("params:"), "{}", c.deck.text());
        let c = conv(".subckt T3 a b params: SS=1\nC1 a b 1n IC={SS}\n.ends\n", "T3");
        assert!(c.deck.text().to_ascii_lowercase().contains("params: ss=1") && !c.deck.text().contains("ss=0"), "{}", c.deck.text());
    }

    #[test]
    fn vswitch_thresholds_with_a_unit_are_plain_numbers() {
        // TPS5410: `VON=0.5V VOFF=0V` ended in the B-source as "(0.5V)+(0V)" ("YYparse error")
        let c = conv(".model SW1 VSWITCH(RON=1 ROFF=1MEG VON=0.5V VOFF=0.4V)\n.subckt TOP a b c d\nS1 a b c d SW1\n.ends\n", "TOP");
        let t = c.deck.text();
        let b = t.lines().find(|l| l.starts_with("BS1")).unwrap_or("");
        assert!(b.contains("((0.5)+(0.4))/2") && !b.contains("0.5V") && !b.contains("0.4V"), "{t}");
        let c = conv(".model SW2 VSWITCH(RON=1 ROFF=1MEG VOFF=0.2V VON=0.5.0V)\n.subckt TOP a b c d\nS1 a b c d SW2\n.ends\n", "TOP");
        let t = c.deck.text();
        let b = t.lines().find(|l| l.starts_with("BS1")).unwrap_or("");
        assert!(b.contains("((0.5)+(0.2))/2") && !b.contains("0.5.0"), "{t}");
    }

    #[test]
    fn resistor_current_read_by_a_behavioural_source_gets_a_series_probe() {
        // CS5171: `B7 vcc com I=v(enable) * (i(r3) * ...)`: ngspice probes voltage sources only
        let c = conv(".subckt TOP a b\nR3 a b 10\nB7 a 0 I=i(r3)*2\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("VR3_i a R3_m 0") && t.contains("R3 R3_m b 10") && t.to_ascii_lowercase().contains("i(vr3_i)"), "{t}");
    }

    #[test]
    fn switch_model_named_like_a_number_is_renamed() {
        // LT1118: `S4 5 1 N003 1 600uA` and `.model 600uA SW(...)` ("Unable to find definition of model 600ua")
        let c = conv(".model 600uA SW(Ron=50 Roff=1G Vt=.5 Vh=-.4)\n.subckt TOP a b c d\nS4 a b c d 600uA\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("m_600uA") && !t.lines().any(|l| l.trim_end().ends_with(" 600uA")), "{t}");
    }

    #[test]
    fn tc_list_longer_than_two_terms_keeps_tc1_and_tc2() {
        // Linear Technology LT1389 / LT1634: `R1 N002 6Meg tc = 0 -.60u -2n 40p noiseless` (LTspice: polynomial in the temperature offset)
        let c = conv(".subckt TOP a b\nR1 a b 6Meg tc = 0 -.60u -2n 40p noiseless\nR2 a b 1k tc=1m,1u,1n\nR3 a b 1k TC 504u 2.33u 1n\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("R1 a b 6Meg tc1=0 tc2=-.60u") && !t.contains("-2n") && !t.contains("40p"), "{t}");
        assert!(t.contains("R2 a b 1k tc1=1m tc2=1u") && !t.contains("1n"), "{t}");
        assert!(t.contains("R3 a b 1k tc1=504u tc2=2.33u"), "{t}");
    }

    #[test]
    fn res_model_tc_naming_a_subckt_parameter_is_not_braced() {
        // Diotec 2N7002A: `RDTC D DD RDSON-TC {Rdson}` with `.model RDSON-TC RES(Tc1={Tc})`: ngspice rejects `tc1={Tc}` in a subcircuit
        let c = conv(".subckt TOP a b params: tc=8e-3 rd=2
.model RT RES(Tc1={Tc})
R1 a b RT {rd}
.ends
", "TOP");
        let t = c.deck.text();
        assert!(t.contains("tc1=Tc") && !t.contains("tc1={Tc}"), "{t}");
    }

    #[test]
    fn xspice_boolean_model_parameter_is_not_a_parameter() {
        let c = conv(".subckt TOP a b\nA1 a b u2\n.model u2 zener(v_breakdown=7.0 limit_switch=FALSE )\n.ends\n", "TOP");
        let t = c.deck.text();
        assert!(t.contains("limit_switch=FALSE") && !t.contains("{FALSE}"), "{t}");
    }

    #[test]
    fn repeated_params_keyword_and_tilde_not() {
        // TI exports: `X_U1 a b c name PARAMS: PARAMS: T=20` (ngspice: "unknown subckt"), `IF(~(V(1)>1.5),3.5,0.3)`
        let c = conv(
            ".subckt LAT s r q params: vdd=1\nR1 s q 1k\n.ends\n.subckt TOP a b c\nX1 a b c LAT PARAMS: PARAMS: VDD=2\nE_B1 b 0 value = {IF(~(V(a)>1.5),3.5,0.3)}\n.ends\n",
            "TOP",
        );
        let t = c.deck.text();
        assert!(t.contains("X1 a b c LAT PARAMS: VDD=2"), "{t}");
        assert!(!t.to_ascii_lowercase().contains("params: params:"), "{t}");
        assert!(t.contains("!(V(a)>1.5)") && !t.contains('~'), "{t}");
    }

    #[test]
    fn bare_two_level_pulse_gets_its_settled_dc_value() {
        // NCP511: `V2 7 0 PULSE 0 2` enables the regulator only in a transient
        let c = conv(".subckt REG 1 2 3\nV2 7 0 PULSE 0 2\nV3 8 0 PULSE(0 5 1u 1n 1n 1u 2u)\nR1 7 8 1k\nR2 8 1 1k\n.ends\n", "REG");
        let t = c.deck.text();
        assert!(t.contains("V2 7 0 DC 2 PULSE(0 2)"), "{t}");
        // a pulse with timing is a real waveform: unchanged
        assert!(t.contains("V3 8 0 PULSE(0 5 1u 1n 1n 1u 2u)"), "{t}");
    }

    #[test]
    fn positional_bjt_area_after_the_model() {
        // LT3015: `Q7 N007 N008 N010 0 P 13m temp=27`
        let c = conv(".subckt LDO 1 2 3\nQ7 1 2 3 0 P 13m temp=27\nQ4 1 1 2 0 NP 10\nQ5 1 2 3 P\n.model P NPN(BF=100)\n.model NP PNP(BF=150)\n.ends\n", "LDO");
        let t = c.deck.text();
        assert!(t.contains("Q7 1 2 3 0 P area=13m temp=27"), "{t}");
        assert!(t.contains("Q4 1 1 2 0 NP area=10"), "{t}");
        assert!(t.contains("Q5 1 2 3 P\n"), "{t}");
    }

    #[test]
    fn pspice_node_pair_switch_and_comma_separated_instance_params() {
        // cadlab x_LM78XX: `Sbg (100,101) (Input,Ground) Sbg1` and `PARAMS: Av_feedback=550, R1_Value=3060`
        let c = conv(
            ".subckt CORE in out gnd params: a=1 b=2\n.model Sbg1 VSWITCH(Ron=1 Roff=1MEG Von=3.7 Voff=3)\nSbg (100,101) (in,gnd) Sbg1\nR1 100 0 {a}\nR2 101 out {b}\n.ends\n\
             .subckt REG in out gnd\nx1 in out gnd CORE PARAMS: a=550, b=3060\n.ends\n",
            "REG",
        );
        let t = c.deck.text();
        assert!(t.contains("BSbg 100 101 I=V(100,101)*exp(-0.5*(") && t.contains("V(in,gnd_loc)"), "{t}");
        assert!(t.contains("a=550 b=3060") && !t.contains("550,"), "{t}");
    }

    #[test]
    fn vdmos_zero_threshold_control_fet_cuts_off_like_ltspice() {
        let c = conv(".model Q VDMOS(Vto=0 Kp=800K)
", "Q");
        let t = c.deck.text();
        assert!(t.contains(".model Q NMOS(level=1 vto=0 kp=800K)"), "{t}");
        let t = conv(".model QP VDMOS(pchan Vto=0 Kp=2m)
", "QP").deck.text();
        assert!(t.contains(".model QP PMOS(level=1 vto=0 kp=2m)"), "{t}");
        let t = conv(".model KEEP VDMOS(Vto=0 Kp=800K Rd=1m)
", "KEEP").deck.text();
        assert!(t.contains("VDMOS("), "a card with other VDMOS parameters stays a VDMOS: {t}");
        bs_ngspice::require_ngspice!();
        // LTspice 26, measured: 0 A at Vgs = 0 and Kp/2*Vgs^2 above it (1.6 A at 2 mV)
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["Vd d 0 DC 2", "Vg g 0 DC 0", "M1 d g 0 0 Q", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(p.get("i(vd)").unwrap()[0].abs() < 1e-6, "cut-off {:?}", p.get("i(vd)"));
        let n = lines.len();
        lines[n - 4] = "Vg g 0 DC 0.002".into();
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap();
        assert!((p.get("i(vd)").unwrap()[0] + 1.6).abs() < 0.02, "square law {:?}", p.get("i(vd)"));
    }

    #[test]
    fn ltspice_ideal_diode_ilimit_knee_matches_ltspice() {
        // LT1584 band-gap diode; LTspice 26, measured: 0.8 V 7.63 uA, 1.0 V 41.54 uA, 1.04 V 51.57 uA, 1.2 V 55.0 uA
        let t = conv(".model DBG1 D(Ron=100 Roff=1G vfwd=650m epsilon=400m ilimit=55u)
", "DBG1").deck.text();
        assert!(t.contains("sidiode(") && t.contains("ron=3686.7") && t.contains("rrev=100"), "{t}");
        // no knee width: nothing to rewrite
        let t = conv(".model DI D(Ron=10 Roff=1G vfwd=0.5 ilimit=1m)
", "DI").deck.text();
        assert!(t.contains("ron=10") && !t.contains("rrev"), "{t}");
        bs_ngspice::require_ngspice!();
        let c = conv(".model DBG1 D(Ron=100 Roff=1G vfwd=650m epsilon=400m ilimit=55u)
", "DBG1");
        for (v, want) in [(0.8, 7.63e-6), (1.0, 4.154e-5), (1.04, 5.157e-5), (1.2, 5.5e-5)] {
            let mut lines = vec!["* t".to_string()];
            lines.extend(c.deck.lines.iter().cloned());
            lines.extend([format!("V1 a 0 DC {v}"), "AD1 %gd(a 0) DBG1".into(), ".op".into(), ".end".into()]);
            let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
            let i = -p.get("i(v1)").unwrap()[0];
            assert!((i / want - 1.0).abs() < 0.03, "I({v}) = {i}, LTspice {want}");
        }
    }

    #[test]
    fn an_ideal_diode_conducts_from_a_threshold_below_zero() {
        bs_ngspice::require_ngspice!();
        // LT1078 `XU`: conducts from -0.624 V on. LTC6605 `DLIMN`: from +0.3 V down. ngspice's sidiode does so from 0 V only
        for (card, v, want) in [("Ron=1K Roff=100G Vfwd=-.624", -0.4, 2.24e-4), ("Ron=1K Roff=100G Vfwd=-.624", -0.7, 0.0), ("Ron=1K Roff=100G Vfwd=5 Vrev=-.3", 0.1, -2e-4), ("Ron=1K Roff=100G Vfwd=5 Vrev=-.3", 0.4, 0.0)] {
            let c = conv(&format!(".subckt DS 1 2\nD1 1 2 XU\n.model XU D({card})\n.ends\n"), "DS");
            assert_eq!(c.required(), Some(LOW_THRESHOLD_RULE));
            let mut lines = vec!["* t".to_string()];
            lines.extend(c.deck.lines.iter().cloned());
            lines.extend([format!("V1 a 0 DC {v}"), "X1 a 0 DS".into(), ".op".into(), ".end".into()]);
            let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
            let i = -p.get("i(v1)").unwrap()[0];
            assert!((i - want).abs() < 1e-8, "{card} at {v} V: {i} for {want}");
        }
        // a threshold of zero or more stays ngspice's own part
        assert!(conv(".subckt DS 1 2\nD1 1 2 XU\n.model XU D(Ron=1K Roff=1G Vfwd=.6)\n.ends\n", "DS").required().is_none());
    }

    #[test]
    fn ltspice_ideal_diode_knee_without_a_limit_is_continuous() {
        // LT1175 `200K`: the knee ends at vfwd + epsilon with half the on line's current, and the on line goes on from there.
        // ngspice's sidiode without a limit doubled the current at that voltage
        bs_ngspice::require_ngspice!();
        let c = conv(".model K200 D(Ron=100 Roff=200K Vfwd=.15 Vrev=0 epsilon=.1 revepsilon=.1)\n", "K200");
        let at = |v: f64| {
            let mut lines = vec!["* t".to_string()];
            lines.extend(c.deck.lines.iter().cloned());
            lines.extend([format!("V1 a 0 DC {v}"), "AD1 %gd(a 0) K200".into(), ".op".into(), ".end".into()]);
            let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
            -p.get("i(v1)").unwrap()[0]
        };
        for (lo, hi) in [(0.2499, 0.2501), (-0.1001, -0.0999)] {
            assert!((at(hi) - at(lo)).abs() < 3e-6, "a jump between {lo} V and {hi} V: {} A and {} A", at(lo), at(hi));
        }
        let slope = (at(0.6) - at(0.4)) / 0.2;
        assert!((slope * 100.0 - 1.0).abs() < 0.01, "1 / Ron after the knee, got {slope}");
    }

    #[test]
    fn ltspice_switch_negative_vh_is_smooth() {
        // LTspice 26, measured: Ron 10, Roff 100M, Vt 0, Vh -0.1, 1 V across the switch into 1k: R = 31.6k at Vt, 325 Ohm at +0.04 V,
        // 15.7 Ohm at +0.08 V, 6.37e7 Ohm at -0.08 V
        let c = conv(
            ".subckt T a b c
S1 a b c 0 SS
.model SS SW(Ron=10 Roff=100Meg Vt=0 Vh=-.1)
.ends
",
            "T",
        );
        let t = c.deck.text();
        assert!(t.contains("BS1 a b I=V(a,b)*exp("), "{t}");
        assert!(c.rules.contains_key("LTspice SW negative Vh->smooth B-source"));
        // a positive Vh stays a hysteresis switch
        let t = conv(".subckt T a b c
S1 a b c 0 SS
.model SS SW(Ron=10 Roff=100Meg Vt=0 Vh=.1)
.ends
", "T").deck.text();
        assert!(t.contains("S1 a b c 0 SS"), "{t}");
        bs_ngspice::require_ngspice!();
        for (vc, want) in [(0.0, 31623.0), (0.04, 325.1), (0.08, 15.7), (-0.08, 6.368e7), (0.3, 10.0)] {
            let mut lines = vec!["* t".to_string()];
            lines.extend(c.deck.lines.iter().cloned());
            lines.extend(["V1 a1 0 DC 1".to_string(), format!("Vc c1 0 DC {vc}"), "XT a1 b1 c1 T".into(), "RL b1 0 1k".into(), ".op".into(), ".end".into()]);
            let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
            let vb = p.get("v(b1)").unwrap()[0];
            let r = (1.0 - vb) / vb * 1e3;
            assert!((r / want - 1.0).abs() < 0.03, "R({vc}) = {r}, LTspice {want}");
        }
        // the LTC3025 gate-drive switch: Vser, Ilimit; n2 = n1 + Vser when conducting, 100 uA at most
        let c = conv(
            ".subckt T a b c
S1 a b c a OPOS
.model OPOS SW(Ron=10 Roff=100Meg Vt=0 Vh=-.1 Vser=1.1 Ilimit=100u level=2)
.ends
",
            "T",
        );
        assert!(c.deck.text().contains("BS1 a b I=1e-4*tanh("), "{}", c.deck.text());
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["V1 b1 0 DC 3".to_string(), "Vc c1 0 DC 3".into(), "XT a1 b1 c1 T".into(), "RL a1 0 10k".into(), ".op".into(), ".end".into()]);
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
        let va = p.get("v(a1)").unwrap()[0];
        assert!((va - 1.0).abs() < 0.05, "10k load at the 100 uA limit: {va}");
    }

    #[test]
    fn switch_and_ideal_diode_currents_can_be_read() {
        // LTC3026: `B2 ... I=1m*(I(S1)+I(S4)+I(D1))` reads the current of a switch and of an ideal diode
        bs_ngspice::require_ngspice!();
        let c = conv(
            ".subckt T a c m
S1 a b c 0 SS
D1 b d DI
Rd d 0 1k
B2 m 0 V=1k*(I(S1)+I(D1))
.model SS SW(Ron=1 Roff=100Meg Vt=0.5 Vh=-.2)
.model DI D(Ron=1 Roff=1G vfwd=0)
.ends
",
            "T",
        );
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["V1 a1 0 DC 3", "Vc c1 0 DC 3", "XT a1 c1 m1 T", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}
{}", lines.join("
")));
        let vm = p.get("v(m1)").unwrap()[0];
        assert!((vm - 6.0).abs() < 0.2, "1k * (I(S1) + I(D1)) = {vm}");
    }

    #[test]
    fn poly_count_without_parens_on_f_and_h_sources() {
        // Harris HA5013 / HFA1109 / HA4741 (Micro-Cap harris.lib): "no left paren after POLY"
        let c = conv(".subckt T a b\nVMI a b 0\nFCC 0 a POLY 1 VMI -1e-4 0.13\nHX b 0 poly 2 VMI VMI 0 1 1\n.ends\n", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("fcc 0 a poly(1) vmi") && t.contains("hx b 0 poly(2) vmi vmi"), "{t}");
    }

    #[test]
    fn f_source_with_value_is_behavioural() {
        // MAX44280: "Undefined parameter [i]"
        let c = conv(".subckt T a b ctl\nVsh a b 0\nFsh a b VALUE={I(Vsh)*(V(ctl)-1)+500n}\n.ends\n", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("bfsh a b i=") || t.contains("bgfsh a b i="), "{t}");
    }

    #[test]
    fn number_typos_in_old_macros() {
        assert_eq!(number_typo("216.OE-6").as_deref(), Some("216.0e-6"));
        assert_eq!(number_typo("2.3ME-3").as_deref(), Some("2.3m"));
        for fine in ["2.3e-3", "10meg", "1k", "VIN", "5m", "1n4148", "3me"] {
            assert_eq!(number_typo(fine), None, "{fine}");
        }
        let t = conv(".subckt T a b\nISS a b DC 216.OE-6\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(t.contains("dc 216.0e-6"), "{t}");
    }

    #[test]
    fn pi_defined_in_another_subcircuit_is_still_a_constant_here() {
        // OPA2140_JT: `.PARAM PI=3.141593` in one subcircuit, `2*pi*Fo` in another
        let c = conv(".subckt A a b\n.param pi=3.14 w={2*pi}\nR1 a b {w}\n.ends\n.subckt T a b\n.param f=1k l={1/(2*pi*f)}\nR1 a b {l}\nX1 a b A\n.ends\n", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("l={1/(2*3.141592653589793*f)}"), "{t}");
        assert!(t.contains("w={2*pi}"), "the subcircuit that defines it keeps its own: {t}");
    }

    #[test]
    fn a_model_name_with_two_device_types_gets_one_name_per_type() {
        // AD8041 `.model IQ D` beside `.model IQ SW`; LT6210 `N` NPN beside `N` VDMOS: "incorrect model type"
        let c = conv(".subckt T a b c\nD3 a b IQ\nS1 a b c 0 IQ\nQ1 a b c 0 N\nM1 a b c c N\n.model IQ D(Is=1f)\n.model IQ SW(Ron=1 Roff=1k Vt=1 Vh=.1)\n.model N NPN(Bf=100)\n.model N VDMOS(Vto=1)\n.ends\n", "T");
        let t = c.deck.text().to_ascii_lowercase();
        for want in ["d3 a b iq_d", "iq_s", ".model iq_d d", ".model iq_s sw", "n_q", "m1 a b c c n_m", ".model n_q npn"] {
            assert!(t.contains(want), "{want}: {t}");
        }
    }

    #[test]
    fn a_switch_model_named_like_an_element_follows_the_rename() {
        // MAX49918: `.model RP1 SW` beside the resistor RP1, `S2 RP1 AN z1 0 RP1`: "Unable to find definition of model rp1"
        let c = conv(".subckt T a b c\nRP1 a b 1k\nS2 a b c 0 RP1\n.model RP1 SW(Ron=1 Roff=1k Vt=1 Vh=.1)\n.ends\n", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("s2 a b c 0 rp1_mdl") && t.contains(".model rp1_mdl sw"), "{t}");
    }

    #[test]
    fn noiseless_true_ota_values_and_behavioural_resistor() {
        // AD820 `C11 3 1 .7p noiseless=true`
        let t = conv(".subckt T a b\nC11 a b .7p noiseless=true\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(!t.contains("noiseless"), "{t}");
        // AD8310 / MCP601_AB: `Cout={Cout}` came out as `C.. x 0 Cout`, "unknown parameter (cout)"
        let t = conv(".subckt T a b x\n.param Cout=1p\nA1 a b 0 0 0 0 x 0 OTA G=1 Cout={Cout} Rout={2*Cout}\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(t.contains("ca1_out x 0 {cout}") && t.contains("ra1_out x 0 {2*cout}"), "{t}");
        // AD8336 `R23 ATNfilt 3 R=1k*V(RATN,3)`: "mal formed resistor instance"
        let t = conv(".subckt T a b c\nR23 a b R=1k*V(c,b)\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(t.contains("br23 a b i=v(a,b)/(1k*v(c,b))"), "{t}");
    }

    #[test]
    fn ltspice_diode_series_count_scales_the_card() {
        // LTC6226 `D19 X1 MID DSI N=.36`: "unknown parameter (n)"
        let t = conv(".subckt T a b\nD19 a b DSI N=.5 temp=27\n.model DSI D(is=1e-15 rs=150k)\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(t.contains(".model dsi_nd19 d(") && t.contains("rs=75000") && t.contains("n=0.5"), "{t}");
        assert!(t.contains("d19 a b dsi_nd19") && !t.contains("n=.5"), "{t}");
    }

    #[test]
    fn smooth_switch_reads_parameter_expressions() {
        // AD8041 `.model SD SW(Ron=10m Roff={RH} Vt={-Vmin-100m} Vh=-.1)` fell back to Roff=1e12 and Vt=0: 181 dB of open-loop gain
        let t = conv(".subckt T a b c\n.param RH=1e6 Vmin=2\nS1 a b c 0 SD\n.model SD SW(Ron=1 Roff={RH} Vt={-Vmin-100m} Vh=-.1)\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(t.contains("exp(-(13.8155") && t.contains("-(-2.1)+0.1"), "{t}");
    }

    #[test]
    fn smallsig_is_zero() {
        let t = conv(".subckt T a b\nB8 a b I=1m*Smallsig() Rpar=1k\n.ends\n", "T").deck.text().to_ascii_lowercase();
        assert!(!t.contains("smallsig") && t.contains("1m*0"), "{t}");
    }

    #[test]
    fn timedomain_directive_is_removed() {
        // LTC3026: `.timedomain` before `.ends` ("unimplemented dot command '.timedomain'")
        let t = conv(".subckt T a b
R1 a b 1k
.timedomain
.ends
", "T").deck.text();
        assert!(t.contains("* .timedomain") && !t.contains("
.timedomain"), "{t}");
    }

    #[test]
    fn ltspice_schmitt_rhigh_rlow_wired_or() {
        bs_ngspice::require_ngspice!();
        // LT1964 SHDN window: two SCHMITT outputs on one node, Rhigh=1 Rlow=1K; LTspice 26 reads the node at 1 V when one is high
        let c = conv(
            ".subckt T a b o
A1 a 0 0 0 0 0 o 0 SCHMITT Vt=0.5 Vh=10m Rhigh=1 Rlow=1K
A2 b 0 0 0 0 0 o 0 SCHMITT Vt=0.5 Vh=10m Rhigh=1 Rlow=1K
.ends
",
            "T",
        );
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["VA a 0 DC 1", "VB b 0 DC 0", "XT a b o T", "RL o 0 1meg", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}
{}", lines.join("
")));
        let v = p.get("v(o)").unwrap()[0];
        assert!(v > 0.99, "wired-OR of a high and a low output {v}");
    }

    #[test]
    fn ltspice_switch_ilimit_saturates_the_current() {
        bs_ngspice::require_ngspice!();
        let c = conv(
            ".subckt T a b c
S1 a b c 0 M
.model M SW(Ron=1k Roff=10G vt=.5 vh=-200m ilimit=5.883u)
.ends
",
            "T",
        );
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
        assert!(c.rules.keys().any(|r| r.contains("ilimit")), "{:?}", c.rules);
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["V1 a 0 DC 1.8", "VC c 0 DC 1", "XT a 0 c T", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}
{}", lines.join("
")));
        let i = p.get("i(v1)").unwrap_or_else(|| panic!("{:?}", p.v.keys()))[0];
        // LTspice 26 measured -5.883e-6 A at 1.8 V (the plain 1k switch would pass 1.8 mA)
        assert!((i + 5.883e-6).abs() < 2e-7, "ilimit current {i}");
    }

    #[test]
    fn ltspice_adevices_and_laplace_run_in_ngspice() {
        bs_ngspice::require_ngspice!();
        let c = conv(
            ".subckt T in out o2 o3 o4 o5 o6
A1 in 0 0 0 0 0 o2 0 SCHMITT Vt=0.5 Vh=0.1 Vhigh=5 Vlow=0
A2 in 0 0 0 0 0 o3 0 OTA G=1m Iout=1m Rout=1k Vhigh=10 Vlow=-10
A4 in 0 0 0 0 0 o4 0 OTA G=1m Iout=1m Rout=1k Ref=0.5 Vhigh=10 Vlow=-10
A5 in 0 out 0 0 0 o5 0 OTA G=1m linear Rout=1k Vhigh=10 Vlow=-10
A6 in 0 0 0 0 0 o6 0 OTA G=1m linear Rout=1k
E1 out 0 LAPLACE {V(in)} = {2/(1+s/1k)}
.ends
",
            "T",
        );
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["VIN in 0 DC 1 AC 1", "XT in out o2 o3 o4 o5 o6 T", "RL out 0 1meg", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}
{}", lines.join("
")));
        let v = |n: &str| p.get(n).unwrap_or_else(|| panic!("{n}: {:?}", p.v.keys()))[0];
        assert!((v("v(out)") - 2.0).abs() < 1e-6, "LAPLACE DC gain {}", v("v(out)"));
        assert!((v("v(o2)") - 5.0).abs() < 0.05, "SCHMITT high {}", v("v(o2)"));
        // OTA (LTspice 26, measured): the current into the output is -Iout*tanh(G*x/Iout): -tanh(1) V into 1k
        assert!((v("v(o3)") + (1.0f64).tanh()).abs() < 1e-3, "OTA {}", v("v(o3)"));
        // Ref=0.5: the output current is zero at a differential input of 0.5 V, so 1 V in reads -tanh(0.5)
        assert!((v("v(o4)") + (0.5f64).tanh()).abs() < 1e-3, "OTA Ref {}", v("v(o4)"));
        // the second input pair is a gain multiplier when its nodes differ (here V(out) = 2): -(1m * 1 V * 2) into 1k
        assert!((v("v(o5)") + 2.0).abs() < 1e-3, "OTA multiplier {}", v("v(o5)"));
        // without Vlow / Vhigh LTspice clamps the output to 0..2 V: the -1 V is held at about 0 V
        assert!(v("v(o6)").abs() < 0.01, "OTA default clamp {}", v("v(o6)"));
        // LAPLACE in AC: |H(j 2π·1k/2π)| at the pole (w = 1k rad/s, f = 159.15 Hz) is 2/sqrt(2)
        let n = lines.len();
        lines[n - 2] = ".ac lin 1 159.1549 159.1549".into();
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap();
        let c = p.cget("v(out)").unwrap()[0];
        assert!((c.0.hypot(c.1) - 2f64.sqrt()).abs() < 1e-4, "{c:?}");
        assert!((c.1.atan2(c.0).to_degrees() + 45.0).abs() < 0.01, "{c:?}");
    }

    #[test]
    fn unsupported_is_named_with_line() {
        let c = conv(".subckt U a b\nE1 a 0 LAPLACE {V(b)} = {exp(-s*1u)}\nA1 a b 0 0 0 0 b 0 PHASEDET\n.ends\n", "U");
        let e: Vec<&Diag> = c.diags.iter().filter(|d| d.severity == Severity::Error).collect();
        assert_eq!(e.len(), 2, "{:?}", c.diags);
        assert_eq!(e[0].line, 2);
        assert!(e[0].message.contains("not a rational function"));
        assert_eq!(e[1].line, 3);
        assert!(e[1].message.contains("PHASEDET"));
        assert_eq!(e[1].model, "U");
    }

    #[test]
    fn flip_flop_set_and_reset_tied_to_a_pullup_become_inactive() {
        // KiCad Digital Logic 163-family: `ad d clk h h q qb ls_dff` with `al h high`, `.model high d_pullup`
        let c = conv(
            ".subckt CNT clk d q qb\n.subckt blk clk a q qb\nad a clk h h q qb ls_dff\nal h high\n.model high d_pullup\n.model ls_dff d_dff(rise_delay=6n)\n.ends blk\nxa clk d q qb blk\n.ends\n",
            "CNT",
        );
        let t = c.deck.text();
        assert!(t.contains("al h high_pd") && t.contains(".model high_pd d_pulldown"), "{t}");
        assert!(t.contains("ad a clk h h q qb ls_dff"), "{t}");
        // a pull-up that also feeds something else is left alone
        let c = conv(".subckt CNT clk d q qb\nad d clk h h q qb ls_dff\nal h high\nr1 h q 1k\n.model high d_pullup\n.model ls_dff d_dff\n.ends\n", "CNT");
        assert!(!c.deck.text().contains("d_pulldown"), "{}", c.deck.text());
        // a pull-up on a data input is a real logic 1
        let c = conv(".subckt CNT clk q qb\nad h clk 0 0 q qb ls_dff\nal h high\n.model high d_pullup\n.model ls_dff d_dff\n.ends\n", "CNT");
        assert!(!c.deck.text().contains("d_pulldown"), "{}", c.deck.text());
    }

    #[test]
    fn a_source_across_one_node_is_dropped_unless_something_reads_its_current() {
        // National LMC7215 / LMC7225 (Micro-Cap probe leftover) and TLV4062: "instance ... is a shorted VSRC / VCVS"
        let c = conv(".subckt PR a b
R1 a b 1k
V_F 811 811 0
R2 811 0 1k
EOUT x x VALUE={V(a)*2}
V_G 5 5 0
B1 a b I=I(V_G)
.ends
", "PR");
        let t = c.deck.text();
        assert!(t.contains("* V_F 811 811 0"), "{t}");
        assert!(t.contains("* EOUT x x"), "{t}");
        // V_G is read by B1: it stays (the reading is the only way to ask for the zero current)
        assert!(t.contains("
V_G 5 5 0"), "{t}");
        assert!(c.rules.contains_key("zero-volt source across one node removed"), "{:?}", c.rules);
    }
    #[test]
    fn cb_idtmod_arcsin_and_rkm_sources() {
        // idtmod(x, ic, m, off): the XSPICE integrator wrapped by floor(); arcsin -> asin; 1m1 in a PULSE is 1.1m
        let c = conv(".subckt T a b
BS a 0 V=idtmod(V(b),0,2,1)+arcsin(0.5)
I1 b 0 PULSE(1m1 0 0 1n 1n 1k 2k)
.ends
", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("int(gain=1") && t.contains("floor("), "{t}");
        assert!(t.contains("asin(0.5)"), "{t}");
        assert!(c.unsupported().is_none(), "{:?}", c.unsupported());
    }

    #[test]
    fn cb_local_gnd_digit_params_and_circular_defaults() {
        // a local GND net tied to a pin by a 0 V source is not node 0
        let c = conv(".subckt T AGND a
V_V1 AGND GND 0Vdc
R1 a GND 1k
.ends
", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("v_v1 agnd gnd_loc") && t.contains("r1 a gnd_loc"), "{t}");
        // digit-only parameter names are dropped on the header and the instance
        let c = conv(".subckt C A B params: 1=1 0=1 vt=0.5
R1 A B {vt}
.ends
.subckt T a b
X1 a b C PARAMS: 1=1 0=0 VT=1
.ends
", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(!t.contains("1=1") && !t.contains("0=0"), "{t}");
        // a header default that loops back through the subcircuit's own .param cards
        let c = conv(".subckt C A B PARAMS: Vo={Vr}
.PARAM Vr= {Vi}
.PARAM Vi= {Vo}
R1 A B {Vr}
.ends
.subckt T a b
X1 a b C PARAMS: Vo=2
.ends
", "T");
        let t = c.deck.text().to_ascii_lowercase();
        assert!(t.contains("vo=1") && !t.contains("vo={vr}"), "{t}");
        // the same .model name in two subcircuits keeps each subcircuit's own card
        let c = conv(".subckt A 1 2
R1 1 2 RM 1k
.model RM RES (TC1=1m)
.ends
.subckt T a b
XA a b A
R2 a b RM 1k
.model RM RES (TC1=2m)
.ends
", "T");
        assert!(c.rules.contains_key("same .model name in two subcircuits->suffixed per subcircuit"), "{:?}", c.rules);
    }

    /// TPS61220: a TABLE point without its closing bracket is closed and reported. Before, the converted deck was a syntax error.
    #[test]
    fn a_table_point_without_its_closing_bracket_is_closed_and_reported() {
        let deck = |pts: &str| conv(&format!(".subckt T a y\nR1 a 0 1k\nE1 y 0 TABLE {{ V(a, 0) }}\n+ {pts}\n.ends\n"), "T");
        let line = |c: &Converted| c.deck.text().lines().find(|l| l.starts_with("BE1")).unwrap_or_default().to_string();
        let whole = deck("( (0.7,7.5)(0.8,5.1)(1,3)(1.2,2.8)(1.5,2.7)(1.7,2.6) )");
        let open = deck("( (0.7,7.5)(0.8,5.1)(1,3)(1.2,2.8(1.5,2.7)(1.7,2.6) )");
        assert!(line(&whole).contains("2.8") && line(&open) == line(&whole), "{}", open.deck.text());
        let notes = |c: &Converted| c.diags.iter().filter(|d| d.message.contains("closing bracket")).count();
        assert_eq!((notes(&whole), notes(&open)), (0, 1), "{:?}", open.diags);
        // x values that do not rise after the repair: the line is reported and the part keeps failing
        let bad = deck("( (0.7,7.5)(1.2,2.8(1,2.7)(1.7,2.6) )");
        assert!(line(&bad).is_empty() && notes(&bad) == 1, "{}", bad.deck.text());
        // a name, a call and a product before a bracket are no numbers
        for s in ["(0,x2(1))(1,V1(2))", "(0,0)(1,{2*(3)})", "(0 0 10 {2*slew*Cout})", "((-1,-1n)(0,0)(2.00,1n))"] {
            assert_eq!(close_points(s), (s.to_string(), 0));
        }
    }

    /// Every scope keeps its own card of a name: blocks inside a subcircuit, the subcircuit around them, a block beside a
    /// top-level card. All of them got the last card's values (BD46382 stuck low at 5 V). A net keeps a name it shares with a model.
    #[test]
    fn a_model_name_defined_in_two_scopes_keeps_both_cards() {
        let c = conv(
            ".subckt T a SW g\n.subckt C1 p n\n.model DZ D(IS=1e-9 BV=10)\nD1 n p DZ\n.ends C1\n.subckt C2 p n\nD5 n p DZ\nD2 n p SW\n.ends C2\nX1 a g C1\nX2 a g C2\nX3 a g U\nD3 g SW DZ\nD4 a SW SW\n.model DZ D(IS=1e-8 BV=5)\n.model SW D(IS=1e-7)\n.ends T\n.subckt U SW b\nD6 SW b SW\n.model SW D(IS=1e-6)\n.ends U\n",
            "T",
        );
        let t = c.deck.text().to_ascii_lowercase();
        // the card that the line `<element and nets> <model>` reads
        let card = |line: &str| -> &str {
            let m = t.lines().find_map(|l| l.strip_prefix(line)).unwrap_or_else(|| panic!("{line}: {t}"));
            t.lines().find_map(|l| l.strip_prefix(&format!(".model {} ", m.trim()))).unwrap_or_else(|| panic!("{m}: {t}"))
        };
        assert_eq!(card("d1 n p "), "d(is=1e-9 bv=10)", "{t}");
        // C2 defines no DZ: it reads the one of the subcircuit around it, as D3 does
        assert_eq!((card("d5 n p "), card("d3 g sw ")), ("d(is=1e-8 bv=5)", "d(is=1e-8 bv=5)"), "{t}");
        assert_eq!((card("d2 n p "), card("d4 a sw ")), ("d(is=1e-7)", "d(is=1e-7)"), "{t}");
        assert_eq!(card("d6 sw b "), "d(is=1e-6)", "{t}");
    }

    #[test]
    fn solver_flags_of_a_b_source_are_not_part_of_its_expression() {
        // UCC27710: ngspice stopped on the word after the expression
        let t = conv(".subckt T a y\nB1 0 y i=IF(V(a)>0.5,1,0) Rpar=1 Cpar=1n tripdv=50m tripdt=5n NoJacob\nB2 0 y I=1m*V(a) noiseless\n.ends\n", "T").deck.text();
        assert!(!t.to_ascii_lowercase().contains("nojacob") && !t.to_ascii_lowercase().contains("noiseless"), "{t}");
        assert!(t.contains("RB1_rpar 0 y 1") && t.contains("V(a)"), "{t}");
    }

    #[test]
    fn function_arguments_in_braces_are_a_call() {
        assert_eq!(call_braces("if {V(a) > 0.5, 5, -5}").unwrap(), "if (V(a) > 0.5, 5, -5)");
        assert_eq!(call_braces("2*LIMIT{(V(a)-V(b))+1,0,{k}}").unwrap(), "2*LIMIT((V(a)-V(b))+1,0,{k})");
        assert_eq!(call_braces("V(a)*{k}/{2*(a-b)}"), None);
        // UCC27200: the card stopped ngspice with an undefined parameter `if`
        bs_ngspice::require_ngspice!();
        let c = conv(".subckt T a o\nE1 o 0 VALUE { if {V(a) > 0.5, 5, -5} }\nR1 a 0 1k\n.ends\n", "T");
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["VA a 0 DC 1", "XT a o T", "RL o 0 1k", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
        assert!((p.get("v(o)").unwrap()[0] - 5.0).abs() < 1e-6);
    }

    #[test]
    fn a_braced_group_with_an_operator_is_parenthesised_in_a_b_source() {
        // ngspice pastes {2*(b-a)} as text: `x / {2*(b-a)}` is (x/2)*(b-a) there (Harris PSW2 switch exponent, 4 times too large)
        let c = conv(".subckt SW a b c d params: von=-4.55 voff=-2.55
B1 a b I=V(c,d)*3/{2* (voff-von)}+{von}
.ends
", "SW");
        let t = c.deck.text();
        assert!(t.contains("/({2* (voff-von)})"), "{t}");
        assert!(t.contains("+{von}"), "{t}");
    }
    #[test]
    fn cb_ota_asym_limits_match_ltspice() {
        bs_ngspice::require_ngspice!();
        // LTspice 26, batch .dc, A in 0 0 0 0 0 out 0 OTA g=1u asym isource=1.9u isink=-1.2u: I(Vo) = +0.9169u at -1 V in, -0.8187u at +1 V in
        let c = conv(".subckt T in o7 o8
A7 in 0 0 0 0 0 o7 0 OTA G=1m asym isource=1.9m isink=-1.2m Rout=1k Vhigh=10 Vlow=-10
A8 0 in 0 0 0 0 o8 0 OTA G=1m asym isource=1.9m isink=-1.2m Rout=1k Vhigh=10 Vlow=-10
.ends
", "T");
        assert!(c.unsupported().is_none(), "{:?}", c.diags);
        let mut lines = vec!["* t".to_string()];
        lines.extend(c.deck.lines.iter().cloned());
        lines.extend(["VIN in 0 DC 1", "XT in o7 o8 T", ".op", ".end"].iter().map(|s| s.to_string()));
        let p = crate::ng::run(&lines, crate::ng::Mode::Native, std::time::Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e:?}"));
        let v = |n: &str| p.get(n).unwrap_or_else(|| panic!("{n}: {:?}", p.v.keys()))[0];
        assert!((v("v(o7)") + 1.2 * (1.0f64 / 1.2).tanh()).abs() < 2e-3, "sink side {}", v("v(o7)"));
        assert!((v("v(o8)") - 1.9 * (1.0f64 / 1.9).tanh()).abs() < 2e-3, "source side {}", v("v(o8)"));
    }
}
