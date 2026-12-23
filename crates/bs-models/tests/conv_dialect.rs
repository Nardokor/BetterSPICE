//! Dialect conversions (agent CONV, 2026-10-24): each fixture is the construct that made catalog entries
//! `broken`, reduced to a few lines. The converted deck must run in ngspice-native mode and keep the vendor
//! model's meaning (checked numerically where the construct has a value).

use bs_models::convert::{convert, Converted};
use bs_models::deck::closure;
use bs_models::ng::{run, Mode, Plot};
use bs_models::Library;
use std::path::Path;
use std::time::Duration;

fn conv(text: &str, root: &str) -> Converted {
    let mut lib = Library::new();
    lib.load_text(Path::new("mem/t.lib"), text);
    let r = lib.find(root).unwrap_or_else(|| panic!("{root} not parsed: {:?}", lib.diags));
    let d = closure(&lib, r);
    let dialect = lib.files[0].features.dialect();
    convert(&lib, &d, dialect)
}

/// Run the converted deck plus `bench` lines (instances, sources, analysis) natively.
fn ngrun(c: &Converted, bench: &[&str]) -> Plot {
    assert!(c.unsupported().is_none(), "{:?}", c.diags);
    let mut lines = vec!["* conv fixture".to_string()];
    lines.extend(c.deck.lines.iter().cloned());
    lines.extend(bench.iter().map(|s| s.to_string()));
    lines.push(".end".into());
    run(&lines, Mode::Native, Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e:?}\n{}", lines.join("\n")))
}

fn v(p: &Plot, n: &str) -> f64 {
    p.get(n).unwrap_or_else(|| panic!("{n}: {:?}", p.v.keys()))[0]
}

/// PSpice `TEMP` in `.model` parameters, R values and V sources (Fairchild / Vishay MOSFET cards, Vishay
/// thermal RC networks `V_V3 N1 0 {TEMP}`): about 220 entries failed with "Undefined parameter [temp]".
#[test]
fn pspice_temp_keeps_its_temperature_dependence() {
    let c = conv(
        ".SUBCKT TT a b c\nV_V3 a 0 {TEMP}\nR1 a 0 1k\nR2 b 0 {1k*(1+0.01*TEMP)}\nM1 c c 0 0 NM\n.MODEL NM NMOS(LEVEL=3 VTO={-0.002*TEMP+1.054} KP={2.5})\n.ENDS\n",
        "TT",
    );
    let t = c.deck.text();
    assert!(t.contains("BV_V3 a 0 V=temper"), "{t}");
    assert!(t.contains("vto={-0.002*temper+1.054}"), "{t}");
    bs_ngspice::require_ngspice!();
    for (temp, want_r) in [(27.0, 1270.0), (100.0, 2000.0)] {
        let tl = format!(".temp {temp}");
        let p = ngrun(&c, &[&tl, "X1 a b c TT", "I1 0 b 1m", "I2 0 c 1m", ".op"]);
        assert!((v(&p, "v(a)") - temp).abs() < 1e-9, "V = TEMP at {temp}: {}", v(&p, "v(a)"));
        assert!((v(&p, "v(b)") - want_r * 1e-3).abs() < 1e-9, "R(TEMP) at {temp}: {}", v(&p, "v(b)"));
    }
}

