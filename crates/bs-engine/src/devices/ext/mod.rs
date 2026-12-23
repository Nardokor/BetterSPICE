//! Extended devices (owned by the ext-devices track): electromechanical
//! parts, switches, analog muxes, opto parts and the DEVICES_EXT.md set.
//!
//! The engine core asks this module first: every hook returns `None` for a
//! type it does not own, so the core tables stay untouched.
//!
//! Conventions shared by every ext device:
//! - discrete state (armature, switch position, mux channel, triac latch)
//!   changes only in `accept`; threshold crossings are located with `event`;
//! - contacts and analog switches move exponentially in resistance over
//!   `tsw` (see [`common::Contact`]) with exact breakpoints at both ends;
//! - nothing allocates after `setup`.

use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::Device;
use crate::diag::Diag;
use crate::params::Spec;

pub mod amux;
pub mod analog;
pub mod board;
pub mod chip_mem;
pub mod chip_reg;
pub mod chip_uart;
pub mod audio;
pub mod cmc_curve;
pub mod common;
pub mod ctrl;
pub mod digital;
pub mod hsctl;
pub mod iface;
pub mod leds;
pub mod ic;
pub mod mcu;
pub mod mcu_lang;
pub mod mcu_run;
pub mod mcu_syntax;
pub mod mech;
pub mod models_b;
pub mod models_b_display;
pub mod models_a;
pub mod modules;
pub mod motors;
pub mod opto;
pub mod osc;
pub mod placeholder;
pub mod power;
pub mod power2;
pub mod prot;
pub mod sensors;
pub mod relay;
pub mod ssr;
pub mod switch;
pub mod tables;
pub mod thermal;
pub mod tline;
pub mod tline_geom;

/// Build the model for an ext type (`None` = not an ext type).
pub fn build(p: &Part) -> Option<Result<Box<dyn Device>, Diag>> {
    if let Some(r) = models_b::build(p) {
        return Some(r);
    }
    Some(match p.kind.as_str() {
        "relay" | "relay_latch" => relay::Relay::build(p),
        "sw" => switch::Sw::build(p),
        "ssr" => ssr::Ssr::build(p),
        "opto" => opto::Opto::build(p),
        "amux" => amux::Amux::build(p),
        "fuse" => thermal::Fuse::build(p),
        "pptc" | "ntc" | "ptc" | "rtd" => thermal::ThermR::build(p),
        "tcouple" => thermal::Tcouple::build(p),
        "xtal" | "resonator" => osc::Bvd::build(p),
        "xo" => osc::Xo::build(p),
        "dcmotor" => motors::DcMotor::build(p),
        "stepper" => motors::Stepper::build(p),
        "bldc" => motors::Bldc::build(p),
        "solenoid" => mech::Solenoid::build(p),
        "servo" => mech::Servo::build(p),
        "encoder" => mech::Encoder::build(p),
        "buzzer" | "speaker" => audio::Transducer::build(p),
        "photodiode" => sensors::Photodiode::build(p),
        "phototr" => sensors::Phototr::build(p),
        "ldr" => sensors::Ldr::build(p),
        "solar" => sensors::Solar::build(p),
        "hall" => sensors::Hall::build(p),
        "logic" | "gate" => digital::Chip::build(p),
        "lvlshift" => iface::LvlShift::build(p),
        "rs485" => iface::Rs485::build(p),
        "can" => iface::Can::build(p),
        "rs232" => iface::Rs232::build(p),
        "isolator" => iface::Isolator::build(p),
        "ldo" => power::Ldo::build(p),
        "buckic" => power::BuckIc::build(p),
        "loadsw" => power::LoadSw::build(p),
        "hsctl" => hsctl::HsCtl::build(p),
        "ws2812" => power::Ws2812::build(p),
        "chip" => ic::Chip::build(p),
        "csa" => ic::Csa::build(p),
        "led_rgb" | "led_bar" | "seg7" | "seg7x4" | "ledmatrix" => leds::LedArray::build(p),
        "lamp" => leds::Lamp::build(p),
        k if tline::owns(k) => tline::build(p),
        _ if board::owns(p) => board::build(p),
        _ if prot::owns(p) => prot::build(p),
        k if analog::owns(k) => analog::build(p),
        k if power2::owns(k) => power2::build(p),
        k if modules::owns(k) => modules::build(p),
        "mcu" => mcu::Mcu::build(p),
        k if ctrl::owns(k) => ctrl::build(p),
        k if placeholder::owns(k) => placeholder::build(p),
        _ => return None,
    })
}

