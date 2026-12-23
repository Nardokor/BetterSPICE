//! Vendor cards the network family once refused, and vendor models without an operating point with open pins: each model through the whole worker (ngspice beside
//! the network, then the live engine).

use bs_models::equiv::{EquivJob, EquivWorker};

const LIB: &str = "* one model per rule
.SUBCKT ISENSE A B C
E1 n 0 VALUE={2*V(A,C)}
R1 n C 1k
G1 B C VALUE={3*I(E1)}
R2 B C 10k
.ENDS
.SUBCKT CSWITCH A B C
Vs A m 0
R1 m C 1k
W1 B C Vs SWI
R2 B C 1meg
.MODEL SWI ISWITCH(RON=10 ROFF=1MEG ION=2m IOFF=1m)
.ENDS
.SUBCKT COUPLED A B C D PARAMS: K=0.95
L1 A x {2*50u}
R1 x B 1
L2 C D 400u
R2 C D 1k
K1 L1 L2 {K}
.ENDS
.SUBCKT NESTED A B C
R9 B C 1k
X1 A B CELL v2={5} s2=2
.ENDS
.SUBCKT CELL A B PARAMS: v3={v2} s3={s2} v2=1 s2=1
.PARAM R0={1k*v3*s3}
R1 A m {R0}
L1 m B 0
.ENDS
.SUBCKT CAPSRC A B C
R9 B C 1k
G1 A B VALUE={10p*(1+TANH(V(A,B)))*DDT(V(A,B))}
R1 A B 1meg
.ENDS
.SUBCKT PENT P S G C
RE1 7 0 1MEG
E1 7 0 VALUE={V(S,C)/132*LOG(1+EXP((1/28+V(G,C)/V(S,C))*132))}
G1 P C VALUE={(PWR(V(7),1.5)+PWRS(V(7),1.5))/635*ATAN(V(P,C)/23.7)}
G2 S C VALUE={I(G1)*70/(V(P,C)+100)}
RCP P C 1G
C1 G C 10p
.ENDS
.SUBCKT PENTG2 P S G C
RE1 7 0 1MEG
E1 7 0 VALUE={V(S,C)/132*LOG(1+EXP((1/28+V(G,C)/SQRT(24+V(S,C)*V(S,C)))*132))}
G1 P C VALUE={(PWR(V(7),1.5)+PWRS(V(7),1.5))/635*ATAN(V(P,C)/23.7)}
G2 S C VALUE={(EXP(1.5*(LOG((V(S,C)/28)+V(G,C)))))/4500}
RCP P C 1G
C1 G C 10p
.ENDS
.SUBCKT LASER COM LK PW
D1 5 LK DL
VAM COM 5 0
R1 LK COM 10MEG
HL PWL 0 VAM 0.01
B1 PW PWL V=URAMP(2*I(VAM)-0.2)*0.8
.MODEL DL D IS=5E-18 N=2 EG=2.2 RS=1
.ENDS
";

#[test]
fn cards_without_a_live_part_run_as_the_same_circuit() {
    bs_ngspice::require_ngspice!();
    let dir = std::env::temp_dir().join(format!("bs-net-cards-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("n.lib");
    std::fs::write(&file, LIB).unwrap();
    let mut w = EquivWorker::new(vec![]);
    let mut bad = vec![];
    for name in ["ISENSE", "CSWITCH", "COUPLED", "NESTED", "CAPSRC", "PENT", "PENTG2", "LASER"] {
        let line = LIB.lines().position(|l| l.starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let o = w.run(&EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line, native_only: false, mode: "multi".into() });
        eprintln!("{name}: {} {} err {} over {} | {} | {} | {}", o.status, o.family, o.err, o.over_limit, o.reason, o.how, o.detail);
        if o.status != "fit" || o.family == "nport" || o.over_limit {
            bad.push(format!("{name}: {} {} over {} {} | {}", o.status, o.family, o.over_limit, o.reason, o.detail));
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Vendor parts whose own model has two currents at one voltage, or a corner on a pin the bench leaves open: a triac is swept from rest, a triode's open
/// plate goes to the bias of the driven grid.
#[test]
fn a_triac_is_swept_from_rest_and_a_triode_off_its_corner() {
    bs_ngspice::require_ngspice!();
    let Some(models) = std::env::var_os("BSPICE_MODELS") else { return };
    let raw = std::path::PathBuf::from(models).join("library/raw");
    let mut w = EquivWorker::new(vec![]);
    for (mpn, file, line) in [("BT134", "bordodynov/lib/lib/sub/BT_TRIAC.lib", 103), ("X12AX7A", "ltspice-yahoo-group/lib/TUBE/TUBE/spice2.txt", 504)] {
        let path = raw.join(file);
        if !path.is_file() {
            continue;
        }
        let o = w.run(&EquivJob { id: mpn.into(), mpn: mpn.into(), kind: "other".into(), path, line, native_only: false, mode: "multi".into() });
        assert!(o.status == "fit" && o.family == "network" && !o.over_limit, "{mpn}: {} {} over {} {} | {}", o.status, o.family, o.over_limit, o.reason, o.detail);
        assert!(mpn != "BT134" || o.detail.contains("swept from 0 V outwards"), "{}", o.detail);
    }
}
