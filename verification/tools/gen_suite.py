"""Generate the verification suite: verification/circuits/<name>.bsc + <name>.verify.json.

Usage (from the repository root):  python verification/tools/gen_suite.py

Layout rules (docs/SYMBOLS.md): every part is placed with its symbol pin offsets (rotation 0
unless given), every pin gets a 2-unit wire stub pointing away from the part, and the stub end
carries either a net label (same name = same net) or a ground symbol. So every pin touches a wire
endpoint and connectivity is explicit. Parts sit on a 12-unit grid so stubs never meet by accident.
"""
import json
import math
import os

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(os.path.dirname(HERE), "circuits")

H2 = [(-2, 0), (2, 0)]
V2 = [(0, -2), (0, 2)]
TRI = [(1, -2), (-2, 0), (1, 2)]
PINS = {
    "res": H2, "cap": H2, "ind": H2, "switch": H2, "diode": H2, "led": H2, "fuse": H2,
    "vdc": V2, "vsin": V2, "vpulse": V2, "vpwl": V2, "idc": V2, "isin": V2, "battery": V2,
    "xfmr": [(-2, -2), (-2, 2), (2, -2), (2, 2)],
    "vcvs": [(0, -2), (0, 2), (-2, -1), (-2, 1)],
    "vccs": [(0, -2), (0, 2), (-2, -1), (-2, 1)],
    "npn": TRI, "pnp": TRI, "nmos": TRI, "pmos": TRI, "njf": TRI, "pjf": TRI,
    "nmos4": [(1, -2), (-2, 0), (1, 2), (2, 0)], "pmos4": [(1, -2), (-2, 0), (1, 2), (2, 0)],
    "opamp3": [(-3, 1), (-3, -1), (3, 0)],
    "pot": [(-2, 0), (2, 0), (0, -2)],
    "tline": [(-3, -1), (-3, 1), (3, -1), (3, 1)],
    "tline_diff": [(-3, -1), (-3, 1), (3, -1), (3, 1), (-2, 2), (2, 2)],
}


def rot(p, r, mirror):
    x, y = p
    if mirror:
        x = -x
    for _ in range(r % 4):
        x, y = -y, x
    return (x, y)


