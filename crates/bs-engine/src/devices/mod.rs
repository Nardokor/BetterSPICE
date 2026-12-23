//! Device factory.

use crate::circuit::Part;
use crate::device::Device;
use crate::diag::{codes, Diag};

pub mod blocks;
pub mod bsrc;
pub mod curve;
#[cfg(feature = "script")]
pub mod ctrl;
pub mod ext;
pub mod dnet;
pub mod fsm;
pub mod msig;
pub mod ics;
pub mod ind_matrix;
pub mod liveguard;
pub mod logic;
pub mod loss;
pub mod mixed;
pub mod passive;
pub mod passive_x;
pub mod poly;
pub mod selfheat;
pub mod semi;
pub mod sources;
pub mod subckt;
pub mod wireseg;
pub mod xfmr_wdg;

/// True for parts whose stamps never depend on the solution: the kind is linear and the part sets none of the
/// nonlinear extras of passive_x.rs (a resistor's voltage coefficient, a capacitor's bias curve, an inductor's saturation).
pub fn part_is_linear(p: &Part) -> bool {
    is_linear(&p.kind)
        && match p.kind.as_str() {
            "res" => !passive_x::res_nonlinear(p),
            "cap" => !passive_x::cap_nonlinear(p),
            "ind" => !passive_x::ind_nonlinear(p),
            "vcvs" => sources::out_limits(p, "vmin", "vmax").is_none() && poly::part_is_linear(p),
            "vccs" => sources::out_limits(p, "imin", "imax").is_none() && poly::part_is_linear(p),
            "ccvs" | "cccs" => poly::part_is_linear(p),
            _ => true,
        }
}

/// True for parts whose stamps never depend on the solution.
pub fn is_linear(kind: &str) -> bool {
    matches!(
        kind,
        "res" | "cap" | "ind" | "ind_matrix" | "wireseg" | "pot" | "xfmr" | "switch" | "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "idc" | "isin" | "ifunc" | "vcvs" | "vccs" | "ccvs" | "cccs" | "gnd" | "battery" | "tline" | "tline_diff"
    )
}

/// Types (and variants with their own physics) the core engine simulates.
/// Ext types are added by `ext` (request: `ext::capabilities()`), the UI marks
/// every other type as "symbol only".
pub fn capabilities() -> Vec<(&'static str, Vec<&'static str>)> {
    let none = Vec::new;
    let mut v = vec![
        ("res", none()),
        ("cap", none()),
        ("ind", none()),
        ("wireseg", none()),
        ("pot", none()),
        ("xfmr", none()),
        ("xfmr_wdg", none()),
        ("switch", none()),
        ("vswitch", none()),
        ("vdc", none()),
        ("vsin", none()),
        ("vpulse", none()),
        ("vfunc", vec!["square", "sine", "triangle", "sawtooth"]),
        ("vsquare", none()),
        ("ifunc", vec!["square", "sine", "triangle", "sawtooth"]),
        ("vpwl", none()),
        ("idc", none()),
        ("isin", none()),
        ("vcvs", vec!["poly2", "poly3", "poly4"]),
        ("vccs", vec!["poly2", "poly3", "poly4"]),
        ("ccvs", vec!["poly2", "poly3", "poly4"]),
        ("cccs", vec!["poly2", "poly3", "poly4"]),
        ("gnd", none()),
        ("battery", none()),
        // every diode variant is the same level-1 model (the variant is the symbol, DEVICES.md)
        ("diode", none()),
        ("led", none()),
        ("npn", vec!["darlington", "prebias"]),
        ("pnp", vec!["darlington", "prebias"]),
        ("nmos", vec!["enh", "dep", "4pin", "power", "gan", "sic"]),
        ("pmos", vec!["enh", "dep", "4pin", "power", "gan", "sic"]),
        ("njf", none()),
        ("pjf", none()),
        ("igbt", none()),
        ("opamp", vec!["3pin", "5pin", "8pin", "sd"]),
        ("comparator", none()),
        ("vref", vec!["shunt"]),
        ("timer555", none()),
        ("reg", vec!["ldo", "buck", "boost", "buckboost", "chargepump", "iso", "ref"]),
        ("not", none()),
        ("and", none()),
        ("or", none()),
        ("nand", none()),
        ("nor", none()),
        ("xor", none()),
        ("dff", none()),
        ("counter4", none()),
        ("jkff", none()),
        ("tff", none()),
        ("dlatch", none()),
        ("srlatch", none()),
        ("pwmgen", none()),
        ("adc", vec!["sar", "sigma_delta"]),
        ("dac", none()),
        ("sh", none()),
        ("vco", none()),
        ("pfd", none()),
        ("divider", none()),
        ("pid", none()),
        ("filter", vec!["fir", "iir", "biquad"]),
        ("lut", none()),
        ("deadtime", none()),
        ("softstart", none()),
        ("uvlo", none()),
        ("ocp", none()),
        ("fsm", none()),
        ("subckt", none()),
    ];
    if cfg!(feature = "script") {
        v.push(("ctrl", none()));
    }
    // ext types with their modelled variants (devices/ext). A type both list keeps the core
    // variants too: ext only adds some (cap: supercap, diode: tvs_bi), and replacing the list
    // made every ceramic capacitor and rectifier diode look "symbol only" to the library.
    // An empty core list means the core builds every variant the same way, so it stays empty.
    for (k, vs) in ext::capabilities() {
        match v.iter_mut().find(|(t, _)| *t == k) {
            Some(e) if e.1.is_empty() => {}
            Some(e) => {
                for x in vs {
                    if !e.1.contains(&x) {
                        e.1.push(x);
                    }
                }
            }
            None => v.push((k, vs)),
        }
    }
    v
}