/// ngspice cannot instantiate a parameterised subcircuit whose name has `-`, `.` or `/` (Siemens / EPCOS SIOV
/// varistors `S20K175/SIE`, about 1,000 entries: "unknown subckt: xdut bsp0 bsp1 s20k175/sie 0").
#[test]
fn parameterised_subckt_names_with_punctuation_are_renamed() {
    let c = conv(
        ".SUBCKT SIOV 1 2 PARAMS: T=1 R=1k\nR1 1 2 {R*T}\n.ENDS\n.SUBCKT S20K175/SIE 1 2 PARAMS: TOL=0\nX1 1 2 SIOV-B PARAMS: T={1+TOL/100} R=2k\n.ENDS\n.SUBCKT SIOV-B 1 2 PARAMS: T=1 R=1k\nX1 1 2 SIOV PARAMS: T={T} R={R}\n.ENDS\n",
        "S20K175/SIE",
    );
    let t = c.deck.text();
    assert!(t.contains(".subckt S20K175_SIE_p 1 2"), "{t}");
    assert!(t.contains(".subckt S20K175/SIE 1 2\nX_S20K175_SIE_p_w 1 2 S20K175_SIE_p\n.ends"), "{t}");
    assert!(t.contains("SIOV_B_p"), "nested reference renamed: {t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["XDUT n 0 S20K175/SIE", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 2.0).abs() < 1e-9, "{}", v(&p, "v(n)"));
    // a body `.param` makes it parameterised as well (Würth MLCCs)
    let w = conv(".subckt 0402X5R_2-2uF_8850 1 2\n.param Rs=2k\nR1 1 2 {Rs}\n.ends\n", "0402X5R_2-2uF_8850");
    let p = ngrun(&w, &["XDUT n 0 0402X5R_2-2uF_8850", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 2.0).abs() < 1e-9, "{}", w.deck.text());
}

/// TI `.PARAM name value` without `=` (CSD MOSFETs), `TC=a,b` on capacitors (INA301), `POLY(1)` with a single
/// coefficient (ST TSV61x: "Too few values for parameter 'coef'").
#[test]
fn ti_param_without_equals_capacitor_tc_and_single_coefficient_poly() {
    let c = conv(
        ".SUBCKT TIP a b c\n.PARAM  pwidthP 0.8\n.PARAM  perimP  {2.1*pwidthP}\nR1 a 0 {perimP*1k}\nC_C1 a 0 75p TC=0,0\nE_SAT b 0 POLY(1) a 0 0\nR2 b 0 1k\nE_LIN c 0 POLY(1) a 0 0.5 2\nR3 c 0 1k\n.ENDS\n",
        "TIP",
    );
    let t = c.deck.text();
    assert!(t.contains(".param pwidthP=0.8"), "{t}");
    assert!(t.contains("tc1=0 tc2=0"), "{t}");
    assert!(t.contains("POLY(1) a 0 0 0"), "{t}");
    assert!(t.contains("POLY(1) a 0 0.5 2\n"), "two coefficients unchanged: {t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c TIP", "I1 0 a 1m", ".op"]);
    assert!((v(&p, "v(a)") - 1.68).abs() < 1e-9, "{}", v(&p, "v(a)"));
    assert!(v(&p, "v(b)").abs() < 1e-12, "{}", v(&p, "v(b)"));
    assert!((v(&p, "v(c)") - (0.5 + 2.0 * 1.68)).abs() < 1e-9, "{}", v(&p, "v(c)"));
}

/// Lookup tables: ngspice's pwl() extrapolates and takes only literal points; LTspice table() and PSpice TABLE
/// hold the end values. 4-node LTspice `G ... nc+ nc- table(...)` and PSpice `TABLE={((-l),(l),0,0,(l),(l))}`.
#[test]
fn tables_clamp_and_take_expressions() {
    let c = conv(
        ".subckt TB in o1 o2 o3 o4 params: lim=2\n.func f(x) {2*x}\nB1 o1 0 V=table(V(in), 0, 0, 1, 1, 2, 3)\nB2 o2 0 V=table(V(in), 0, 0, 2, f(lim))\nG3 0 o3 in 0 table(0 0 10 {lim*5})\nR3 o3 0 1\nGout 0 o4 in 0 TABLE={((-lim),(-lim),0,0,(lim),(lim))}\nR4 o4 0 1\n.ends\n",
        "TB",
    );
    let t = c.deck.text();
    assert!(t.contains("pwl(min(max(V(in), 0), 2), 0, 0, 1, 1, 2, 3)"), "{t}");
    bs_ngspice::require_ngspice!();
    for (vin, o1, o2, o3, o4) in [(5.0, 3.0, 4.0, 5.0, 2.0), (1.0, 1.0, 2.0, 1.0, 1.0), (-1.0, 0.0, 0.0, 0.0, -1.0)] {
        let src = format!("VIN in 0 {vin}");
        let p = ngrun(&c, &[&src, "X1 in o1 o2 o3 o4 TB", ".op"]);
        for (n, want) in [("v(o1)", o1), ("v(o2)", o2), ("v(o3)", o3), ("v(o4)", o4)] {
            assert!((v(&p, n) - want).abs() < 1e-9, "{n} at {vin}: {} (want {want})\n{t}", v(&p, n));
        }
    }
}