/// Pin names of an ext type in DEVICES_EXT.md order.
pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    if let Some(n) = models_b::pin_names(kind, variant) {
        return Some(n);
    }
    relay::pin_names(kind, variant).or_else(|| switch::pin_names(kind, variant)).or_else(|| ssr::pin_names(kind, variant)).or_else(|| opto::pin_names(kind, variant)).or_else(|| amux::pin_names(kind, variant)).or_else(|| thermal::pin_names(kind, variant)).or_else(|| osc::pin_names(kind, variant)).or_else(|| motors::pin_names(kind, variant)).or_else(|| mech::pin_names(kind, variant)).or_else(|| audio::pin_names(kind, variant)).or_else(|| sensors::pin_names(kind, variant)).or_else(|| digital::pin_names(kind, variant)).or_else(|| iface::pin_names(kind, variant)).or_else(|| board::pin_names(kind, variant)).or_else(|| power::pin_names(kind, variant)).or_else(|| hsctl::pin_names(kind, variant)).or_else(|| prot::pin_names(kind, variant)).or_else(|| ic::pin_names(kind, variant)).or_else(|| leds::pin_names(kind, variant)).or_else(|| ctrl::pin_names(kind, variant)).or_else(|| models_a::pin_names(kind, variant)).or_else(|| placeholder::pin_names(kind, variant)).or_else(|| tline::pin_names(kind, variant))
}

/// Allowed pin counts of an ext type.
pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    if let Some(n) = models_b::pin_counts(kind, variant) {
        return Some(n);
    }
    relay::pin_counts(kind, variant).or_else(|| switch::pin_counts(kind, variant)).or_else(|| ssr::pin_counts(kind, variant)).or_else(|| opto::pin_counts(kind, variant)).or_else(|| amux::pin_counts(kind, variant)).or_else(|| thermal::pin_counts(kind, variant)).or_else(|| osc::pin_counts(kind, variant)).or_else(|| motors::pin_counts(kind, variant)).or_else(|| mech::pin_counts(kind, variant)).or_else(|| audio::pin_counts(kind, variant)).or_else(|| sensors::pin_counts(kind, variant)).or_else(|| digital::pin_counts(kind, variant)).or_else(|| iface::pin_counts(kind, variant)).or_else(|| board::pin_counts(kind, variant)).or_else(|| power::pin_counts(kind, variant)).or_else(|| hsctl::pin_counts(kind, variant)).or_else(|| prot::pin_counts(kind, variant)).or_else(|| ic::pin_counts(kind, variant)).or_else(|| leds::pin_counts(kind, variant)).or_else(|| ctrl::pin_counts(kind, variant)).or_else(|| models_a::pin_counts(kind, variant)).or_else(|| placeholder::pin_counts(kind, variant)).or_else(|| tline::pin_counts(kind, variant))
}

/// Parameter ranges of an ext type.
pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    if let Some(s) = models_b::specs(kind) {
        return Some(s);
    }
    relay::specs(kind).or_else(|| switch::specs(kind)).or_else(|| ssr::specs(kind)).or_else(|| opto::specs(kind)).or_else(|| amux::specs(kind)).or_else(|| thermal::specs(kind)).or_else(|| osc::specs(kind)).or_else(|| motors::specs(kind)).or_else(|| mech::specs(kind)).or_else(|| audio::specs(kind)).or_else(|| sensors::specs(kind)).or_else(|| digital::specs(kind)).or_else(|| iface::specs(kind)).or_else(|| board::specs(kind)).or_else(|| power::specs(kind)).or_else(|| hsctl::specs(kind)).or_else(|| prot::specs(kind)).or_else(|| ic::specs(kind)).or_else(|| leds::specs(kind)).or_else(|| analog::specs(kind)).or_else(|| power2::specs(kind)).or_else(|| modules::specs(kind)).or_else(|| ctrl::specs(kind)).or_else(|| placeholder::specs(kind)).or_else(|| tline::specs(kind))
}

