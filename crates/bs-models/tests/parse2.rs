//! Parse / conversion fixes for catalog entries whose converted deck ngspice still rejected (agent PARSE2,
//! 2026-10-24). Each fixture is the construct reduced to a few lines; the converted deck must run natively and give
//! the vendor model's value.

use bs_models::convert::{convert, Converted};
use bs_models::deck::{closure, closure_full};
use bs_models::ng::{run, Mode, Plot};
use bs_models::parse::{DefRef, Library};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn conv_at(path: &str, text: &str, root: &str) -> Converted {
    let mut lib = Library::new();
    lib.load_text(Path::new(path), text);
    let r = lib.find(root).unwrap_or_else(|| panic!("{root} not parsed: {:?}", lib.diags));
    let d = closure(&lib, r);
    let dialect = lib.files[0].features.dialect();
    convert(&lib, &d, dialect)
}

fn conv(text: &str, root: &str) -> Converted {
    conv_at("mem/t.lib", text, root)
}

fn ngrun(c: &Converted, bench: &[&str]) -> Plot {
    assert!(c.unsupported().is_none(), "{:?}", c.diags);
    let mut lines = vec!["* parse2 fixture".to_string()];
    lines.extend(c.deck.lines.iter().cloned());
    lines.extend(bench.iter().map(|s| s.to_string()));
    lines.push(".end".into());
    run(&lines, Mode::Native, Duration::from_secs(20)).unwrap_or_else(|e| panic!("{e:?}\n{}", lines.join("\n")))
}

fn v(p: &Plot, n: &str) -> f64 {
    p.get(n).unwrap_or_else(|| panic!("{n}: {:?}", p.v.keys()))[0]
}