/// LTspice charge / flux forms (`C Q=f(x)` Würth MLCCs, `L flux=f(x)` Vishay IHLP): a linear charge must behave
/// like the plain capacitor / inductor in AC (RC and RL corners at 1/(2π·1k·1µ) and 1k/(2π·1m)).
#[test]
fn ltspice_charge_and_flux_forms() {
    let c = conv(".subckt QC a\nC1 a 0 Q=1u*x\n.ends\n.subckt FL a\nL1 a 0 flux=1m*27*tanh(x/27) Rser=1m\n.ends\n", "QC");
    let t = c.deck.text();
    assert!(t.contains("BC1_q C1_q 0 V=1u*V(a,0)") && t.contains("FC1 a 0 VC1_s 1"), "{t}");
    let l = conv(".subckt FL a\nL1 a 0 flux=1m*27*tanh(x/27) Rser=1m\n.ends\n", "FL");
    assert!(l.deck.text().contains("I(VL1_i)"), "{}", l.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["V1 in 0 DC 0 AC 1", "R1 in a 1k", "X1 a QC", ".ac lin 1 159.15494 159.15494"]);
    let z = p.cget("v(a)").unwrap()[0];
    assert!((z.0.hypot(z.1) - 0.5f64.sqrt()).abs() < 1e-4, "RC corner {z:?}");
    let p = ngrun(&l, &["V1 in 0 DC 1 AC 1", "R1 in a 1k", "X1 a FL", ".ac lin 1 159154.94 159154.94"]);
    let z = p.cget("v(a)").unwrap()[0];
    assert!((z.0.hypot(z.1) - 0.5f64.sqrt()).abs() < 1e-3, "RL corner {z:?}");
}