/// Extra checks (variants, cross-parameter rules) for ext types.
pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    if models_b::owns(&p.kind) {
        return models_b::check_part(p, out);
    }
    if p.kind == "cmc" {
        cmc_curve::check_part(p, out);
    }
    match p.kind.as_str() {
        "relay" | "relay_latch" => relay::check_part(p, out),
        "sw" => switch::check_part(p, out),
        "ssr" => ssr::check_part(p, out),
        "opto" => opto::check_part(p, out),
        "amux" => amux::check_part(p, out),
        "fuse" | "pptc" | "ntc" | "ptc" | "rtd" | "tcouple" => thermal::check_part(p, out),
        "xtal" | "resonator" | "xo" => osc::check_part(p, out),
        "dcmotor" | "stepper" | "bldc" => motors::check_part(p, out),
        "solenoid" | "servo" | "encoder" => mech::check_part(p, out),
        "buzzer" | "speaker" => audio::check_part(p, out),
        "photodiode" | "phototr" | "ldr" | "solar" | "hall" => sensors::check_part(p, out),
        "logic" | "gate" => digital::check_part(p, out),
        "lvlshift" | "rs485" | "can" | "rs232" | "isolator" => iface::check_part(p, out),
        "ldo" | "buckic" | "loadsw" | "ws2812" => power::check_part(p, out),
        "hsctl" => hsctl::check_part(p, out),
        "chip" | "csa" => ic::check_part(p, out),
        "led_rgb" | "led_bar" | "seg7" | "seg7x4" | "ledmatrix" | "lamp" => leds::check_part(p, out),
        _ if board::owns(p) => board::check_part(p, out),
        _ if prot::owns(p) => prot::check_part(p, out),
        k if ctrl::owns(k) => ctrl::check_part(p, out),
        k if models_a::owns(k) => models_a::check_part(p, out),
        k if placeholder::owns(k) => placeholder::check_part(p, out),
        k if tline::owns(k) => tline::check_part(p, out),
        _ => {}
    }
}

/// DC connectivity of an ext type for the pre-solve graph checks.
pub fn dc_info(p: &Part) -> Option<DcInfo> {
    if let Some(d) = models_b::dc_info(p) {
        return Some(d);
    }
    Some(match p.kind.as_str() {
        "relay" | "relay_latch" => relay::dc_info(p),
        "sw" => switch::dc_info(p),
        "ssr" => ssr::dc_info(p),
        "opto" => opto::dc_info(p),
        "amux" => amux::dc_info(p),
        "fuse" | "pptc" | "ntc" | "ptc" | "rtd" | "tcouple" => return thermal::dc_info(p),
        "xtal" | "resonator" | "xo" => return osc::dc_info(p),
        "dcmotor" | "stepper" | "bldc" => return motors::dc_info(p),
        "solenoid" | "servo" | "encoder" => return mech::dc_info(p),
        "buzzer" | "speaker" => return audio::dc_info(p),
        "photodiode" | "phototr" | "ldr" | "solar" | "hall" => return sensors::dc_info(p),
        "logic" | "gate" => return digital::dc_info(p),
        "lvlshift" | "rs485" | "can" | "rs232" | "isolator" => return iface::dc_info(p),
        "ldo" | "buckic" | "loadsw" | "ws2812" => return power::dc_info(p),
        "hsctl" => return hsctl::dc_info(p),
        "chip" | "csa" => return ic::dc_info(p),
        "led_rgb" | "led_bar" | "seg7" | "seg7x4" | "ledmatrix" | "lamp" => return leds::dc_info(p),
        _ if board::owns(p) => return board::dc_info(p),
        _ if prot::owns(p) => return prot::dc_info(p),
        k if analog::owns(k) => return analog::dc_info(p),
        k if power2::owns(k) => return power2::dc_info(p),
        k if modules::owns(k) => return modules::dc_info(p),
        k if ctrl::owns(k) => return ctrl::dc_info(p),
        k if placeholder::owns(k) => return placeholder::dc_info(p),
        k if tline::owns(k) => return Some(tline::dc_info(p)),
        _ => return None,
    })
}