fn write(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

/// Electret microphone (emic.sub, 100+ catalog entries): a header parameter value ending in `))` lost its last
/// parenthesis (`parse_params` trimmed it), unbraced header expressions (`wo=2*pi*fo`) and `{{P}*{S}}` (two inner
/// groups in one) came out as `{(P}*{S)}`.
#[test]
fn header_expressions_keep_their_parentheses_and_nested_groups_flatten() {
    let c = conv(
        ".subckt T1 a b params: fo=1k wo=2*pi*fo eps=2 S=3 Xo=1 d=1 epsR=2\n+ Cap=eps*S/(Xo+(d/epsR))\nR1 a b {Cap}\nV1 x 0 sine(0 {{wo}*{S}} 1k)\nR2 x 0 1\n.ends\n",
        "T1",
    );
    let t = c.deck.text();
    assert!(t.contains("{(wo)*(S)}"), "{t}");
    assert!(t.contains("cap={eps*S/(Xo+(d/epsR))}"), "{t}");
    assert!(t.contains("wo={2*3.141592653589793*fo}"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 T1", "I1 0 n 1", ".op"]);
    assert!((v(&p, "v(n)") - 4.0).abs() < 1e-9, "{}", v(&p, "v(n)"));
}

/// TI CSD MOSFETs: `DBD 3 1 DBD {1/14}` (element and model share the name, braced area after the model): the model
/// was renamed but the instance kept the old name ("could not find a valid modelname"; ~90 entries).
#[test]
fn clashing_model_name_with_braced_area_is_renamed_in_the_instance() {
    let c = conv(".subckt Q D S\nDBD S D DBD {1/14}\n.MODEL DBD D(IS=1e-12)\n.ends\n", "Q");
    let t = c.deck.text();
    assert!(t.contains("DBD S D dbd_mdl area={1/14}"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 Q", "I1 n 0 1m", ".op"]);
    assert!(v(&p, "v(n)") < -0.3 && v(&p, "v(n)") > -1.5, "{}", v(&p, "v(n)"));
}

/// TI SN74AHC / SN74HCS logic models carry `.PARAM MAXICC = maxICC` (an unfilled template placeholder) and nothing
/// defines it: "Undefined parameter [maxicc]" (~50 entries). The supply-current term goes to 0.
#[test]
fn undefined_self_referencing_param_becomes_zero() {
    let c = conv(".subckt G OUT IN VCC VEE\n.PARAM MAXICC = maxICC\n.PARAM VT = .7\nBI VCC VEE I=2*MAXICC*(V(IN,VEE)-VT)\nR1 OUT VEE 1k\n.ends\n", "G");
    let t = c.deck.text();
    assert!(t.contains("MAXICC=0"), "{t}");
    // a header parameter of the same name already holds the value: dropped as before
    let c = conv(".subckt H OUT IN VCC VEE maxicc=2u\n.PARAM MAXICC = maxICC\nBI VCC VEE I=2*MAXICC*V(IN,VEE)\nR1 OUT VEE 1k\n.ends\n", "H");
    assert!(!c.deck.text().contains("MAXICC=0"), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    let c = conv(".subckt G OUT IN VCC VEE\n.PARAM MAXICC = maxICC\nBI VCC VEE I=2*MAXICC*(V(IN,VEE)-0.7)\nR1 OUT VEE 1k\n.ends\n", "G");
    let p = ngrun(&c, &["X1 o i vc 0 G", "V1 i 0 1", "V2 vc 0 5", "I1 0 o 1m", ".op"]);
    assert!((v(&p, "v(o)") - 1.0).abs() < 1e-9, "{}", v(&p, "v(o)"));
}

/// SkyWater RF cells pass SI values (`l = 0.15u`, `ad = 0.421p`) to the leaf device, the plain cells give microns:
/// the PDK pre-scaling (x1e-6) is applied to micron numbers only. Semiconductor resistor R = rsh (l - narrow) / (w -
/// 2 * narrow), narrow = 0.1u: 250 ohm for l = 2, w = 1 microns whichever way they are written.
#[test]
fn sky130_prescale_leaves_si_values_alone() {
    let text = ".subckt RM a b params: l=2 w=1\nR1 a b rm l={l} w={w}\n.model rm R(rsh=100 narrow=0.1u)\n.ends\n\
.subckt RS a b params: l=2u w=1u\nR1 a b rm l={l} w={w}\n.model rm R(rsh=100 narrow=0.1u)\n.ends\n";
    let c = conv_at("mem/sky130/t.lib", text, "RM");
    let t = c.deck.text();
    assert!(t.contains(">"), "value-aware scale: {t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 RM", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 0.25).abs() < 1e-6, "microns: {}", v(&p, "v(n)"));
    let c = conv_at("mem/sky130/t.lib", text, "RS");
    let p = ngrun(&c, &["X1 n 0 RS", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 0.25).abs() < 1e-6, "SI: {}", v(&p, "v(n)"));
}

/// GlobalFoundries gf180mcu: the device cards use `fnoicor` and `sw_stat_global` of `design.ngspice` next to them,
/// as a multi-line `.param` with `**` comments between the continuation lines ("Undefined parameter [fnoicor]",
/// ~200 entries).
#[test]
fn gf180_design_parameters_resolve_from_the_folder() {
    let root: PathBuf = std::env::temp_dir().join(format!("bs-parse2-gf-{}", std::process::id())).join("library").join("raw").join("gh-x").join("gf180mcuD");
    let _ = std::fs::remove_dir_all(&root);
    write(&root.join("design.ngspice"), "**\n.param\n+  sw_stat_global = 0\n+  sw_stat_mismatch = 0\n**\n+ mc_skew = 3\n+  fnoicor = 0\n");
    write(&root.join("dev.ngspice"), ".subckt NF d g s b\nm1 d g s b nm l=1u w=1u\n.model nm nmos level=1 vto={0.7+fnoicor*0.1+sw_stat_global} kp={1e-4+mc_skew*1e-6}\n.ends\n");
    let mut lib = Library::new();
    let f = lib.load_file(&root.join("dev.ngspice")).unwrap();
    let def = lib.find_subckt("NF", Some(f)).map(DefRef::Subckt).unwrap();
    let d = closure_full(&mut lib, def);
    let t = d.text();
    assert!(t.contains("fnoicor = 0") && t.contains("mc_skew = 3"), "{t}");
    let dialect = lib.files[f].features.dialect();
    let c = convert(&lib, &d, dialect);
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 d d 0 0 NF", "Vd d 0 1", ".op"]);
    assert!(v(&p, "i(vd)").abs() < 1.0);
}

/// Micro-Cap SMPS models (`.subckt BUCKCM ... params: FS={FS} L={L}`): the default names the global of the same name
/// (or nothing), which numparam reads as the parameter itself; RKM header values (`rpl=2k5`) stop it at "Misplaced
/// operator" (smps_cb.lib, Spark gap models: ~250 entries).
#[test]
fn header_defaults_naming_themselves_and_rkm_values() {
    let c = conv(".param FS=100k\n.subckt BK a b params: fs={FS} l={L} rpl=2k5\nR1 a b {rpl*l/fs*1e5}\n.ends\n", "BK");
    let t = c.deck.text();
    assert!(t.contains(".subckt BK a b params: l=1 rpl=2500"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 BK", "I1 0 n 1m", ".op"]);
    // 2500 * 1 / 100k * 1e5 = 2500 ohm, 1 mA
    assert!((v(&p, "v(n)") - 2.5).abs() < 1e-9, "{}", v(&p, "v(n)"));
}

/// Coilcraft skin-effect inductors (`B1 2 3 V = TIME > 0 ? a : FREQ+1e-20 > 0 ? b*I(L1)`): SIMetrix's FREQ is ngspice's
/// `hertz`, and the chain has no last else (~100 entries, "Undefined parameter [freq]").
#[test]
fn simetrix_freq_and_open_ternary_chain() {
    let c = conv(".SUBCKT HS 1 4\nR1 1 2 130M\nB1 2 3 V = TIME > 0 ? ((2.3K)/(SQRT(PI*TIME)))*(V(3)) :\n+ FREQ+1.0E-20 > 0 ? 22U*SQRT(FREQ/(2.0*PI))*I(L1)\nL1 3 4 9.5N\n.ENDS\n", "HS");
    let t = c.deck.text();
    assert!(t.contains("hertz") && !t.to_lowercase().contains("freq"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 HS", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 0.13e-3).abs() < 1e-9, "{}", v(&p, "v(n)"));
}

/// SIMetrix core inductors (`ind_3B8_184`, `tx_3B8_184`, 130 entries): `params:` as `name value` pairs and
/// `table[x1, y1, ...](arg)` arrays.
#[test]
fn simetrix_param_pairs_and_square_bracket_tables() {
    let c = conv(".subckt TB P1 P2 params:\n+ K 2\n+ S 3\nB1 P1 P2 I=\n+ table[0, 0,\n+ 1, 2, 2, 3] (V(P1,P2)*S) * K\n.ends\n", "TB");
    let t = c.deck.text();
    assert!(t.contains("params: k=2 s=3"), "{t}");
    assert!(t.contains("pwl("), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 TB", "V1 n 0 0.1", ".op"]);
    // 2 * pwl(0.3) = 2 * 0.6 = 1.2 A into the model
    assert!((v(&p, "i(v1)") + 1.2).abs() < 1e-9, "{}", v(&p, "i(v1)"));
}

/// LTspice `K7 L1 L3 L2 L4 0.9999` (one coefficient for several inductors, Würth WE-LPCC / WE-FLEX): ngspice's K
/// couples two inductors ("unknown parameter (0.9999)").
#[test]
fn k_with_several_inductors_becomes_pairs() {
    let c = conv(".subckt KT a b c\nL1 a 0 1m\nL2 b 0 1m\nL3 c 0 1m\nK1 L1 L2 L3 0.5\n.ends\n", "KT");
    let t = c.deck.text();
    assert!(t.contains("K1_1 L1 L2 0.5") && t.contains("K1_2 L1 L3 0.5") && t.contains("K1_3 L2 L3 0.5"), "{t}");
    bs_ngspice::require_ngspice!();
    ngrun(&c, &["X1 a b c KT", "Ra a 0 1k", "Rb b 0 1k", "Rc c 0 1k", ".op"]);
}

/// Panjit TVS diodes: `.func rbv(i) (3.085*min(i,0)}` (a typo, `(` for `{`); EPC GaN FETs: `rg gatein gate
/// (.6*1077/aWg)`, a parenthesised value without braces.
#[test]
fn func_brace_typo_and_parenthesised_values() {
    let c = conv(".subckt FP a b params: aw=200\n.func rbv(i) (3.0*min(i,0)}\nrg a b (.6*1077/aw)\nC1 a b (aw*1p) TC=0,0\n.ends\n", "FP");
    let t = c.deck.text();
    assert!(t.contains(".func rbv(i) {3.0*min(i,0)}"), "{t}");
    assert!(t.contains("rg a b {(.6*1077/aw)}") && t.contains("C1 a b {(aw*1p)}"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 FP", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 0.6 * 1077.0 / 200.0 * 1e-3).abs() < 1e-9, "{}", v(&p, "v(n)"));
}

/// SkyWater RF cells (`.model x__model.3 nmos lmin=.. lmax=.. wmin=.. wmax=.. level=54`, ~150 entries): ngspice reads a
/// card in order, so a bin limit before `level` belongs to a level-1 MOSFET and no bin matches ("could not find a valid
/// modelname"). `level` / `version` go first.
#[test]
fn model_level_comes_before_bin_limits() {
    let c = conv(
        ".subckt inner d g s b\nmdev d g s b nm l=1.5e-7 w=3.01e-6\n.model nm.3 NMOS(lmin=1.45e-07 lmax=1.55e-07 wmin=3.005e-06 wmax=3.015e-6 level=54 version=4.5 vth0=0.5)\n.ends\n.subckt outer d g s b\nxinner d g s b inner\n.ends\n",
        "outer",
    );
    let t = c.deck.text();
    assert!(t.contains("NMOS(level=54 version=4.5 lmin=1.45e-07"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["Vd bsd 0 1", "Vg bsg 0 1", "XDUT bsd bsg 0 bsx3 outer", "RX3 bsx3 0 1e6", ".op"]);
    assert!(v(&p, "i(vd)") < -1e-4, "{}", v(&p, "i(vd)"));
}

/// OrCAD / Unitrode PWM models: `.Model Diff d_dt` without output limits ("Parameter 'out_lower_limit' on model 'diff'
/// has no default").
#[test]
fn d_dt_models_get_output_limits() {
    let c = conv(".subckt DD in out\nA1 in out DIFF\n.Model Diff d_dt\nR1 out 0 1k\n.ends\n", "DD");
    assert!(c.deck.text().contains("out_lower_limit=-1e30"), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    ngrun(&c, &["X1 a b DD", "V1 a 0 1", ".tran 1u 10u"]);
}

/// A cable without a shunt conductance (Micro-Cap's RG62U) becomes an LTRA line. As a TXL line its AC analysis passed nothing on:
/// -233 dB at the far end of one foot of coax between 93 Ohm and 93 Ohm.
#[test]
fn a_cable_without_leakage_carries_ac() {
    let c = conv(".subckt RG AP AN BP BN params: length=1\nT1 AP AN BP BN RG62\n.model RG62 TRN (len={length} r=0.6 c=13.0p l=113.1n)\n.ends\n", "RG");
    assert!(c.deck.text().contains("ltra(R=0.6 L=113.1n C=13.0p len="), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    // both shields float: nothing but the 1 GOhm there may set them
    let float = ngrun(&c, &["V1 a 0 5", "X1 a s 0 t RG", "Rs s 0 1e9", "Rt t 0 1e9", ".op"]);
    assert!(v(&float, "v(s)").abs() < 5.1 && v(&float, "v(t)").abs() < 5.1 && v(&float, "i(v1)").abs() < 1e-8, "{}", v(&float, "v(s)"));
    let bench = |ana: &'static str| ["V1 s 0 DC 1 AC 1", "Rs s a 93", "X1 a 0 b 0 RG", "Rl b 0 93", ana];
    let p = ngrun(&c, &bench(".op"));
    assert!((v(&p, "v(b)") - 93.0 / 186.6).abs() < 1e-4, "{}", v(&p, "v(b)"));
    let p = ngrun(&c, &bench(".ac lin 1 100meg 100meg"));
    let b = p.cget("v(b)").unwrap()[0];
    let (mag, deg) = (b.0.hypot(b.1), b.1.atan2(b.0).to_degrees());
    // half the source less the loss, and 1.2126 ns at 100 MHz
    assert!((mag - 0.4984).abs() < 5e-4 && (deg + 43.65).abs() < 0.1, "{mag} {deg}");
}

/// OrCAD tline.lib: `T A1 A2 B1 B2 RG6/U len=1` on a `TRN(R L G C)` model (coax cables, ~60 entries): becomes a TXL line
/// with both ports lifted off ground, so the DC resistance of the line shows in the divider.
#[test]
fn t_with_trn_model_becomes_a_floating_txl_line() {
    let c = conv(".subckt TL A1 A2 B1 B2 params: len=1\n.model LL TRN (r=0.1 l=300n g=1p c=60p)\nt A1 A2 B1 B2 LL len={len}\n.ends\n", "TL");
    let t = c.deck.text();
    assert!(t.contains("txl(R=0.1 L=300n G=1p C=60p length={len})"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["V1 s 0 1", "Rs s a 50", "X1 a 0 b 0 TL", "Rl b 0 75", ".op"]);
    let want = 75.0 / (50.0 + 0.1 + 75.0);
    assert!((v(&p, "v(b)") - want).abs() < 2e-3, "{} vs {want}", v(&p, "v(b)"));
}

/// SuusiTubes rectifiers: `E1 7 0 VALUE=({Ka}+{Kb}*V(1,2))* POW(V(1,2)+{EPS},{EX})` (an unbraced expression with spaces)
/// was cut at the first space, ngspice then stopped at the half expression (~40 entries).
#[test]
fn unbraced_value_expression_with_spaces() {
    let c = conv(
        ".subckt RP 1 2 params: Ka=1m Kb=2m EPS=1 EX=1.5\nRE 7 0 1MEG\nE1 7 0 VALUE=({Ka}+{Kb}*V(1,2))* POW(V(1,2)+{EPS},{EX})\nG1 1 2 VALUE=if(V(1,2)+{EPS}>0, V(7), 0)\nR1 1 2 1T\n.ends\n",
        "RP",
    );
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 RP", "V1 n 0 1", ".op"]);
    let want = 0.003 * 2f64.powf(1.5);
    assert!((v(&p, "i(v1)") + want).abs() < 1e-6, "{} vs {want}", v(&p, "i(v1)"));
}

/// Allegro ACS (`.model DOFF1_T D(bv={BVN})` at top level, `BVN` a parameter of the subcircuit that uses the model):
/// LTspice resolves it in the instance's scope, ngspice needs the model inside the subcircuit.
#[test]
fn top_level_model_using_subckt_params_moves_into_the_subckt() {
    let c = conv(".model DOFF D(bv={BVN} is=1e-12)\n.subckt ACS A K params: bvn=670\nD1 K A DOFF\nR1 A K 1Meg\n.ends\n.subckt PART A K\nX1 A K ACS params: BVN=100\n.ends\n", "PART");
    let t = c.deck.text();
    let acs = t.find(".subckt ACS").unwrap();
    assert!(t.find(".model DOFF").unwrap() > acs, "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 PART", "I1 n 0 1m", ".op"]);
    assert!(v(&p, "v(n)").abs() < 2.0);
}

/// Micro-Cap digital interface devices (Digio.lib ATOD / DTOA, ~230 entries): `O` reads an analog node into a digital net
/// with DOUTPUT levels, `N` drives an analog node from a digital net through DINPUT state resistances.
#[test]
fn microcap_atod_dtoa_interfaces_become_bridges() {
    let text = ".model DOX doutput (s0name=\"0\" s0vlo=-1 s0vhi=1.4 s1name=\"1\" s1vlo=1.4 s1vhi=6)\n.model IOX uio (drvh=1 drvl=1)\n\
.model DIX dinput (s0name=\"0\" s0tsw=1n s0rlo=10 s0rhi=1000 s1name=\"1\" s1tsw=1n s1rlo=1000 s1rhi=10)\n\
.subckt ATOD A D DPWR DGND\nO1 A DGND DOX DGTLNET=D IOX\n.ends\n\
.subckt DTOA D A DPWR DGND\nN1 A DGND DPWR DIX DGTLNET=D IOX\n.ends\n\
.subckt TOP a1 a2 vp\nXA a1 d vp 0 ATOD\nXD d a2 vp 0 DTOA\n.ends\n";
    let c = conv(text, "TOP");
    let t = c.deck.text();
    assert!(t.contains("adc_bridge(in_low=1.4 in_high=1.4)") && t.contains("dac_bridge"), "{t}");
    bs_ngspice::require_ngspice!();
    for (vin, want) in [(3.0, 5.0 * 0.1 / (0.1 + 1e-3 + 1e-5)), (0.2, 5.0 * 1e-3 / (0.1 + 1e-3 + 1e-5))] {
        let va = format!("Va a1 0 {vin}");
        let p = ngrun(&c, &["X1 a1 a2 vp TOP", "Vp vp 0 5", &va, "Rl a2 0 100k", ".op"]);
        assert!((v(&p, "v(a2)") - want).abs() < 0.02, "vin {vin}: {} vs {want}", v(&p, "v(a2)"));
    }
}

/// Bordodynov potentiometer decades (`.subckt 100k A B C` forwarding `WiperPos={WiperPos}`, a parameter only the user's
/// circuit defines, ~170 entries): the argument is left out and the callee's default (`wiperpos=1`) applies.
#[test]
fn argument_forwarding_an_undefined_parameter_is_dropped() {
    let c = conv(
        ".subckt potentiometer A B C params: wiperpos=1 vpot=100k\nR1 A B {(1-wiperpos)*vpot+1}\nR2 B C {wiperpos*vpot+1}\n.ends\n.subckt 100k A B C\nXPOT1 A B C potentiometer params: Vpot=47k WiperPos={WiperPos}\n.ends\n",
        "100k",
    );
    let t = c.deck.text();
    assert!(t.contains("XPOT1 A B C potentiometer params: Vpot=47k") && !t.contains("WiperPos="), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b 0 100k", "V1 a 0 1", ".op"]);
    assert!((v(&p, "v(b)") - 47001.0 / 47002.0).abs() < 1e-9, "{}", v(&p, "v(b)"));
}

/// OrCAD coax cables: `atten={pwl(min(max(freq,10Meg),3G), 10Meg,.0066, ...)}` as a header default (numparam has no pwl()),
/// and Infineon IGBTs: a top-level `.model D2 D(is={Ism0})` whose parameter is a `.param` in the subcircuit body.
#[test]
fn header_pwl_default_and_body_param_models() {
    let c = conv(".subckt RGX a b params: freq=100Meg atten={pwl(min(max(freq,10Meg),3G),10Meg,.0066,50Meg,.015,100Meg,.022,200Meg,.032)}\nR1 a b {atten*1000}\n.ends\n", "RGX");
    if bs_ngspice::testing::ngspice_present("parse2 ngspice cross-check") {
        let p = ngrun(&c, &["X1 n 0 RGX", "I1 0 n 1m", ".op"]);
        assert!((v(&p, "v(n)") - 0.022).abs() < 1e-9, "{}", v(&p, "v(n)"));
    }
    let c = conv(".model D2 D(is={Ism0} n=2)\n.subckt IG a k params: A=2\n.PARAM Ism0 = {A*8.67u}\nD1 a k D2\n.ends\n", "IG");
    let t = c.deck.text();
    assert!(t.find(".model D2").unwrap() > t.find(".subckt IG").unwrap(), "{t}");
    if bs_ngspice::testing::ngspice_present("parse2 ngspice cross-check") {
        let p = ngrun(&c, &["X1 n 0 IG", "I1 n 0 1m", ".op"]);
        assert!(v(&p, "v(n)") < -0.2, "{}", v(&p, "v(n)"));
    }
}

/// Würth 0201 inductors: `abs(I(L1))+abs(I(C1))` inside a B-source next to `L1 ... flux=` / `C1 ... Q=` elements that
/// became sense sources ("unknown controlling source v.xdut.v_l1", ~25 entries).
#[test]
fn currents_of_flux_and_charge_elements_follow_the_rename() {
    let c = conv(".subckt WL 1 2\nB1 1 2 I=V(1,2)/(1+abs(I(L1))+abs(I(C1)))\nC1 1 2 Q=1p*x\nL1 1 2 flux=1u*x\n.ends\n", "WL");
    let t = c.deck.text();
    assert!(t.contains("I(VL1_i)") && t.contains("I(VC1_s)"), "{t}");
    bs_ngspice::require_ngspice!();
    ngrun(&c, &["R0 n m 10", "X1 m 0 WL", "V1 n 0 1", ".op"]);
}

/// Wolfspeed SiC capacitances `(Cjo/(1+(v/Vj)**M))` with a parameter exponent: at v = 0 and a negative M ngspice stops
/// ("0, -0.47 out of range for pwr", ~40 entries).
#[test]
fn power_with_a_parameter_exponent_keeps_the_base_off_zero() {
    let c = conv(".subckt PW a o\n.param M=-0.5\nB1 o 0 V=1/(1+(V(a)/2)**M)\nR1 o 0 1k\n.ends\n", "PW");
    assert!(c.deck.text().contains("abs(") && c.deck.text().contains("1e-30"), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a o PW", "V1 a 0 0", ".op"]);
    assert!(v(&p, "v(o)").abs() < 1e-6, "{}", v(&p, "v(o)"));
}

/// LTspice 74LVC libraries: `td2=1n45*(5/vcc1)**1*speed1-350p` (`1n45` = 1.45n inside an expression): "Misplaced
/// operator" (~40 entries). A part number like `2N2222` is not touched.
#[test]
fn rkm_numbers_in_parameter_expressions() {
    let c = conv(
        ".subckt GT a b params: vcc1=5 speed1=1 td2=1n45*(5/vcc1)**1*speed1-350p\nR1 a b {td2*1e9}\nQ1 a b 0 2N2222\n.model 2N2222 NPN\n.ends\n",
        "GT",
    );
    let t = c.deck.text();
    assert!(t.contains("1.45n*(5/vcc1)"), "{t}");
    assert!(t.contains("Q1 a b 0 m_2N2222") || t.contains("2N2222"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 GT", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 1e-3 * (1.45 - 0.35)).abs() < 1e-9, "{}", v(&p, "v(n)"));
}

/// General Semiconductor rectifier cards (`+ =rs=0.03513`, `+ bv=reverse voltage`, ~30 entries): a stray `=` and a word in
/// place of the datasheet value ("Syntax error: letter").
#[test]
fn model_card_with_stray_equals_and_placeholder_word() {
    let c = conv(".MODEL GP D\n + is=0.000000002868\n + n=1.713\n + =rs=0.03513\n + xti=3\n + bv=reverse voltage\n + ibv=0.00000006\n + tt=0.000001475\n", "GP");
    let t = c.deck.text();
    assert!(t.contains("rs=0.03513") && !t.contains(" bv="), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["D1 a 0 GP", "V1 a 0 0.6", ".op"]);
    assert!(v(&p, "i(v1)") < -1e-6, "{}", v(&p, "i(v1)"));
}

/// Bordodynov MCP65xx: a TABLE with a stray / missing parenthesis (`((-1,-1n)(0,0)(2.00,1n))(2.2,1))`): "TABLE has 7
/// values. It needs (x, y) pairs".
#[test]
fn table_with_unbalanced_parentheses() {
    let c = conv(
        ".subckt TT a c\nG35 33 0 TABLE {V(a)} ((-1,-1n)(0,0)(2.00,1n))(2.2,1))\nG36 34 0 TABLE {V(a)} ((-2.2,-1)((-2.00,-1n)(0,0)(1,1n))\nR33 33 0 1\nR34 34 0 1\nR1 c 0 1\n.ends\n",
        "TT",
    );
    assert!(c.unsupported().is_none(), "{:?}", c.diags);
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a c TT", "V1 a 0 2", ".op"]);
    assert!((v(&p, "v(x1.33)").abs() - 1e-9).abs() < 1e-10, "{:?}", p.v.keys().collect::<Vec<_>>());
}

/// `{vpwr$_digital}` (LTspice gate libraries, ~30 entries): `$` starts a comment in ngspice and cut the expression.
#[test]
fn dollar_inside_a_name_is_renamed() {
    let c = conv(".subckt DG o\n.param vpwr$_digital=5\nB1 o 0 V={vpwr$_digital}*0.5\nR1 o 0 1k\n.ends\n", "DG");
    assert!(c.deck.text().contains("vpwr_dlr__digital") && !c.deck.text().contains("vpwr$"), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 o DG", ".op"]);
    assert!((v(&p, "v(o)") - 2.5).abs() < 1e-9, "{}", v(&p, "v(o)"));
}

/// SIMetrix `iff(c, a, b)` (`tx_3B8_184` transformers): "no such function".
#[test]
fn simetrix_iff_is_a_ternary() {
    // (`.param sign1 { IFF(k12>=0 && k23<0, -1, 1) }`: no `=` after the name, but `>=` inside the braces)
    let c = conv(".subckt IF1 a b params: k12=0.9 k23=-0.9\n.param sign1 { IFF((k12>=0 && k23<0),-1,1) }\nB1 a 0 V=iff(V(b)<0,-1,1)*sign1\nR1 b 0 1k\n.ends\n", "IF1");
    assert!(c.deck.text().contains("sign1={"), "{}", c.deck.text());
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 a b IF1", "V1 b 0 2", ".op"]);
    assert!((v(&p, "v(a)") + 1.0).abs() < 1e-9, "{}", v(&p, "v(a)"));
}

/// Micro-Cap / SIMetrix `{LEN=???}` (KiCad `spice_complete` COAX / DEVICE / SIGNAL / THERMAL, 270 entries): the
/// parameter has no default in the vendor file, ngspice stops at the `???`. A group of several (`{R=??? C=??? K=2}`)
/// used to be read as one parameter with the whole group as its value.
#[test]
fn must_be_given_parameters_get_a_default() {
    let c = conv(".SUBCKT RR 1 2 {R=??? C=??? K=2}\nR1 1 2 {R*K}\nC1 1 2 {C}\n.ENDS\n", "RR");
    let t = c.deck.text();
    assert!(t.contains(".subckt RR 1 2 params: r=1 c=1 k=2"), "{t}");
    bs_ngspice::require_ngspice!();
    let p = ngrun(&c, &["X1 n 0 RR", "I1 0 n 1m", ".op"]);
    assert!((v(&p, "v(n)") - 2e-3).abs() < 1e-9, "{}", v(&p, "v(n)"));
}