/// ngspice 47 reads a positional diode area as the model (optional thermal node), a signed BJT area `+1.60e+02`
/// as the model, numeric `.model` names (`40236`) as nodes, and has no MOS LEVEL=7 (PSpice BSIM3v3).
#[test]
fn positional_areas_numeric_model_names_and_mos_level_7() {
    let c = conv(".subckt DA a b c\nD60 a 0 DN1 1000\nQ13 b b 0 0 QN +1.60e+02 OFF\nM1 c c 0 0 NM W=10u L=1u\n.model DN1 D(is=1E-16)\n.model QN NPN(is=1e-16)\n.model NM NMOS(level=7 version=3.2)\n.ends\n", "DA");
    let t = c.deck.text();
    assert!(t.contains("D60 a 0 DN1 area=1e3") &&t.contains("QN area=160 OFF") && t.to_ascii_lowercase().contains("level=49"), "{t}");
    let n = conv(".model 40236 NPN(is=69.28E-18 bf=308.6)\n", "40236");
    assert_eq!(n.native_name("40236"), "m_40236");
    assert!(n.deck.text().contains(".model m_40236 NPN("), "{}", n.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c DA", "I1 0 a 1m", "I2 0 b 1m", "I3 0 c 10u", ".op"]);
    // 1 mA into area 1000 x 1e-16 A: Vf = Vt ln(1e-3/1e-13)
    assert!((v(&p, "v(a)") - 0.025865 * (1e10f64).ln()).abs() < 2e-3, "{}", v(&p, "v(a)"));
    // diode-connected BJT of area 160: Vbe = Vt ln(1 mA / (160 x 1e-16 A))
    assert!((v(&p, "v(b)") - 0.025865 * (1e-3f64 / 1.6e-14).ln()).abs() < 3e-3 && v(&p, "v(c)") > 0.1, "{} {}", v(&p, "v(b)"), v(&p, "v(c)"));
    let p = ngrun(&n, &["QDUT c b 0 m_40236", "VC c 0 2", "VB b 0 0.7", ".op"]);
    assert!(p.get("i(vc)").is_some());
}

/// R value before its model (`RE 13 20 .78 RMODE`), HSPICE MOS nrg/nrb, LTspice G vto/dir and max/min limits.
#[test]
fn r_model_order_mos_nrg_and_ltspice_source_limits() {
    let c = conv(
        ".subckt RM a b c d\nRE a 0 .78 RMODE\n.model RMODE R(tc1=.6M)\nG7 b 0 b 0 1m vto=1 dir=1\nR2 b 0 1G\ng0 c 0 poly(1) c 0 0 1m max=3m min=-1m\nR3 c 0 1G\nM1 d d 0 0 NM l=1u w=10u nrg=25 nrb=35\n.model NM NMOS(level=1 vto=1 kp=1m)\n.ends\n",
        "RM",
    );
    let t = c.deck.text();
    assert!(t.contains("RE a 0 RMODE .78") && !t.contains("nrg") && t.contains("BG7 b 0 I="), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c d RM", "I1 0 a 1", "I2 0 b 10m", "I3 0 c 10", "I4 0 d 1m", ".op"]);
    assert!((v(&p, "v(a)") - 0.78).abs() < 1e-9, "{}", v(&p, "v(a)"));
    // 10 mA into a 1 mS conductance that starts at 1 V: 1 V + 10 V
    assert!((v(&p, "v(b)") - 11.0).abs() < 1e-3, "{}", v(&p, "v(b)"));
    // the poly current is limited to 3 mA, the rest flows in 1 GΩ
    assert!(v(&p, "v(c)") > 1e9, "{}", v(&p, "v(c)"));
}

/// `.param` expressions with spaces (ADI op-amps), tables in `.param` (numparam has no pwl), LTspice `tbl()`,
/// `boltz` / `echarge`, and the vendor typo `LEVEL= TNOM=27` on a diode card.
#[test]
fn param_spaces_param_tables_constants_and_empty_model_params() {
    let c = conv(
        ".subckt PS a b c d\n.param al=1.0e-3 po=150k ze=700k R1=1.0/(al*(ze/po - 1.0))\n.param m={table(2, 0,0, 4,8)}\n.param vt={boltz*(27+273.15)/echarge}\nR1 a 0 {R1}\nR2 b 0 {m*1k}\nR3 c 0 {vt*1k}\nD1 d 0 DS\n.model DS D(LEVEL= TNOM=27 is=1e-14)\n.ends\n",
        "PS",
    );
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c d PS", "I1 0 a 1m", "I2 0 b 1m", "I3 0 c 1m", "I4 0 d 1m", ".op"]);
    assert!((v(&p, "v(a)") - 1e-3 / (1e-3 * (700.0 / 150.0 - 1.0))).abs() < 1e-9, "{}\n{}", v(&p, "v(a)"), c.deck.text());
    assert!((v(&p, "v(b)") - 4.0).abs() < 1e-9, "{}", v(&p, "v(b)"));
    assert!((v(&p, "v(c)") - 0.025865).abs() < 1e-5, "{}", v(&p, "v(c)"));
    assert!(v(&p, "v(d)") > 0.5 && v(&p, "v(d)") < 0.8, "{}", v(&p, "v(d)"));
}

/// `LAPLACE {V(3,B)/Rxa} = {1/sqrt(s/(2*pi))}` (EPCOS SIMID skin-effect term): pole-ladder approximation of
/// 1/sqrt(s), checked in AC against the exact value at 1 kHz and 10 MHz; the full SIMID model also runs at DC.
#[test]
fn inverse_sqrt_s_laplace() {
    let c = conv(".subckt SQ 3 B params: Rxa=1\nGRxa 3 B LAPLACE {V(3,B)*(1/Rxa)} = {1/sqrt(s/(2*3.14159))}\n.ends\n", "SQ");
    bs_ngspice::require_ngspice!();
    // current source 1 A AC into the element: V = 1/Y = Rxa·sqrt(s/2π)
    for f in [1e3, 1e7] {
        let ac = format!(".ac lin 1 {f} {f}");
        let p = ngrun(&c, &["I1 0 n DC 0 AC 1", "X1 n 0 SQ", "R1 n 0 1e12", &ac]);
        let z = p.cget("v(n)").unwrap()[0];
        let w = 2.0 * std::f64::consts::PI * f;
        let want = (w / (2.0 * 3.14159)).sqrt(); // |sqrt(jw/2π)|
        assert!((z.0.hypot(z.1) / want - 1.0).abs() < 2e-3, "{f}: {z:?} vs {want}");
        assert!((z.1.atan2(z.0).to_degrees() - 45.0).abs() < 0.2, "{f}: phase {z:?}");
    }
    let simid = conv(".subckt SIMID_BASE3 A B PARAMS: L1a=1.e-12 R1a=1.e-12 Rxa=1.e-12 C1a=1.e-12 Rpa=1.e15\nL1a A 2 {L1a}\nR1a 2 3 {R1a}\nGRxa 3 B LAPLACE {V(3,B)*(1/Rxa)} {1/sqrt(s/(2*3.14159))}\nC1a A B {C1a}\nRpa A B {Rpa}\n.ends\n.subckt B82498-A3120-K A B PARAMS: L1=12.0000n R1=160.0000m Rx=1.0000f C1=2.6088p Rp=18.8470k\nX1 A B SIMID_BASE3 PARAMS: L1a={L1} R1a={R1} Rxa={Rx} C1a={C1} Rpa={Rp}\n.ends\n", "B82498-A3120-K");
    let p = ngrun(&simid, &["I1 0 n 1", "XL n 0 B82498-A3120-K", ".op"]);
    assert!((v(&p, "v(n)") - 0.16).abs() < 1e-3, "DC: R1 = 0.16 Ω: {}", v(&p, "v(n)"));
}

/// LTspice `idt(x, ic)`, PSpice `SDT(x)` and `delay(x, td)` inside behavioural sources.
#[test]
fn integrators_and_delays_in_behavioural_sources() {
    let c = conv(".subckt ID in o1 o2 o3 params: k=2\nB1 o1 0 V=idt(k*V(in), 0.5)\nE2 o2 0 VALUE={SDT(V(in))}\nB3 o3 0 V=delay(V(in), 1m)\n.ends\n", "ID");
    assert!(c.unsupported().is_none(), "{:?}", c.diags);
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["V1 in 0 PWL(0 0 1u 1 10 1)", "X1 in o1 o2 o3 ID", ".tran 10u 3m 0 10u"]);
    let t = &p.x;
    let at = |n: &str, tt: f64| {
        let ys = p.get(n).unwrap();
        let i = t.iter().position(|x| *x >= tt).unwrap();
        ys[i]
    };
    // idt: 0.5 + 2·t, sdt: t (input 1 V after 1 µs), delay: 0 before 1 ms and 1 after
    assert!((at("v(o1)", 2e-3) - (0.5 + 2.0 * 2e-3)).abs() < 1e-5, "{}", at("v(o1)", 2e-3));
    assert!((at("v(o2)", 2e-3) - 2e-3).abs() < 1e-5, "{}", at("v(o2)", 2e-3));
    assert!(at("v(o3)", 0.9e-3).abs() < 1e-6 && (at("v(o3)", 1.5e-3) - 1.0).abs() < 1e-6, "{} {}", at("v(o3)", 0.9e-3), at("v(o3)", 1.5e-3));
}

/// Small LTspice / PSpice / Micro-Cap forms: `.backanno`, `.IC V(n )`, a 3-terminal MOSFET on an NMOS card,
/// duplicate element names, `I n+ n- tbl(v i ...)`, `R ... TC a b`, `R ... inf`, the 4-node `laplace(H)`, an
/// `A` element on a VSWITCH model.
#[test]
fn small_dialect_forms() {
    let c = conv(
        ".subckt SF a b c d e f\n.backanno\nM1 a a 0 NM\n.model NM NMOS(level=1 vto=1 kp=1m)\nR1 b 0 1k\nR1 b 0 1k\nICC c 0 tbl(0 0 2 180u 100v 185u)\nR3 d 0 1 TC 0 0\nR4 d 0 inf\nE1 e 0 d 0 laplace(2/(1+s*1u))\nAS1a f 0 d 0 SMOD\n.model SMOD VSWITCH(RON=1 ROFF=1MEG VON=0.5 VOFF=0.4)\n.ic V(a )=0\n.ends\n",
        "SF",
    );
    let t = c.deck.text();
    assert!(!t.lines().any(|l| l.trim() == ".backanno") && t.contains("M1 a a 0 0 NM") && t.contains("R1_dup2") && t.contains(".ic V(a)=0"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c d e f SF", "I1 0 a 1m", "I2 0 b 1m", "V3 c 0 1", "I4 0 d 1", "I6 0 f 1m", ".op"]);
    // M1 diode-connected at 1 mA: Vgs = 1 + sqrt(2·1m/1m) = 2.414
    assert!((v(&p, "v(a)") - (1.0 + 2f64.sqrt())).abs() < 1e-3, "{}", v(&p, "v(a)"));
    assert!((v(&p, "v(b)") - 0.5).abs() < 1e-9, "two 1k in parallel: {}", v(&p, "v(b)"));
    assert!((p.get("i(v3)").unwrap()[0] + 90e-6).abs() < 1e-9, "tbl current at 1 V: {:?}", p.get("i(v3)"));
    assert!((v(&p, "v(d)") - 1.0).abs() < 1e-6 && (v(&p, "v(e)") - 2.0).abs() < 1e-6, "{} {}", v(&p, "v(d)"), v(&p, "v(e)"));
    // switch on (V(d) = 1 V > VON): 1 mA into RON = 1 Ω
    assert!((v(&p, "v(f)") - 1e-3).abs() < 1e-5, "{}", v(&p, "v(f)"));
}

/// Regressions found on a sample of 3,145 `converted` entries: B-sources keep `{p}` groups, a behavioural R
/// value `R={R0}/V(ion)**0.75` stays as written, TABLE pairs written without spaces `(0, 0)(1,2m)`, XSPICE
/// `[ ... ]` arrays keep their braces, an IND model named like its inductor.
#[test]
fn converted_entries_regressions() {
    let c = conv(
        ".subckt RG a b c d params: gx=2 r0=1k\nB1 a 0 I=-{gx}*1m+0*{gx}\nR_ion b 0 R={R0}/max(V(b),1)**0\nG60 0 c TABLE { V(a,0) } ((0, 0)(10,10m))\nRc c 0 1\nL_L2 d 0 L_L2 1u\n.model L_L2 IND L=2\nRd d 0 1\n.ends\n",
        "RG",
    );
    let t = c.deck.text();
    assert!(t.contains("{gx}") && t.contains("R={R0}/max(V(b),1)**0") && t.contains("BG60"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c d RG", "Ra a 0 1k", "I2 0 b 1m", "I4 0 d 1", ".tran 1u 10u"]);
    let last = |n: &str| *p.get(n).unwrap().last().unwrap();
    assert!((last("v(a)") - 2.0).abs() < 1e-6 && (last("v(b)") - 1.0).abs() < 1e-6 && (last("v(c)") - 2e-3).abs() < 1e-6, "{} {} {}", last("v(a)"), last("v(b)"), last("v(c)"));
    // the inductor (L=1u·2) is a short at the end of the run
    assert!(last("v(d)").abs() < 1e-6 && t.contains("L_L2 d 0 {(1u)*(2)}"), "{}\n{t}", last("v(d)"));
}

/// A SIMetrix parameter group glued to the subcircuit name (`XS1a 24 12 13 8 PSW2{RON=1e-5 ...}`, Harris power
/// MOSFETs in KiCad spice_complete).
#[test]
fn brace_group_glued_to_subckt_name() {
    let c = conv(".subckt PSW2 1 2 3 4 params: ron=1 roff=1meg von=1 voff=0\nR1 1 2 {ron}\n.ends\n.subckt H a b\nXS1a a 0 b 0 PSW2{RON=5 ROFF=0.1 VON=-2.48 VOFF=-0.48}\n.ends\n", "H");
    assert!(c.deck.text().contains("XS1a a 0 b 0 PSW2 RON=5"), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b H", "I1 0 a 1m", "Rb b 0 1", ".op"]);
    assert!((v(&p, "v(a)") - 5e-3).abs() < 1e-9, "{}", v(&p, "v(a)"));
}

/// Braced positional diode area (TI ESD cells), `x**0.76` at x = 0 (photo-resistor models), sky130 cells
/// (L / W in microns: `.option scale=1e-6`), `sqrt` of a tiny negative number.
#[test]
fn area_expressions_fractional_powers_sky130_scale() {
    let c = conv(".subckt ES a b c params: area=2\nD_DESD a 0 model22 {area}\n.model model22 D(is=1e-14)\nB1 b 0 I=V(b,0)*V(c)**0.76/1k+1e-3*sqrt(-1e-12)\nRc c 0 1\n.ends\n", "ES");
    let t = c.deck.text();
    assert!(t.contains("area={area}") && t.contains("pow(max(V(c), 1e-30), 0.76)") && t.contains("sqrt(max("), "{t}");
    let s = conv(".subckt sky130_fd_pr__nfet_01v8 d g s b params: l=1 w=1\nM1 d g s b nm l={l} w={w}\n.model nm NMOS(level=1)\n.ends\n", "sky130_fd_pr__nfet_01v8");
    assert!(s.deck.lines[0] == ".option scale=1e-6", "{}", s.deck.text());
    let m = conv(".subckt sky130_fd_pr__nfet_01v8 d g s b params: l=1e-6 w=1e-6\nM1 d g s b nm l={l} w={w}\n.model nm NMOS(level=1)\n.ends\n", "sky130_fd_pr__nfet_01v8");
    assert!(m.deck.lines[0] != ".option scale=1e-6", "copies in metres keep their units: {}", m.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c ES", "I1 0 a 1m", "Ib 0 b 1m", ".op"]);
    assert!(v(&p, "v(a)") > 0.5 && v(&p, "v(b)").is_finite(), "{} {}", v(&p, "v(a)"), v(&p, "v(b)"));
}

/// `.END` inside a subcircuit (Diodes Inc. zeners: "Mismatch of .subckt ... .ends statements").
#[test]
fn end_inside_subckt() {
    let c = conv(".SUBCKT BZT 1 2\nD1 1 2 DF\n.MODEL DF D(IS=1e-14)\n.END\n.ENDS\n", "BZT");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a 0 BZT", "I1 0 a 1m", ".op"]);
    assert!(v(&p, "v(a)") > 0.5, "{}", c.deck.text());
}

/// LTspice VARISTOR A-device (approximate): clamps above the breakdown set by its first two pins.
#[test]
fn ltspice_varistor() {
    let c = conv(".subckt VR o\nVb b 0 5\nA2 b 0 o o o o o 0 VARISTOR\n.ends\n", "VR");
    assert!(c.unsupported().is_none(), "{:?}", c.diags);
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 o VR", "I1 0 o 1", ".op"]);
    assert!((v(&p, "v(o)") - 6.0).abs() < 1e-6, "{}", v(&p, "v(o)"));
}

/// A subcircuit defined inside another one keeps its body in the extracted deck (Micro-Cap Rohm BD47xx: the
/// nested `comp1` / `comp2` came out empty, the voltage detectors then had floating nodes).
#[test]
fn nested_subckt_bodies_are_kept() {
    let c = conv(".subckt OUTER a b\n* c\n.subckt inner 1 2\n.model DZ D(Is=1n)\nR1 1 2 1k\nD1 1 2 DZ\n.ends inner\n*$\nX1 a b inner\n.ends\n", "OUTER");
    let t = c.deck.text();
    assert!(t.contains("R1 1 2 1k") && t.contains("D1 1 2 DZ"), "{t}");
    assert_eq!(t.matches(".subckt inner").count(), 1, "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a 0 OUTER", "I1 0 a 1u", ".op"]);
    assert!(v(&p, "v(a)") > 1e-4 && v(&p, "v(a)") < 2e-3, "{}", v(&p, "v(a)"));
}

/// Monte-Carlo functions take their nominal value: LTspice mc(470, tol) (EPCOS PTCs), gauss(3) (sky130
/// mismatch parameters), HSPICE agauss(nom, var, sigma).
#[test]
fn monte_carlo_functions_are_nominal() {
    let c = conv(".subckt MC a params: tol=0.1\n.param m1={0 + (1/3)*gauss(3)} r0={agauss(1k, 10, 3)}\nR1 a 0 {mc(470,tol)+m1+r0}\n.ends\n", "MC");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a MC", "I1 0 a 1m", ".op"]);
    assert!((v(&p, "v(a)") - 1.47).abs() < 1e-12, "{}\n{}", v(&p, "v(a)"), c.deck.text());
}

/// LTspice passes undeclared instance parameters into a subcircuit (Koren tube models: `.subckt Triodo 1 2 3`
/// using `{MU}`, "Mismatch: 0 formal but 9 actual params").
#[test]
fn undeclared_instance_params_are_declared() {
    let c = conv(".subckt Tri 1 2\nR1 1 2 {MU*1k}\n.ends\n.subckt T12 1 2\nX1 1 2 Tri MU=60\n.ends\n", "T12");
    let t = c.deck.text();
    assert!(t.to_ascii_lowercase().contains(".subckt tri 1 2 params: mu=60"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 T12", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 60.0).abs() < 1e-9, "{}", v(&p, "v(n)"));
}

/// Parameters named like numparam functions (`var`, the avalanche BJT macros), `$G_` / `$N_` PSpice node
/// names (ngspice reads `$` as a comment: "too few nodes: c59"), nested braces (Nexperia 74HC: "Syntax error:
/// letter [{]") and numbers with a trailing point (`x3=-0.85.`).
#[test]
fn reserved_names_dollar_nodes_nested_braces_trailing_points() {
    let c = conv(
        ".subckt SUBA 1\nR1 1 $G_VCC 1k\n.ends\n.subckt AV a b c params: speed=2\n.param var=20 x3=-0.5.\nR1 a 0 {1k*(1+var/20)}\nX1 b SUBA\nV1 $G_VCC 0 1\nR2 c $N_0001 {1k*({speed}+1)*{speed}}\nR3 $N_0001 0 1k\n.ends\n",
        "AV",
    );
    let t = c.deck.text();
    assert!(t.contains("var_p=20") && t.contains("var_p/20") && t.contains("x3=-0.5\n"), "{t}");
    assert!(t.contains(".global dlr_G_VCC") && t.contains("dlr_N_0001"), "{t}");
    assert!(t.contains("{1k*((speed)+1)*(speed)}"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b c AV", "I1 0 a 1m", "I2 0 b 1m", "I3 0 c 1m", ".op"]);
    assert!((v(&p, "v(a)") - 2.0).abs() < 1e-9, "{}", v(&p, "v(a)"));
    assert!((v(&p, "v(b)") - 2.0).abs() < 1e-9, "global net through SUBA: {}", v(&p, "v(b)"));
    assert!((v(&p, "v(c)") - 7.0).abs() < 1e-9, "{}", v(&p, "v(c)"));
}

/// ngspice ties a subcircuit pin called GND to node 0: every one in its native mode, the one of a subcircuit inside the
/// model in ltpsa mode. In both texts it stays a pin: a part on a raised ground sees the voltage across itself.
#[test]
fn a_gnd_pin_stays_a_pin() {
    let text = ".subckt REG IN OUT GND params: GNDR=1k\nE1 OUT GND VALUE={0.5*V(IN,GND)}\nR1 IN GND {GNDR}\nX1 IN GND LD\n.ends\n.subckt LD A GND\nR1 A GND 1k\n.ends\n";
    let c = conv(text, "REG");
    let t = c.deck.text().to_ascii_lowercase();
    assert!(t.contains(".subckt reg in out gnd_loc") && t.contains("v(in,gnd_loc)") && t.contains("gndr=1k") && t.contains("x1 in gnd_loc ld"), "{t}");
    bs_ngspice::require_ngspice!();
    let bench = ["X1 a o g REG", "V1 a 0 10", "Rg g 0 500", "Ro o 0 1meg", ".op"];
    // 1k || 1k on 500 Ohm: the part's ground sits at 5 V
    let ok = |p: &Plot, what: &str| assert!((v(p, "v(g)") - 5.0).abs() < 0.02 && (v(p, "v(o)") - 7.5).abs() < 0.02, "{what}: {} {}", v(p, "v(g)"), v(p, "v(o)"));
    ok(&ngrun(&c, &bench), "converted");
    // the vendor's own text, as Simulate runs it
    let mut lib = Library::new();
    lib.load_text(Path::new("mem/t.lib"), text);
    let r = lib.find("REG").unwrap();
    let mut lines = vec!["* raw".to_string()];
    lines.extend(closure(&lib, r).lines);
    lines.extend(bench.iter().map(|s| s.to_string()));
    lines.push(".end".into());
    ok(&run(&lines, Mode::Ltpsa, Duration::from_secs(20)).unwrap(), "raw");
}

/// Two power blocks, each with a model named like its type and other values in it (TI CSD86330Q3D): the second one was
/// renamed together with its type, "can't find model 'nmos_n2'".
#[test]
fn a_model_named_like_its_type_keeps_the_type() {
    let c = conv(
        ".SUBCKT BLK d g s\nX1 d g m N1\nX2 m g s N2\n.ENDS\n.SUBCKT N1 d g s\nM1 d g s s NMOS W=1 L=1\n.MODEL NMOS NMOS (LEVEL=1 VTO=1 KP=10)\n.ENDS\n.SUBCKT N2 d g s\nM1 d g s s NMOS W=1 L=1\n.MODEL NMOS NMOS (LEVEL=1 VTO=2 KP=10)\n.ENDS\n",
        "BLK",
    );
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["VD d 0 5", "VG g 0 10", "VS s 0 0", "X1 d g s BLK", ".op"]);
    assert!(v(&p, "i(vd)") < -10.0, "{}", v(&p, "i(vd)"));
}

/// Values PSpice reads and ngspice refuses: a second exponent, a tolerance in its own parentheses, a second temperature
/// coefficient in parentheses.
#[test]
fn odd_values_load_with_their_meaning() {
    let c = conv(
        ".SUBCKT ODD a b c\nR1 a 0 RM 1k\n.MODEL RM RES (TC1=1.42e-3e-3 TC2=0)\nR2 b 0 1k TC= 1.0E-03 (2.0E-05) \nM1 c c 0 0 NM\n.MODEL NM NMOS (LEVEL=1\n+ (VTO=1.6 LOT=0.16)\n+ (KP=2 DEV=10%))\n.ENDS\n",
        "ODD",
    );
    let t = c.deck.text().to_ascii_lowercase();
    assert!(!t.contains("lot") && !t.contains("dev"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &[".temp 127", "X1 a b c ODD", "I1 0 a 1m", "I2 0 b 1m", "I3 0 c 0", ".op"]);
    assert!((v(&p, "v(a)") - 1.142).abs() < 1e-6, "{}", v(&p, "v(a)"));
    assert!((v(&p, "v(b)") - (1.0 + 0.1 + 0.2)).abs() < 1e-6, "{}", v(&p, "v(b)"));
}

/// A `+` stuck to a number of a model card is the start of a continuation line that lost its line break.
#[test]
fn a_model_card_with_a_lost_line_break_loads() {
    let c = conv(".SUBCKT DUAL 1 2 3\nD1 1 2 DX\nD2 3 2 DX\n.MODEL DX D(IS=1E-6 N=2 RS=0 IKF=1000+ EG=1.11 XTI=3)\n.PARAM B=2\n.PARAM A={1+ B}\nR1 2 0 {A}\n.ENDS\n", "DUAL");
    let t = c.deck.text().to_ascii_lowercase();
    assert!(!t.contains("1000+"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a k a DUAL", "V1 a 0 2", ".op"]);
    let (d, i) = (2.0 - v(&p, "v(k)"), v(&p, "v(k)") / 3.0);
    assert!((d - 2.0 * 0.025864 * (i / 2e-6).ln()).abs() < 2e-3, "{d} V at {i} A");
}

/// PSpice names the arc tangent ATAN and ARCTAN; ngspice stopped on the second.
#[test]
fn arctan_is_atan() {
    let c = conv(".SUBCKT ARC a PARAMS: K=1\n.PARAM W={2*ARCTAN(K)}\nE1 a 0 VALUE={W+ARCTAN(V(b))}\nV1 b 0 1\n.ENDS\n", "ARC");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a ARC", "R1 a 0 1k", ".op"]);
    assert!((v(&p, "v(a)") - 3.0 * 1f64.atan()).abs() < 1e-6, "{}", v(&p, "v(a)"));
}