/// Ext types and the variants that have real physics (not the supply-only
/// placeholder), for the UI's "symbol only" marking. An empty variant list
/// means the type has no variants (or every variant is modelled the same).
/// `mcu` is listed: without `code` + `pinmap` it is a GPIO chip (`gpio` pin modes).
pub fn capabilities() -> Vec<(&'static str, Vec<&'static str>)> {
    let tv = |kind: &str| -> Vec<&'static str> {
        let mut v: Vec<&'static str> = tables::TABLES.iter().filter(|t| t.0 == kind && t.1 != "*").map(|t| t.1).collect();
        v.dedup();
        v
    };
    let l = |s: &[&'static str]| s.to_vec();
    let mut out: Vec<(&'static str, Vec<&'static str>)> = vec![
        ("relay", l(relay::RELAY_VARIANTS)),
        ("relay_latch", l(relay::LATCH_VARIANTS)),
        ("sw", l(switch::VARIANTS)),
        ("ssr", l(ssr::VARIANTS)),
        ("opto", l(opto::VARIANTS)),
        ("amux", l(amux::VARIANTS)),
        ("fuse", l(thermal::FUSE_VARIANTS)),
        ("pptc", vec![]),
        ("ntc", l(thermal::NTC_VARIANTS)),
        ("ptc", l(thermal::PTC_VARIANTS)),
        ("rtd", l(thermal::RTD_VARIANTS)),
        ("tcouple", l(thermal::TC_VARIANTS)),
        ("xtal", l(osc::XTAL_VARIANTS)),
        ("resonator", l(osc::RES_VARIANTS)),
        ("xo", l(osc::XO_VARIANTS)),
        ("dcmotor", l(motors::DC_VARIANTS)),
        ("stepper", l(motors::STEP_VARIANTS)),
        ("bldc", l(motors::BLDC_VARIANTS)),
        ("solenoid", l(mech::SOL_VARIANTS)),
        ("servo", l(mech::SERVO_VARIANTS)),
        ("encoder", l(mech::ENC_VARIANTS)),
        ("buzzer", l(audio::BUZ_VARIANTS)),
        ("speaker", vec![]),
        ("photodiode", l(sensors::PD_VARIANTS)),
        ("phototr", l(sensors::PT_VARIANTS)),
        ("ldr", vec![]),
        ("solar", vec![]),
        ("hall", l(sensors::HALL_VARIANTS)),
        ("logic", l(digital::LOGIC_VARIANTS)),
        ("gate", l(digital::GATE_BASE)),
        ("lvlshift", l(iface::LS_VARIANTS)),
        ("rs485", vec![]),
        ("can", l(iface::CAN_VARIANTS)),
        ("rs232", l(iface::RS232_VARIANTS)),
        ("isolator", l(iface::ISO_VARIANTS)),
        ("ldo", l(power::LDO_VARIANTS)),
        ("buckic", l(power::BUCK_VARIANTS)),
        ("loadsw", l(power::LSW_VARIANTS)),
        ("hsctl", l(hsctl::HSCTL_VARIANTS)),
        ("ws2812", l(power::WS_VARIANTS)),
        ("csa", l(ic::CSA_VARIANTS)),
        // every chip variant simulates: bus models (memories, RTC, USB-UART, I2C / SPI register devices) and the generic IC box
        ("chip", l(ic::CHIP_VARIANTS)),
        ("led_rgb", l(leds::RGB_VARIANTS)),
        ("led_bar", l(leds::BAR_VARIANTS)),
        ("seg7", vec![]),
        ("seg7x4", vec![]),
        ("ledmatrix", l(leds::MATRIX_VARIANTS)),
        ("lamp", l(leds::LAMP_VARIANTS)),
        ("battery", l(board::BAT_VARIANTS)),
        ("cap", vec!["supercap"]),
        ("conn", l(board::CONN_VARIANTS)),
        ("jumper", l(board::JUMPER_VARIANTS)),
        ("rnet", l(board::RNET_VARIANTS)),
        ("net_tie", vec![]),
        ("strain", vec![]),
        ("ferrite", vec![]),
        ("cap3", vec![]),
        ("cmc", vec![]),
        ("diode", vec!["tvs_bi"]),
        ("bridge", vec![]),
        ("diode2", vec![]),
        ("esd", l(prot::ESD_VARIANTS)),
        ("crd", vec![]),
        ("scr", vec![]),
        ("triac", vec![]),
        ("diac", l(prot::DIAC_VARIANTS)),
        ("mov", vec![]),
        ("gdt", l(prot::GDT_VARIANTS)),
        ("mcu", tv("mcu")),
        ("gatedrv", l(ctrl::GATEDRV_VARIANTS)),
        ("hbridge", l(ctrl::HBRIDGE_VARIANTS)),
        ("supervisor", l(ctrl::SUP_VARIANTS)),
        ("pwmctl", l(ctrl::PWM_VARIANTS)),
        ("ledctl", l(ctrl::LED_VARIANTS)),
        ("chgctl", l(ctrl::CHG_VARIANTS)),
        ("tline", l(tline_geom::SINGLE)),
        ("tline_diff", l(tline_geom::DIFF)),
    ];
    for &k in analog::ANALOG_TYPES.iter().chain(power2::TYPES).chain(modules::TYPES) {
        let v = tv(k);
        out.push((k, v));
    }
    out
}