/// Parts that never cause Newton trouble: connectors, switches, ties, open
/// placeholders (only follow their nets in diagnostics).
pub fn is_passthrough(kind: &str) -> bool {
    matches!(kind, "probe" | "label" | "conn" | "sw" | "switch" | "net_tie" | "jumper" | "testpoint" | "tp" | "mount" | "subckt" | "fuse" | "relay" | "relay_latch")
}

/// A live edit that turns self-heating, a loss model or a POLY source on or off changes which device the part is: it needs a rebuild,
/// the in-place `update` of the plain device would not notice.
pub fn needs_rebuild(old: &Part, new: &Part) -> bool {
    selfheat::wants(old) != selfheat::wants(new) || poly::wants(old) != poly::wants(new) || loss::wants(old) != loss::wants(new)
}

/// Build the model for a part (a part with a thermal resistance heats itself: `selfheat`).
pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    if selfheat::wants(p) {
        return selfheat::wrap(p, build_plain);
    }
    build_plain(p)
}

fn build_plain(p: &Part) -> Result<Box<dyn Device>, Diag> {
    if loss::wants(p) {
        return loss::build(p);
    }
    if let Some(d) = ext::build(p) {
        return d.map(|b| liveguard::guard(b, p));
    }
    Ok(match p.kind.as_str() {
        "gnd" if p.has("_iso") => Box::new(passive::IsoGnd::new(p)),
        "gnd" => Box::new(passive::Gnd),
        "res" if passive_x::res_wants(p) => Box::new(passive_x::ResX::new(p)),
        "res" => Box::new(passive::Res::new(p)),
        "pot" => Box::new(passive::Pot::new(p)),
        "cap" if passive_x::cap_wants(p) => Box::new(passive_x::CapX::new(p)),
        "cap" => Box::new(passive::Cap::new(p)),
        "ind" if passive_x::ind_wants(p) => Box::new(passive_x::IndX::new(p)),
        "ind" => Box::new(passive::Ind::new(p)),
        "ind_matrix" => Box::new(ind_matrix::IndMatrix::new(p)?),
        "wireseg" => Box::new(wireseg::WireSeg::new(p)?),
        "xfmr" => Box::new(passive::Xfmr::new(p)),
        "xfmr_wdg" => Box::new(xfmr_wdg::XfmrWdg::new(p)?),
        "switch" => Box::new(passive::Switch::new(p)),
        "vswitch" => Box::new(passive::VSwitch::new(p)),
        "fuse" => Box::new(passive::Fuse::new(p)),
        "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "battery" => Box::new(sources::VSource::new(p)),
        "idc" | "isin" | "ifunc" => Box::new(sources::ISource::new(p)),
        "vcvs" | "vccs" | "ccvs" | "cccs" if poly::wants(p) => match poly::PolySrc::new(p) {
            Some(d) => Box::new(d),
            None => {
                return Err(Diag::error(codes::E_PARAM, format!("{}: the poly coefficients do not read as numbers.", p.id), "Write them as a list of numbers, for example \"0 1 0.5\" (p0 p1 p2 ...).").with_parts([p.id.clone()]));
            }
        },
        "vcvs" => Box::new(sources::Vcvs::new(p)),
        "vccs" => Box::new(sources::VccsDev::new(p)),
        // behavioural source (B, E / G VALUE, TABLE): vendor networks of `bspice models equiv` (devices/bsrc.rs)
        "bsrc" => Box::new(bsrc::BSrc::new(p)?),
        "dnet" => Box::new(dnet::DNet::new(p)?),
        "ccvs" => Box::new(sources::Ccvs::new(p)),
        "cccs" => Box::new(sources::Cccs::new(p)),
        "diode" => Box::new(semi::Diode::new(p, false)),
        "led" => Box::new(semi::Diode::new(p, true)),
        "npn" | "pnp" if p.variant.as_deref() == Some("prebias") => Box::new(semi::PreBias::new(p)),
        "npn" | "pnp" => Box::new(semi::Bjt::new(p)),
        "nmos" | "pmos" => semi::mosfet(p),
        "njf" | "pjf" => Box::new(semi::Jfet::new(p)),
        "igbt" => Box::new(semi::Igbt::new(p)),
        "opamp" => Box::new(ics::Opamp::new(p)),
        "comparator" => Box::new(ics::Comparator::new(p)),
        "vref" => Box::new(ics::Vref::new(p)),
        "reg" => Box::new(ics::Reg::new(p)),
        "timer555" => Box::new(ics::Timer555::new(p)),
        "not" | "and" | "or" | "nand" | "nor" | "xor" | "dff" | "counter4" | "jkff" | "tff" | "dlatch" | "srlatch" => Box::new(logic::Logic::new(p)),
        "pwmgen" => Box::new(mixed::PwmGen::new(p)),
        "adc" => Box::new(blocks::Adc::new(p)?),
        "dac" => Box::new(blocks::Dac::new(p)?),
        "sh" => Box::new(blocks::Sh::new(p)),
        "vco" => Box::new(blocks::Vco::new(p)),
        "pfd" => Box::new(blocks::Pfd::new(p)),
        "divider" => Box::new(blocks::Divider::new(p)),
        "pid" => Box::new(blocks::Pid::new(p)),
        "filter" => Box::new(blocks::Filter::new(p)?),
        "lut" => Box::new(blocks::Lut::new(p)?),
        "deadtime" => Box::new(blocks::Deadtime::new(p)),
        "softstart" => Box::new(blocks::SoftStart::new(p)),
        "uvlo" => Box::new(blocks::Uvlo::new(p)),
        "ocp" => Box::new(blocks::Ocp::new(p)),
        "fsm" => Box::new(fsm::Fsm::new(p)?),
        // probes / labels placed as parts are measurement markers: no physics
        "probe" | "label" => Box::new(passive::Gnd),
        "subckt" => match subckt::equiv_units(p) {
            Some(Ok(mut us)) if us.len() == 1 && subckt::equiv_nodes(p) == 0 => {
                let (inner, map) = us.remove(0);
                Box::new(subckt::Equiv::new(build(&inner)?, map))
            }
            // a network package with internal nodes of its own (`nodes`): the units are built again on them in setup
            Some(Ok(us)) if subckt::equiv_nodes(p) > 0 => {
                let mut units = Vec::with_capacity(us.len());
                for (inner, map) in us {
                    units.push((build(&inner)?, map, inner));
                }
                Box::new(subckt::Equiv::network(units, p.nets.len(), subckt::equiv_nodes(p)))
            }
            Some(Ok(us)) => {
                let mut units = Vec::with_capacity(us.len());
                for (inner, map) in us {
                    units.push((build(&inner)?, map));
                }
                Box::new(subckt::Equiv::multi(units))
            }
            Some(Err(d)) => return Err(d),
            None => Box::new(subckt::OpenPins::new(p)),
        },
        #[cfg(feature = "script")]
        "ctrl" => Box::new(mixed::Ctrl::new(p)?),
        #[cfg(not(feature = "script"))]
        "ctrl" => {
            return Err(Diag::error(
                codes::E_MODEL,
                format!("{} (ctrl) needs script support. This engine build does not include it.", p.id),
                "Use a build of the engine with the `script` feature.",
            )
            .with_parts([p.id.clone()]))
        }
        _ => {
            return Err(Diag::error(
                codes::E_MODEL,
                format!("{} has type {}, which the engine does not simulate yet.", p.id, p.kind),
                format!("Replace {} with a supported part type.", p.id),
            )
            .with_parts([p.id.clone()])
            .with_at(p.pins.first().copied()))
        }
    })
}