class Sch:
    def __init__(self, name, title, description, cols=5, pitch=12):
        self.name, self.title, self.description = name, title, description
        self.parts, self.wires, self.labels, self.probes = [], [], [], []
        self.cols, self.pitch, self.k, self.ngnd = cols, pitch, 0, 0
        self.used = set()

    def add(self, pid, kind, nets, p=None, variant=None, rot_q=0, mirror=False, at=None):
        key = kind + ("4" if variant == "4pin" else "")
        offs = PINS[key]
        assert len(offs) == len(nets), (pid, kind, nets)
        if at is None:
            at = ((self.k % self.cols) * self.pitch, (self.k // self.cols) * self.pitch)
            self.k += 1
        pins = []
        for o, net in zip(offs, nets):
            dx, dy = rot(o, rot_q, mirror)
            px, py = at[0] + dx, at[1] + dy
            pins.append([px, py])
            # stub away from the part: dominant axis of the pin offset
            if abs(dx) >= abs(dy):
                sx, sy = (2 if dx > 0 else -2), 0
            else:
                sx, sy = 0, (2 if dy > 0 else -2)
            ex, ey = px + sx, py + sy
            assert (ex, ey) not in self.used, (self.name, pid, ex, ey)
            self.used.add((ex, ey))
            self.wires.append([px, py, ex, ey])
            if net == "0":
                self.ngnd += 1
                self.parts.append({"id": f"GND{self.ngnd}", "type": "gnd", "pins": [[ex, ey]]})
            else:
                self.labels.append({"name": net, "at": [ex, ey]})
        part = {"id": pid, "type": kind, "pins": pins, "p": p or {}}
        if variant:
            part["variant"] = variant
        self.parts.append(part)
        return self

    def probe(self, label, net):
        for l in self.labels:
            if l["name"] == net:
                self.probes.append({"label": label, "kind": "v", "at": l["at"]})
                return self
        raise KeyError(net)

    def write(self, analyses, note, signals=None):
        doc = {
            "bsc": 1,
            "name": self.title,
            "category": "Verification",
            "description": self.description,
            "parts": self.parts,
            "wires": self.wires,
            "labels": self.labels,
            "probes": self.probes,
        }
        spec = {"note": note, "analyses": analyses}
        if signals:
            spec["signals"] = signals
        with open(os.path.join(OUT, self.name + ".bsc"), "w", encoding="utf-8", newline="\n") as f:
            json.dump(doc, f, indent=1)
            f.write("\n")
        with open(os.path.join(OUT, self.name + ".verify.json"), "w", encoding="utf-8", newline="\n") as f:
            json.dump(spec, f, indent=1)
            f.write("\n")


def op():
    return {"type": "op"}


def tran(stop, max_step, signals=None):
    a = {"type": "tran", "stop": stop, "maxStep": max_step}
    if signals:
        a["signals"] = signals
    return a


def ac(source, f0, f1, ppd=20, signals=None):
    a = {"type": "ac", "source": source, "fstart": f0, "fstop": f1, "ppd": ppd}
    if signals:
        a["signals"] = signals
    return a


def dc(source, start, stop, step, signals=None):
    a = {"type": "dc", "source": source, "start": start, "stop": stop, "step": step}
    if signals:
        a["signals"] = signals
    return a


def main():
    os.makedirs(OUT, exist_ok=True)

    # 1. resistive divider + current source
    s = Sch("divider", "Divider + current source", "Resistive divider with a DC current source injecting into the tap.")
    s.add("V1", "vdc", ["IN", "0"], {"v": 10})
    s.add("R1", "res", ["IN", "OUT"], {"r": 1000})
    s.add("R2", "res", ["OUT", "0"], {"r": 3000})
    s.add("I1", "idc", ["OUT", "0"], {"i": 1e-3})
    s.add("R3", "res", ["OUT", "LOW"], {"r": 4700})
    s.add("R4", "res", ["LOW", "0"], {"r": 2200})
    s.probe("V out", "OUT")
    s.write([op(), dc("V1", 0, 10, 0.5)], "Linear network: op point and a DC sweep must match ngspice to solver precision.")

    # 2. RC step
    s = Sch("rc_step", "RC step response", "1 kOhm / 1 uF low-pass driven by a 0 -> 1 V pulse.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 1, "delay": 1e-4, "rise": 1e-6, "fall": 1e-6, "width": 4e-3, "period": 1e-2})
    s.add("R1", "res", ["IN", "OUT"], {"r": 1000})
    s.add("C1", "cap", ["OUT", "0"], {"c": 1e-6})
    s.probe("V out", "OUT")
    s.write([op(), tran(1e-2, 1e-5), ac("V1", 1, 1e6)], "Trapezoidal integration and LTE control on a single pole (tau = 1 ms).")

    # 3. RC sine
    s = Sch("rc_sine", "RC sine response", "1 kHz sine into a 1 kOhm / 100 nF low-pass (pole at 1.59 kHz).")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 1, "freq": 1000, "offset": 0.5, "phase": 30})
    s.add("R1", "res", ["IN", "OUT"], {"r": 1000})
    s.add("C1", "cap", ["OUT", "0"], {"c": 1e-7})
    s.probe("V out", "OUT")
    s.write([tran(5e-3, 5e-6), ac("V1", 10, 1e6)], "Sine source with offset and phase; transient from the DC point (no UIC).")

    # 4. RL step
    s = Sch("rl_step", "RL step response", "100 Ohm / 10 mH (tau = 100 us) with a pulse source.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 5, "delay": 5e-5, "rise": 1e-7, "fall": 1e-7, "width": 4e-4, "period": 1e-3})
    s.add("R1", "res", ["IN", "MID"], {"r": 100})
    s.add("L1", "ind", ["MID", "0"], {"l": 1e-2})
    s.probe("V L", "MID")
    s.write([tran(1e-3, 1e-6)], "Inductor companion model; inductor branch current I(L1) compared too.")

    # 5. RLC series, underdamped
    s = Sch("rlc_step", "Series RLC ringing", "10 Ohm, 1 mH, 1 uF: f0 = 5.03 kHz, Q = 3.2.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 1, "delay": 1e-4, "rise": 1e-7, "fall": 1e-7, "width": 1e-3, "period": 2e-3})
    s.add("R1", "res", ["IN", "A"], {"r": 10})
    s.add("L1", "ind", ["A", "OUT"], {"l": 1e-3})
    s.add("C1", "cap", ["OUT", "0"], {"c": 1e-6})
    s.probe("V C", "OUT")
    s.write([tran(2e-3, 1e-6), ac("V1", 100, 1e5, 50)], "Second-order ringing exposes trapezoidal ringing and LTE step control differences.")

    # 6. RLC sine with ESR / DCR
    s = Sch("rlc_sine_esr", "Parallel RLC with ESR and DCR", "Sine through 1 kOhm into L (dcr 2 Ohm) || C (esr 0.5 Ohm) || R.")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 2, "freq": 5000})
    s.add("R1", "res", ["IN", "TANK"], {"r": 1000})
    s.add("L1", "ind", ["TANK", "0"], {"l": 1e-3, "dcr": 2})
    s.add("C1", "cap", ["TANK", "0"], {"c": 1e-6, "esr": 0.5})
    s.add("R2", "res", ["TANK", "0"], {"r": 5000})
    s.probe("V tank", "TANK")
    s.write([tran(4e-3, 2e-6), ac("V1", 100, 1e5, 50)], "Capacitor ESR and inductor DCR are exported as separate resistors with an internal node.")

    # 7. diode rectifier
    s = Sch("diode_rectifier", "Half-wave rectifier", "5 V 1 kHz sine, diode, 10 uF || 1 kOhm load.")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 5, "freq": 1000})
    s.add("D1", "diode", ["IN", "OUT"], {"is": 1e-14, "n": 1})
    s.add("C1", "cap", ["OUT", "0"], {"c": 1e-5})
    s.add("R1", "res", ["OUT", "0"], {"r": 1000})
    s.probe("V out", "OUT")
    s.write([tran(5e-3, 2e-6)], "Diode exponential, junction limiting and the sharp conduction-angle edges.")

    # 8. zener regulator
    s = Sch("zener_regulator", "Zener shunt regulator", "12 V through 470 Ohm into a 5.1 V zener with a 1 kOhm load.")
    s.add("V1", "vdc", ["IN", "0"], {"v": 12})
    s.add("R1", "res", ["IN", "OUT"], {"r": 470})
    s.add("D1", "diode", ["0", "OUT"], {"is": 1e-14, "n": 1, "bv": 5.1, "ibv": 1e-3}, variant="zener")
    s.add("R2", "res", ["OUT", "0"], {"r": 1000})
    s.probe("V out", "OUT")
    s.write([op(), dc("V1", 0, 15, 0.1)], "Reverse breakdown (bv, ibv) through the whole knee.")

    # 9. zener clipper transient
    s = Sch("zener_clipper", "Zener clipper", "10 V 500 Hz sine through 470 Ohm into a 4.7 V zener: clips at +4.7 V and -0.7 V.")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 10, "freq": 500})
    s.add("R1", "res", ["IN", "OUT"], {"r": 470})
    s.add("D1", "diode", ["0", "OUT"], {"is": 1e-14, "n": 1, "bv": 4.7, "ibv": 1e-3}, variant="zener")
    s.probe("V out", "OUT")
    s.write([tran(4e-3, 2e-6)], "Forward and breakdown conduction in one transient.")

    # 10. diode with rs, cj0, tt: reverse recovery
    s = Sch("diode_recovery", "Diode reverse recovery", "+5 / -5 V square wave into 1 kOhm and a diode with rs, cj0 and tt.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 5, "v2": -5, "delay": 1e-6, "rise": 1e-9, "fall": 1e-9, "width": 1e-6, "period": 2e-6})
    s.add("R1", "res", ["IN", "A"], {"r": 1000})
    s.add("D1", "diode", ["A", "0"], {"is": 1e-14, "n": 1.2, "rs": 10, "cj0": 1e-11, "tt": 1e-8})
    s.probe("V diode", "A")
    s.write([op(), tran(4e-6, 2e-9)], "Series resistance, depletion capacitance and transit-time charge (diffusion capacitance).")

    # 11. diode small-signal AC under bias (cj0 and diffusion C)
    s = Sch("diode_ac", "Diode small-signal AC", "Diode biased at about 0.5 mA through 10 kOhm, AC response of the junction RC.")
    s.add("V1", "vdc", ["IN", "0"], {"v": 5})
    s.add("R1", "res", ["IN", "A"], {"r": 10000})
    s.add("D1", "diode", ["A", "0"], {"is": 1e-14, "n": 1, "rs": 5, "cj0": 1e-10, "tt": 1e-7})
    s.write([op(), ac("V1", 1e3, 1e9, 20)], "Linearised diode: gd, depletion and diffusion capacitance in AC.")

    # 12. BJT CE amplifier
    s = Sch("bjt_ce", "BJT common-emitter amplifier", "Divider-biased NPN, Rc 2.2 k, Re 470 bypassed, 10 mV 1 kHz input, 10 k load.")
    s.add("VCC", "vdc", ["VCC", "0"], {"v": 12})
    s.add("V1", "vsin", ["SIG", "0"], {"amp": 0.01, "freq": 1000})
    s.add("RS", "res", ["SIG", "SRC"], {"r": 50})
    s.add("C1", "cap", ["SRC", "B"], {"c": 1e-5})
    s.add("R1", "res", ["VCC", "B"], {"r": 47000})
    s.add("R2", "res", ["B", "0"], {"r": 10000})
    s.add("RC", "res", ["VCC", "C"], {"r": 2200})
    s.add("Q1", "npn", ["C", "B", "E"], {"is": 1e-14, "bf": 200, "br": 2, "vaf": 100, "rb": 10, "cje": 1e-11, "cjc": 5e-12})
    s.add("RE", "res", ["E", "0"], {"r": 470})
    s.add("CE", "cap", ["E", "0"], {"c": 1e-4})
    s.add("C2", "cap", ["C", "OUT"], {"c": 1e-5})
    s.add("RL", "res", ["OUT", "0"], {"r": 10000})
    s.probe("V out", "OUT")
    s.write([op(), tran(3e-3, 1e-6), ac("V1", 10, 1e8, 20)], "Gummel-Poon subset (is, bf, br, vaf, rb, cje, cjc) in op, transient and AC.")

    # 13. BJT differential pair with PNP mirror load
    s = Sch("bjt_diffpair", "BJT differential pair, PNP mirror load", "NPN pair with a 1 mA tail and a PNP current-mirror load; sweep of the differential input.")
    s.add("VCC", "vdc", ["VCC", "0"], {"v": 12})
    s.add("VEE", "vdc", ["0", "VEE"], {"v": 12})
    s.add("VIN", "vdc", ["INP", "0"], {"v": 0})
    s.add("Q1", "npn", ["C1", "INP", "TAIL"], {"is": 1e-14, "bf": 150, "vaf": 80})
    s.add("Q2", "npn", ["OUT", "0", "TAIL"], {"is": 1e-14, "bf": 150, "vaf": 80})
    s.add("Q3", "pnp", ["C1", "C1", "VCC"], {"is": 1e-14, "bf": 80, "vaf": 60})
    s.add("Q4", "pnp", ["OUT", "C1", "VCC"], {"is": 1e-14, "bf": 80, "vaf": 60})
    s.add("I1", "idc", ["VEE", "TAIL"], {"i": 1e-3})
    s.add("RL", "res", ["OUT", "0"], {"r": 100000})
    s.probe("V out", "OUT")
    s.write([op(), dc("VIN", -0.1, 0.1, 0.002), ac("VIN", 1, 1e6, 10)], "High-gain node: NPN and PNP Gummel-Poon with Early effect; the sweep crosses the balanced point.")

    # 14. NMOS inverter, resistor load
    s = Sch("nmos_inverter", "NMOS inverter, resistor load", "Level-1 NMOS (vto 1, kp 1 mA/V^2) with 10 kOhm pull-up, pulse input and 10 pF load.")
    s.add("VDD", "vdc", ["VDD", "0"], {"v": 5})
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 5, "delay": 1e-7, "rise": 2e-8, "fall": 2e-8, "width": 1e-6, "period": 2e-6})
    s.add("RD", "res", ["VDD", "OUT"], {"r": 10000})
    s.add("M1", "nmos", ["OUT", "IN", "0"], {"vto": 1, "kp": 1e-3, "lambda": 0.02})
    s.add("CL", "cap", ["OUT", "0"], {"c": 1e-11})
    s.probe("V out", "OUT")
    s.write([op(), tran(2.5e-6, 2e-10), dc("V1", 0, 5, 0.02)], "MOS level 1: cutoff, saturation and triode regions with lambda.")

    # 15. PMOS inverter
    s = Sch("pmos_inverter", "PMOS inverter, resistor load", "Level-1 PMOS (vto -1) with 10 kOhm pull-down.")
    s.add("VDD", "vdc", ["VDD", "0"], {"v": 5})
    s.add("V1", "vdc", ["IN", "0"], {"v": 0})
    s.add("M1", "pmos", ["OUT", "IN", "VDD"], {"vto": -1, "kp": 5e-4, "lambda": 0.02})
    s.add("RD", "res", ["OUT", "0"], {"r": 10000})
    s.probe("V out", "OUT")
    s.write([op(), dc("V1", 0, 5, 0.02)], "PMOS polarity handling of the level-1 equations.")

    # 16. CMOS inverter transfer + transient
    s = Sch("cmos_inverter", "CMOS inverter", "Level-1 NMOS + PMOS inverter: transfer curve and switching into 1 pF.")
    s.add("VDD", "vdc", ["VDD", "0"], {"v": 5})
    s.add("V1", "vdc", ["IN", "0"], {"v": 0})
    s.add("MN", "nmos", ["OUT", "IN", "0"], {"vto": 1, "kp": 2e-4, "lambda": 0.01})
    s.add("MP", "pmos", ["OUT", "IN", "VDD"], {"vto": -1, "kp": 2e-4, "lambda": 0.01})
    s.add("V2", "vpulse", ["IN2", "0"], {"v1": 0, "v2": 5, "delay": 1e-8, "rise": 1e-9, "fall": 1e-9, "width": 5e-8, "period": 1e-7})
    s.add("MN2", "nmos", ["OUT2", "IN2", "0"], {"vto": 1, "kp": 2e-4, "lambda": 0.01})
    s.add("MP2", "pmos", ["OUT2", "IN2", "VDD"], {"vto": -1, "kp": 2e-4, "lambda": 0.01})
    s.add("CL", "cap", ["OUT2", "0"], {"c": 1e-12})
    s.probe("V out", "OUT")
    s.write([op(), dc("V1", 0, 5, 0.01), tran(2e-7, 2e-10)], "Transfer curve through the high-gain switching point; both devices saturated at mid-rail.")

    # 17. NMOS common-source AC
    s = Sch("nmos_cs_ac", "NMOS common-source amplifier", "Gate divider bias, Rd 4.7 k, source resistor bypassed, with gate capacitances.")
    s.add("VDD", "vdc", ["VDD", "0"], {"v": 12})
    s.add("V1", "vsin", ["SIG", "0"], {"amp": 0.05, "freq": 10000})
    s.add("CIN", "cap", ["SIG", "G"], {"c": 1e-6})
    s.add("R1", "res", ["VDD", "G"], {"r": 200000})
    s.add("R2", "res", ["G", "0"], {"r": 100000})
    s.add("RD", "res", ["VDD", "D"], {"r": 4700})
    s.add("M1", "nmos", ["D", "G", "S"], {"vto": 2, "kp": 2e-3, "lambda": 0.01, "cgs": 1e-10, "cgd": 2e-11})
    s.add("RS", "res", ["S", "0"], {"r": 1000})
    s.add("CS", "cap", ["S", "0"], {"c": 1e-5})
    s.probe("V drain", "D")
    s.write([op(), ac("V1", 10, 1e8, 20), tran(3e-4, 2e-7)], "Small-signal gm and gds of level 1, with external gate capacitances (Miller pole).")

    # 18. JFETs
    s = Sch("jfet", "JFET amplifier and follower", "Self-biased N-JFET common source (Rs 1 k) and a P-JFET source follower.")
    s.add("VDD", "vdc", ["VDD", "0"], {"v": 15})
    s.add("VNEG", "vdc", ["0", "VNEG"], {"v": 15})
    s.add("V1", "vsin", ["SIG", "0"], {"amp": 0.1, "freq": 1000})
    s.add("RG", "res", ["SIG", "G"], {"r": 1000})
    s.add("J1", "njf", ["D", "G", "S"], {"vto": -2, "beta": 1e-3, "lambda": 0.01})
    s.add("RD", "res", ["VDD", "D"], {"r": 3300})
    s.add("RS", "res", ["S", "0"], {"r": 1000})
    s.add("J2", "pjf", ["VNEG", "SIG", "S2"], {"vto": 2, "beta": 1e-3, "lambda": 0.01})
    s.add("RS2", "res", ["VDD", "S2"], {"r": 4700})
    s.probe("V drain", "D")
    s.write([op(), tran(3e-3, 2e-6), ac("V1", 10, 1e6, 10)], "Shichman-Hodges JFET (njf, pjf) with lambda.")

    # 19. controlled sources
    s = Sch("controlled_sources", "VCVS and VCCS", "E source (gain 10) and G source (gm 1 mS) driven by a sine through a divider.")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 1, "freq": 1000, "offset": 0.2})
    s.add("R1", "res", ["IN", "CTL"], {"r": 1000})
    s.add("R2", "res", ["CTL", "0"], {"r": 1000})
    s.add("E1", "vcvs", ["EOUT", "0", "CTL", "0"], {"gain": 10})
    s.add("RE", "res", ["EOUT", "0"], {"r": 1000})
    s.add("G1", "vccs", ["GOUT", "0", "CTL", "0"], {"gm": 1e-3})
    s.add("RG", "res", ["GOUT", "0"], {"r": 2000})
    s.add("CG", "cap", ["GOUT", "0"], {"c": 1e-7})
    s.probe("V e", "EOUT")
    s.write([op(), tran(3e-3, 2e-6), ac("V1", 10, 1e6, 10)], "Linear controlled sources (sign conventions of E and G).")

    # 20. coupled-inductor transformer
    s = Sch("xfmr", "Coupled-inductor transformer", "10 V 1 kHz into a 2:1 step-down transformer (k 0.99) with a 100 Ohm load.")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 10, "freq": 1000})
    s.add("RS", "res", ["IN", "P"], {"r": 1})
    s.add("T1", "xfmr", ["P", "0", "S", "SR"], {"lp": 1e-2, "ratio": 0.5, "k": 0.99})
    s.add("RL", "res", ["S", "SR"], {"r": 100})
    s.add("RG", "res", ["SR", "0"], {"r": 1})
    s.probe("V sec", "S")
    s.write([tran(5e-3, 2e-6), ac("V1", 10, 1e6, 10)], "Mutual inductance (K element) and the primary / secondary branch currents.")

    # 21. switches
    s = Sch("switch", "Switches", "One closed and one open switch in a resistor bridge.")
    s.add("V1", "vdc", ["IN", "0"], {"v": 5})
    s.add("R1", "res", ["IN", "A"], {"r": 1000})
    s.add("S1", "switch", ["A", "B"], {"closed": 1, "ron": 0.5, "roff": 1e9})
    s.add("R2", "res", ["B", "0"], {"r": 1000})
    s.add("S2", "switch", ["A", "C"], {"closed": 0, "ron": 0.5, "roff": 1e8})
    s.add("R3", "res", ["C", "0"], {"r": 1000})
    s.write([op(), dc("V1", 0, 5, 0.25)], "Static switch states map to ron / roff resistors.")

    # 22. pulse and PWL sources
    s = Sch("pulse_pwl", "Pulse and PWL sources", "A pulse with delay, unequal rise / fall, and a PWL ramp-hold-drop, each into an RC.")
    s.add("V1", "vpulse", ["P", "0"], {"v1": -1, "v2": 3, "delay": 2e-5, "rise": 5e-6, "fall": 2e-5, "width": 3e-5, "period": 1e-4})
    s.add("R1", "res", ["P", "PO"], {"r": 1000})
    s.add("C1", "cap", ["PO", "0"], {"c": 1e-8})
    s.add("V2", "vpwl", ["W", "0"], {"points": [[0, 0], [5e-5, 2], [1.2e-4, 2], [1.3e-4, -1], [2e-4, 0.5]]})
    s.add("R2", "res", ["W", "WO"], {"r": 2200})
    s.add("C2", "cap", ["WO", "0"], {"c": 4.7e-9})
    s.probe("V pulse RC", "PO")
    s.write([tran(3e-4, 2e-7)], "Breakpoints at every pulse / PWL corner; the time step must land on them.")

    # 23. current sources
    s = Sch("current_sources", "Current sources", "DC current source into R, and a sine current source into R || C.")
    s.add("I1", "idc", ["A", "0"], {"i": 2e-3})
    s.add("R1", "res", ["A", "0"], {"r": 1500})
    s.add("I2", "isin", ["B", "0"], {"amp": 1e-3, "freq": 2000, "offset": 5e-4})
    s.add("R2", "res", ["B", "0"], {"r": 1000})
    s.add("C2", "cap", ["B", "0"], {"c": 1e-7})
    s.write([op(), tran(2e-3, 1e-6), ac("I2", 10, 1e6, 10)], "Direction convention: current leaves the + pin into the circuit (SPICE: n+ -> n- inside the source).")

    # 24. 50-node RC ladder
    s = Sch("rc_ladder50", "50-section RC ladder", "50 x (100 Ohm, 1 nF) ladder driven by 1 V AC.", cols=10)
    s.add("V1", "vdc", ["N0", "0"], {"v": 1})
    for k in range(1, 51):
        s.add(f"R{k}", "res", [f"N{k-1}", f"N{k}"], {"r": 100})
        s.add(f"C{k}", "cap", [f"N{k}", "0"], {"c": 1e-9})
    s.probe("V end", "N50")
    s.write([op(), ac("V1", 1e3, 1e8, 20)], "Large sparse AC solve: 50 nodes, attenuation reaches far below -100 dB.")

    # 25. BJT large-signal: PNP common emitter driven into clipping
    s = Sch("bjt_pnp_switch", "PNP switch with capacitances", "PNP high-side switch driven by a pulse through 4.7 kOhm, 1 kOhm load.")
    s.add("VCC", "vdc", ["VCC", "0"], {"v": 5})
    s.add("V1", "vpulse", ["DRV", "0"], {"v1": 5, "v2": 0, "delay": 1e-6, "rise": 1e-8, "fall": 1e-8, "width": 4e-6, "period": 1e-5})
    s.add("RB", "res", ["DRV", "B"], {"r": 4700})
    s.add("Q1", "pnp", ["OUT", "B", "VCC"], {"is": 1e-14, "bf": 100, "br": 3, "rb": 20, "cje": 2e-11, "cjc": 8e-12})
    s.add("RL", "res", ["OUT", "0"], {"r": 1000})
    s.probe("V out", "OUT")
    s.write([op(), tran(1e-5, 5e-9)], "Saturation, cutoff and charge storage in junction capacitances (cje, cjc).")

    # 26. LED (exported as a diode with the LED defaults) and a potentiometer divider
    s = Sch("led_pot", "LED drive and potentiometer", "Pulse into 220 Ohm and a red LED; a 10 k pot at 30 % feeding a load.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 5, "delay": 1e-4, "rise": 1e-6, "fall": 1e-6, "width": 4e-4, "period": 1e-3})
    s.add("R1", "res", ["IN", "A"], {"r": 220})
    s.add("D1", "led", ["A", "0"], {"color": "red"})
    s.add("V2", "vdc", ["S", "0"], {"v": 10})
    s.add("P1", "pot", ["S", "0", "W"], {"r": 10000, "pos": 0.3})
    s.add("RL", "res", ["W", "0"], {"r": 4700})
    s.probe("V led", "A")
    s.write([op(), dc("V1", 0, 5, 0.05), tran(1e-3, 1e-6)], "LED (is 1e-18, n 1.9, rs 2) and pot (two resistors split at pos).")

    # 27. transmission line: step into a 50 Ohm line with open, short, 25 Ohm and 100 Ohm loads
    s = Sch("tline_step", "Line reflections: open, short, 25 / 100 Ohm", "1 V step through 50 Ohm into four 50 Ohm, 5 ns lines ending open, shorted, 25 Ohm and 100 Ohm.", cols=4)
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 1, "delay": 2e-9, "rise": 2e-9, "fall": 2e-9, "width": 2e-8, "period": 1e-7})
    for k, (tag, rl) in enumerate([("OPEN", 1e9), ("SHORT", 0.001), ("R25", 25), ("R100", 100)]):
        s.add(f"RS{k}", "res", ["IN", f"A_{tag}"], {"r": 50})
        s.add(f"T{k}", "tline", [f"A_{tag}", "0", f"B_{tag}", "0"], {"z0": 50, "td": 5e-9, "len": 1})
        s.add(f"RL{k}", "res", [f"B_{tag}", "0"], {"r": rl})
    s.probe("V near (open)", "A_OPEN").probe("V far (open)", "B_OPEN")
    s.write([op(), tran(5e-8, 5e-12)], "Lossless line (ngspice T): incident 0.5 V, reflection coefficient (ZL - Z0)/(ZL + Z0) = +1, -1, -1/3, +1/3 seen one delay later at the far end and two delays later at the source.")

    # 28. lossy line: constant R (LTRA in ngspice) vs the engine's lumped-loss sections
    s = Sch("tline_lossy", "Lossy line vs LTRA", "1 V step through 50 Ohm into 20 m of 50 Ohm line with 0.5 Ohm/m (10 Ohm total) and a 100 Ohm load.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 1, "delay": 5e-9, "rise": 1e-9, "fall": 1e-9, "width": 1e-6, "period": 2e-6})
    s.add("RS", "res", ["IN", "A"], {"r": 50})
    s.add("T1", "tline", ["A", "0", "B", "0"], {"z0": 50, "len": 20, "vf": 0.66, "r": 0.5})
    s.add("RL", "res", ["B", "0"], {"r": 100})
    s.probe("V near", "A").probe("V far", "B")
    s.write([op(), tran(3.2e-7, 2e-10)], "Constant series R: ngspice LTRA (exact convolution) against the engine's lumped-loss Branin sections; DC exact, transient within tranTol.")
    with open(os.path.join(OUT, "tline_lossy.verify.json"), encoding="utf-8") as f:
        spec = json.load(f)
    spec["tranTol"] = 0.02
    with open(os.path.join(OUT, "tline_lossy.verify.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(spec, f, indent=1)
        f.write("\n")

    # 29. quarter-wave stubs, AC
    s = Sch("tline_stub_ac", "Quarter-wave stubs (AC)", "50 Ohm source into a 50 Ohm load with an open 2.5 ns stub (notch at 100 MHz), and a second branch with a shorted 2.5 ns stub (no loading at 100 MHz).")
    s.add("V1", "vsin", ["IN", "0"], {"amp": 1, "freq": 1e8})
    s.add("RS", "res", ["IN", "A"], {"r": 50})
    s.add("RL", "res", ["A", "0"], {"r": 50})
    s.add("T1", "tline", ["A", "0", "OPEN", "0"], {"z0": 50, "td": 2.5e-9, "len": 0.5})
    s.add("RO", "res", ["OPEN", "0"], {"r": 1e9})
    s.add("RS2", "res", ["IN", "C"], {"r": 50})
    s.add("RL2", "res", ["C", "0"], {"r": 50})
    s.add("T2", "tline", ["C", "0", "SH", "0"], {"z0": 75, "td": 2.5e-9, "len": 0.5})
    s.add("RSH", "res", ["SH", "0"], {"r": 0.01})
    s.probe("V notch", "A").probe("V pole", "C")
    s.write([op(), ac("V1", 1e6, 1e9, 50)], "Exact frequency-domain line: an open stub is a short at lambda/4 (deep notch), a shorted stub an open (no loading).")

    # 30. coupled pair: modal decomposition (B / F sources + one T per mode in ngspice)
    s = Sch("tline_diff", "Differential pair, modes", "Differential step with a common-mode part through 50 / 60 Ohm into a pair (Zodd 50, Zeven 75, unequal velocities) ending in 150 Ohm across and 100 / 30 Ohm to ground.", cols=4)
    s.add("VP", "vpulse", ["SP", "0"], {"v1": 0, "v2": 1.3, "delay": 1e-9, "rise": 3e-10, "fall": 3e-10, "width": 2e-8, "period": 1e-7})
    s.add("VN", "vpulse", ["SN", "0"], {"v1": 0, "v2": -0.7, "delay": 1e-9, "rise": 3e-10, "fall": 3e-10, "width": 2e-8, "period": 1e-7})
    s.add("R1", "res", ["SP", "A1"], {"r": 50})
    s.add("R2", "res", ["SN", "A2"], {"r": 60})
    s.add("T1", "tline_diff", ["A1", "A2", "B1", "B2", "0", "0"], {"z0o": 50, "z0e": 75, "len": 1, "vfo": 0.55, "vfe": 0.5, "r": 0.5})
    s.add("RT", "res", ["B1", "B2"], {"r": 150})
    s.add("RG1", "res", ["B1", "0"], {"r": 100})
    s.add("RG2", "res", ["B2", "0"], {"r": 30})
    s.probe("V B1", "B1").probe("V B2", "B2")
    s.write([op(), tran(4e-8, 2e-11)], "Even / odd modes with their own impedance and delay, mode conversion at the unbalanced far end, lumped conductor resistance (ngspice: modal T lines + B / F sources).")

    # 30b. the same pair without loss in AC (the engine's AC uses the exact distributed lossy modes,
    # the ngspice export lumps r at the ends, so AC is compared lossless)
    s = Sch("tline_diff_ac", "Differential pair, modes (AC)", "Lossless coupled pair (Zodd 50, Zeven 75, vf 0.55 / 0.5) driven single-ended through 50 Ohm, unbalanced far-end terminations.", cols=4)
    s.add("VP", "vsin", ["SP", "0"], {"amp": 1, "freq": 1e8})
    s.add("R1", "res", ["SP", "A1"], {"r": 50})
    s.add("R2", "res", ["A2", "0"], {"r": 60})
    s.add("T1", "tline_diff", ["A1", "A2", "B1", "B2", "0", "0"], {"z0o": 50, "z0e": 75, "len": 1, "vfo": 0.55, "vfe": 0.5})
    s.add("RT", "res", ["B1", "B2"], {"r": 150})
    s.add("RG1", "res", ["B1", "0"], {"r": 100})
    s.add("RG2", "res", ["B2", "0"], {"r": 30})
    s.probe("V B1", "B1").probe("V B2", "B2")
    s.write([op(), ac("VP", 1e6, 1e9, 20)], "Exact modal two-ports in AC: near- and far-end coupling of a pair with unequal mode velocities.")

    # 31. PCB microstrip from geometry (skin / dielectric cells: the same ladder in ngspice)
    s = Sch("tline_microstrip", "Microstrip from geometry", "30 cm of 3 mm microstrip on 1.6 mm FR4 (35 um copper, tan d 0.02) driven by a 1 ns edge through 25 Ohm into 5 pF.")
    s.add("V1", "vpulse", ["IN", "0"], {"v1": 0, "v2": 3.3, "delay": 1e-9, "rise": 1e-9, "fall": 1e-9, "width": 2e-8, "period": 1e-7})
    s.add("RS", "res", ["IN", "A"], {"r": 25})
    s.add("T1", "tline", ["A", "0", "B", "0"], {"len": 0.3, "w": 3e-3, "h": 1.6e-3, "t": 35e-6, "er": 4.5, "tand": 0.02}, variant="microstrip")
    s.add("CL", "cap", ["B", "0"], {"c": 5e-12})
    s.probe("V far", "B")
    s.write([op(), tran(3e-8, 2e-11)], "Geometry-mode line: Hammerstad-Jensen Z0 / delay with the conductor (R || L) and dielectric (R - C) loss cells, exported as the same ladder of T sections.")

    print("wrote", len([f for f in os.listdir(OUT) if f.endswith(".bsc")]), "circuits to", OUT)


# ---------------------------------------------------------------------------------------------------------------------
# Spec-driven suite (beta test suite, WP1): verification/gen/*.json -> verification/circuits/gen/<id>.bsc + .verify.json
#
#   python verification/tools/gen_suite.py --specs [spec.json ...]   write the generated suite (all specs by default)
#   python verification/tools/gen_suite.py --specs --check           exit 1 when a written file is not what the specs give
#   python verification/tools/gen_suite.py --specs --list            one line per circuit: id, priority, reference, expect, start, covers
#
# Pins come from verification/gen/pins.json (the editor's own pin positions, node verification/tools/dump_pins.mjs),
# so every part is drawn as its real symbol. Each part sits in its own cell, a 2-unit stub leaves every pin and ends in
# a net label or a ground symbol. Catalog defaults are merged under the spec's parameters unless the spec says
# "catalogDefaults": false. Closed-form `expect` values are Python expressions evaluated here; the sidecar keeps the
# number and the formula. verification/gen/README.md lists the spec keys.
# ---------------------------------------------------------------------------------------------------------------------
import itertools
import sys

GEN = os.path.join(os.path.dirname(HERE), "gen")
GEN_OUT = os.path.join(OUT, "gen")
K_B = 1.380649e-23
Q_E = 1.602176634e-19
T0K = 273.15
_PINS = None


def _pins():
    global _PINS
    if _PINS is None:
        with open(os.path.join(GEN, "pins.json"), encoding="utf-8") as f:
            _PINS = json.load(f)["types"]
    return _PINS


def part_row(t, v):
    types = _pins()
    if t not in types:
        raise KeyError(f"part type {t} is not in pins.json")
    vs = types[t]["variants"]
    if v is None:
        v = types[t]["defaultVariant"] or ("" if "" in vs else next(iter(vs)))
    if v not in vs:
        raise KeyError(f"{t} has no variant {v} (pins.json: {sorted(vs)})")
    return v, vs[v]


def _subst(o, env):
    if isinstance(o, str):
        if o.startswith("{") and o.endswith("}") and o[1:-1] in env:
            return env[o[1:-1]]
        if "{" in o:
            try:
                return o.format(**env)
            except (KeyError, IndexError, ValueError):
                return o
        return o
    if isinstance(o, dict):
        return {k: _subst(x, env) for k, x in o.items()}
    if isinstance(o, list):
        return [_subst(x, env) for x in o]
    return o


def _expand(items):
    """Lists with `each` templates: {"each": {"name": [values]}, "part": {...}} (product of the lists, or "zip": true)."""
    out = []
    for item in items:
        if not isinstance(item, dict) or "each" not in item:
            out.append(item)
            continue
        keys = list(item["each"])
        lists = [item["each"][k] for k in keys]
        combos = list(zip(*lists)) if item.get("zip") else list(itertools.product(*lists))
        for k, combo in enumerate(combos):
            env = dict(zip(keys, combo))
            env["k"] = k
            out.append(_subst(item["part"] if "part" in item else item["item"], env))
    return out


def _env(spec):
    env = {"math": math, "pi": math.pi, "exp": math.exp, "log": math.log, "log10": math.log10, "sqrt": math.sqrt,
           "tanh": math.tanh, "atan": math.atan, "cosh": math.cosh, "sinh": math.sinh, "acosh": math.acosh, "tan": math.tan, "sin": math.sin, "cos": math.cos, "floor": math.floor, "ceil": math.ceil,
           "k_B": K_B, "q_e": Q_E, "T0K": T0K, "min": min, "max": max, "abs": abs, "round": round}
    for name, val in spec.get("vars", {}).items():
        env[name] = eval(val, env) if isinstance(val, str) else val
    return env


def _tol(e):
    t = e.pop("tol", None)
    if t is None:
        return
    if isinstance(t, str) and t.endswith("%"):
        e["rel"] = float(t[:-1]) / 100
    else:
        e["abs"] = float(t)


def _stub(o):
    x, y = o
    if abs(x) >= abs(y) and x != 0:
        return (2 if x > 0 else -2, 0)
    if y != 0:
        return (0, 2 if y > 0 else -2)
    return (0, 2)


def build_spec(spec):
    """One spec -> (bsc doc, sidecar, reference netlist text or None)."""
    env = _env(spec)
    parts = _expand(spec["parts"])
    out, wires, labels = [], [], []
    ng = 0
    cols = spec.get("cols", 6)
    used = set()
    allpins = set()
    x0, y0, row_h, col = 0, 0, 0, 0
    placed = []
    for q in parts:
        t = q["type"]
        if t not in _pins() and q.get("offs"):
            # a part type the editor has no symbol for (bsrc, the behavioural source of vendor networks): its pins are
            # the spec's `offs`, and it has no catalog defaults
            v, row = q.get("variant"), {"pins": q["offs"], "names": [str(k) for k in range(len(q["offs"]))], "params": {}}
        else:
            v, row = part_row(t, q.get("variant"))
        offs = q.get("offs") or row["pins"]
        if len(offs) != len(q["nets"]):
            raise ValueError(f"{spec['id']}: {q['id']} ({t}:{v}) has {len(offs)} pins {row['names']}, the spec gives {len(q['nets'])} nets")
        xs = [o[0] for o in offs]
        ys = [o[1] for o in offs]
        w = max(xs) - min(xs) + 8
        h = max(ys) - min(ys) + 8
        if col >= cols:
            x0, y0, row_h, col = 0, y0 + row_h, 0, 0
        cx, cy = x0 - min(xs) + 4, y0 - min(ys) + 4
        x0 += w + 2
        row_h = max(row_h, h + 2)
        col += 1
        placed.append((q, t, v, row, offs, cx, cy))
        for o in offs:
            allpins.add((cx + o[0], cy + o[1]))
    for q, t, v, row, offs, cx, cy in placed:
        p = {}
        if spec.get("catalogDefaults", True) and not q.get("noDefaults") and t in _pins():
            p.update(_pins()[t]["params"] or {})
            p.update(row.get("vparams") or {})
        for key, val in q.get("p", {}).items():
            p[key] = float(eval(val[1:], dict(env))) if isinstance(val, str) and val.startswith("=") else val
        pins = [[cx + o[0], cy + o[1]] for o in offs]
        part = {"id": q["id"], "type": t, "pins": pins, "p": p}
        if v:
            part["variant"] = v
        out.append(part)
        xs = [o[0] for o in offs]
        ys = [o[1] for o in offs]
        for o, net in zip(offs, q["nets"]):
            a = (cx + o[0], cy + o[1])
            # the stub leaves along the dominant axis of the pin offset; if that runs into another pin or stub, out of
            # the side of the part's pin box the pin sits on
            tries = [_stub(o)]
            tries += [d for c, d in ((o[0] == max(xs), (2, 0)), (o[0] == min(xs), (-2, 0)), (o[1] == min(ys), (0, -2)), (o[1] == max(ys), (0, 2))) if c]
            b = None
            for dx, dy in tries:
                e = (a[0] + dx, a[1] + dy)
                mid = (a[0] + dx // 2, a[1] + dy // 2)
                if e not in used and e not in allpins and mid not in allpins:
                    b = e
                    break
            if b is None:
                raise ValueError(f"{spec['id']}: no free stub for pin {a} of {q['id']}")
            used.add(b)
            if net is None or net == "":
                continue
            wires.append([a[0], a[1], b[0], b[1]])
            if net == "0":
                ng += 1
                out.append({"id": f"GND{ng}", "type": "gnd", "pins": [list(b)]})
            else:
                labels.append({"name": net, "at": list(b)})
    doc = {"bsc": 1, "name": spec.get("title", spec["id"]), "category": "Verification", "description": spec.get("note", ""), "parts": out, "wires": wires, "labels": labels, "probes": []}
    # power flags (with a voltage: an ideal source to ground) on the first label of their net
    flags = []
    for fl in spec.get("flags", []):
        at = next((l["at"] for l in labels if l["name"] == fl["net"]), None)
        if at is None:
            raise ValueError(f"{spec['id']}: flag {fl['net']} has no label of that name")
        flags.append(dict({"net": fl["net"], "at": at, "style": "bar"}, **{k: v for k, v in fl.items() if k != "net"}))
    if flags:
        doc["power"] = flags
    for k in ("sim", "power", "globals"):
        if k in spec:
            doc[k] = spec[k]
    side = {"note": spec.get("note", ""), "priority": spec.get("priority", "P1"), "group": spec.get("group", ""), "covers": spec.get("covers", []), "analyses": spec["analyses"]}
    for k in ("signals", "tranTol", "reltol", "options", "method", "knownDifferences", "periodicFrom", "noiseTol", "bug"):
        if k in spec:
            side[k] = spec[k]
    ref = spec.get("reference", "ngspice")
    if ref != "ngspice":
        side["reference"] = ref
    netlist = None
    if ref == "netlist":
        side["referenceNetlist"] = spec["id"] + ".ref.cir"
        netlist = "\n".join(spec["referenceNetlist"]) + "\n"
    exps = []
    for e in _expand(spec.get("expect", [])):
        e = dict(e)
        _tol(e)
        for key in ("value", "min", "max", "at", "from", "to", "level"):
            if isinstance(e.get(key), str):
                expr = e[key]
                e[key] = float(eval(expr, dict(env)))
                if key == "value" and not e.get("formula"):
                    e["formula"] = expr
        exps.append(e)
    if exps:
        side["expect"] = exps
    return doc, side, netlist


def load_specs(files):
    specs = []
    for f in files:
        with open(f, encoding="utf-8") as fh:
            d = json.load(fh)
        for s in d if isinstance(d, list) else [d]:
            if "forEach" in s:
                keys = list(s["forEach"])
                lists = [s["forEach"][k] for k in keys]
                rest = {k: v for k, v in s.items() if k != "forEach"}
                for combo in zip(*lists):
                    specs.append(_subst(rest, dict(zip(keys, combo))))
            else:
                specs.append(s)
    ids = [s["id"] for s in specs]
    dup = sorted({i for i in ids if ids.count(i) > 1})
    if dup:
        raise ValueError(f"duplicate spec ids: {dup}")
    return specs


def start_modes(spec):
    """The transient start modes the spec exercises (the `start` axis of the coverage list): `uic` when a capacitor or
    inductor sets `ic`, so the transient starts with no operating point and every node at 0 V (like ngspice
    `.tran ... uic`); else `dc`, the transient starting from the DC operating point."""
    for q in _expand(spec.get("parts", [])):
        if q.get("type") in ("cap", "ind") and "ic" in (q.get("p") or {}):
            return ["uic"]
    return ["dc"]


def cover_starts(spec):
    """The start modes the spec's `covers` entries name; a name that is not dc / uic is an error."""
    out = []
    for c in spec.get("covers", []) or []:
        for s in c.get("start", []) or []:
            if s not in ("dc", "uic"):
                raise ValueError(f"{spec['id']}: covers start {s!r} is not dc or uic")
            if s not in out:
                out.append(s)
    return out


def gen_specs(argv):
    check = "--check" in argv
    listing = "--list" in argv
    files = [a for a in argv if not a.startswith("--")]
    if not files:
        files = sorted(os.path.join(GEN, f) for f in os.listdir(GEN) if f.endswith(".json") and f != "pins.json")
    specs = load_specs(files)
    os.makedirs(GEN_OUT, exist_ok=True)
    stale = []
    counts = {}
    for spec in specs:
        if not spec["id"].startswith("gen_"):
            raise ValueError(f"{spec['id']}: generated circuit ids start with gen_")
        start = start_modes(spec)
        named = cover_starts(spec)
        if named and set(named) != set(start):
            raise ValueError(f"{spec['id']}: covers start {named} does not match the circuit's start mode {start} (a cap or inductor with ic starts with uic)")
        doc, side, net = build_spec(spec)
        pr = side["priority"]
        counts[pr] = counts.get(pr, 0) + 1
        if listing:
            cov = ";".join(f"{c.get('type')}:{','.join(map(str, c.get('variant', []) or []))}" for c in side["covers"])
            print(f"{spec['id']}\t{pr}\t{side.get('reference', 'ngspice')}\t{len(side.get('expect', []))}\t{','.join(start)}\t{cov}")
            continue
        files_out = [(spec["id"] + ".bsc", json.dumps(doc, indent=1) + "\n"), (spec["id"] + ".verify.json", json.dumps(side, indent=1) + "\n")]
        if net is not None:
            files_out.append((spec["id"] + ".ref.cir", net))
        for name, text in files_out:
            path = os.path.join(GEN_OUT, name)
            if check:
                old = open(path, encoding="utf-8").read() if os.path.exists(path) else None
                if old != text:
                    stale.append(name)
            else:
                with open(path, "w", encoding="utf-8", newline="\n") as f:
                    f.write(text)
    if listing:
        return 0
    known = {s["id"] for s in specs}
    extra = sorted(f for f in os.listdir(GEN_OUT) if f.split(".")[0] not in known)
    if check:
        ok = not stale and not extra
        msg = f"{len(specs)} generated circuits match their specs" if ok else f"stale {stale[:6]}, extra {extra[:6]}: run python verification/tools/gen_suite.py --specs"
        print(json.dumps({"id": "wp1-gen-current", "ok": ok, "skip": False, "ms": 0, "msg": msg}))
        return 0 if ok else 1
    if len(files) == len([f for f in os.listdir(GEN) if f.endswith(".json") and f != "pins.json"]):
        for f in extra:
            os.remove(os.path.join(GEN_OUT, f))
    print("wrote", len(specs), "circuits to", GEN_OUT, dict(sorted(counts.items())))
    return 0


if __name__ == "__main__":
    if "--specs" in sys.argv:
        sys.exit(gen_specs([a for a in sys.argv[1:] if a != "--specs"]))
    main()
