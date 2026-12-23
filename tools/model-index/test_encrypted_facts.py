"""Tests for encrypted_facts.py, the datasheet key-figure extractor.

Run: python -I tools/model-index/test_encrypted_facts.py

Every family is tested on a datasheet that covers several parts in one table: a value must be tied to the part's own
row (or its own condition), never the first row of the table. The snippets have the same markdown table shape as the
md corpus the extractor reads; they are synthetic, so the tests run without the corpus.
"""
import importlib.util
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("encrypted_facts", os.path.join(HERE, "encrypted_facts.py"))
E = importlib.util.module_from_spec(spec)
spec.loader.exec_module(E)


def values(fn, lines, mpn, pins=()):
    v, miss = fn(lines, mpn, pins)
    return {k: x["v"] for k, x in v.items()}, {k: x["line"] for k, x in v.items()}, miss


def at(lines, text):
    """Index of the first line that contains `text` (the line provenance the extractor must cite)."""
    return next(i for i, l in enumerate(lines) if text in l)


class GateDriver(unittest.TestCase):
    # LM5100A/B/C and LM5101A/B/C share one input table: 25 C typical first in the merged MIN/TYP cell, the
    # over-temperature limit second. The hysteresis rows are 500 mV for LM5100 and 50 mV for LM5101.
    LM510X = [
        "**LM5100A, LM5100B, LM5100C, LM5101A, LM5101B, LM5101C**",
        "### 7.5 Electrical Characteristics",
        "||PARAMETER|TEST C|ONDITIONS|MIN<br>TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|**INPUT PINS**|||||||",
        "|VIL|Input voltage threshold<br>LM5100A/B/C|Rising Edge|TJ = 25C<br>TJ = -40C to 125C|5.4<br>4.5|6.3|V|",
        "|VIL|Input voltage threshold<br>LM5101A/B/C|Rising Edge|TJ = 25C<br>TJ = -40C to 125C|1.8<br>1.3|2.3|V|",
        "|VIHYS|Input voltage hysteresis<br>LM5100A/B/C|||500||mV|",
        "|VIHYS|Input voltage hysteresis<br>LM5101A/B/C|||50||mV|",
        "|**SUPPLY**|||||||",
        "|UVLO|VDD UVLO threshold|Rising||6.9||V|",
        "|VHYS|VDD hysteresis|||0.5||V|",
        "|IO+|Peak source current|||2||A|",
        "|IO-|Peak sink current|||2||A|",
        "|TPD|Propagation delay|||25||ns|",
    ]

    def test_lm5100_and_lm5101_rows(self):
        pins = ["HB", "HI", "HO", "HS", "LI", "LO", "Vdd", "Vss"]
        for mpn, vth, vhys, row_vth, row_vhys in [
            ("LM5100B", 5.4, 0.5, "5.4<br>4.5", "|VIHYS|Input voltage hysteresis<br>LM5100A/B/C|||500||mV|"),
            ("LM5100C", 5.4, 0.5, "5.4<br>4.5", "|VIHYS|Input voltage hysteresis<br>LM5100A/B/C|||500||mV|"),
            ("LM5101A", 1.8, 0.05, "1.8<br>1.3", "|VIHYS|Input voltage hysteresis<br>LM5101A/B/C|||50||mV|"),
            ("LM5101B", 1.8, 0.05, "1.8<br>1.3", "|VIHYS|Input voltage hysteresis<br>LM5101A/B/C|||50||mV|"),
            ("LM5101C", 1.8, 0.05, "1.8<br>1.3", "|VIHYS|Input voltage hysteresis<br>LM5101A/B/C|||50||mV|"),
        ]:
            v, ln, _ = values(E.gate_driver, self.LM510X, mpn, pins)
            self.assertEqual(v["vth"], vth, mpn)
            self.assertAlmostEqual(v["vhys"], vhys, places=9, msg=mpn)
            self.assertEqual(ln["vth"], at(self.LM510X, row_vth), mpn)
            self.assertEqual(ln["vhys"], at(self.LM510X, row_vhys), mpn)

    # LM5134A/B: the A hysteresis value sits on the continuation line above the LM5134B row; the turn-on propagation
    # delay row is OCR-garbled and its 25 C typical is 17 ns (the turn-off row is 12 ns).
    LM5134 = [
        "**LM5134A, LM5134B**",
        "## Electrical Characteristics",
        "||PARAMETER|TEST|CONDITIONS|MIN<br>TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|**LOGIC INPUT**|||||||",
        "|||LM5134A||0.9|||",
        "|VHYS|Logic-input hysteresis|LM5134B||0.68||V|",
        "|UVLO|VDD undervoltage lockout|VDD rising||3.6||V|",
        "||VDD undervoltage lockout<br>hysteresis|||0.36||V|",
        "|**OUTPUT**|||||||",
        "||OUT turnon propagation|TJ = 25C||17|||",
        "|tD-ON|delay|CL = 1000 pF|TJ = -40C to 125C||40|ns|",
        "||OUT turnoff propagation|TJ = 25C||12|||",
        "|tD-OFF|delay|CL = 1000 pF|TJ = -40C to 125C||25|ns|",
    ]

    def test_lm5134a_and_lm5134b_rows(self):
        pins = ["VDD", "PILOT", "OUT", "IN", "INB", "VSS"]
        a, la, _ = values(E.gate_driver, self.LM5134, "LM5134A_TRANS", pins)
        b, lb, _ = values(E.gate_driver, self.LM5134, "LM5134B", pins)
        self.assertAlmostEqual(a["vhys"], 0.9, places=9)
        self.assertAlmostEqual(b["vhys"], 0.68, places=9)
        self.assertEqual(la["vhys"], at(self.LM5134, "|||LM5134A||0.9|||"))
        self.assertEqual(lb["vhys"], at(self.LM5134, "|VHYS|Logic-input hysteresis|LM5134B||0.68||V|"))
        # both parts share the one turn-on row and do not take the turn-off row
        self.assertEqual(a["tpd"], 17.0)
        self.assertEqual(b["tpd"], 17.0)
        self.assertEqual(la["tpd"], at(self.LM5134, "OUT turnon propagation"))
        self.assertNotIn("vth", a, "0.67 x VDD is not a threshold voltage")

    # UCD7138: VCC(ON) / VCC(OFF) / VCC(hys) rows with separate MIN/TYP/MAX columns.
    UCD = [
        "**UCD7138**",
        "## Electrical Characteristics",
        "||PARAMETER|TEST CONDITIONS|MIN|TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|**UNDERVOLTAGE LOCKOUT SECTION (UVLO)**|||||||",
        "|VCC(ON)|VCC turnon threshold||3.30|3.80|4.30|V|",
        "|VCC(OFF)|VCC turnoff threshold||3.10|3.56|4.02|V|",
        "|VCC(hys)|UVLO hysteresis|VCC(hys) = VCC(ON) - VCC(OFF)||0.24||V|",
    ]

    def test_ucd7138_uvlo_rows(self):
        v, ln, _ = values(E.gate_driver, self.UCD, "UCD7138_TRANS", ["CTRL", "DTC", "GND", "IN", "OUT", "VCC", "VD"])
        self.assertAlmostEqual(v["vdd_uvlo"], 3.80, places=9)
        self.assertAlmostEqual(v["vdd_off"], 3.56, places=9)
        self.assertAlmostEqual(v["vdd_hys"], 0.24, places=9)
        self.assertEqual(ln["vdd_uvlo"], at(self.UCD, "VCC(ON)"))
        self.assertEqual(ln["vdd_off"], at(self.UCD, "VCC(OFF)"))
        self.assertEqual(ln["vdd_hys"], at(self.UCD, "VCC(hys)"))


class Diode(unittest.TestCase):
    # TVS0500 / TVS0701 share one device comparison table: each part's Vrwm, Vclamp, Ipp, leakage and polarity come
    # from its own row; the electrical table carries VBR and CJ for the family.
    TVS = [
        "**TVS0500, TVS0701**",
        "## 5 Device Comparison Table",
        "|**Device**|**Vrwm**|**Vclamp at Ipp**|**Ipp (8/20 us)**|**Vrwm leakage (nA)**|**Package Options**|**Polarity**|",
        "|---|---|---|---|---|---|---|",
        "|TVS0500|5|9.2|43|0.07|SON|Unidirectional|",
        "|TVS0701|7|11|30|0.25|DRB|Bidirectional|",
        "## 7.5 Electrical Characteristics",
        "||PARAMETER|TEST CONDITIONS|MIN|TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|VBR|Breakdown voltage|I = 1 mA||7.9||V|",
        "- Low Capacitance: 155 pF",
    ]

    def test_comparison_row_and_polarity_per_part(self):
        a, la, _ = values(E.two_terminal, self.TVS, "TVS0500_TRANS")
        b, lb, _ = values(E.two_terminal, self.TVS, "TVS0701_TRANS")
        self.assertEqual((a["vrwm"], a["vclamp"], a["ipp"]), (5.0, 9.2, 43.0))
        self.assertEqual(a["leak_nA"], 0.07)
        self.assertEqual(a["bidirectional"], 0.0)
        self.assertEqual((b["vrwm"], b["vclamp"], b["ipp"]), (7.0, 11.0, 30.0))
        self.assertEqual(b["leak_nA"], 0.25)
        self.assertEqual(b["bidirectional"], 1.0)
        self.assertEqual(la["vrwm"], at(self.TVS, "|TVS0500|5|9.2|43|0.07|SON|Unidirectional|"))
        self.assertEqual(lb["vrwm"], at(self.TVS, "|TVS0701|7|11|30|0.25|DRB|Bidirectional|"))
        # the shared electrical rows are used by both parts
        self.assertEqual(a["vbr"], 7.9)
        self.assertEqual(b["vbr"], 7.9)
        # the feature bullet and the VBR row are shared by the family in this doc
        self.assertEqual(a["cj"], 155.0)
        self.assertEqual(b["cj"], 155.0)


class Reference(unittest.TestCase):
    # REF6025 / REF6045 / REF6050 share one OUTPUT VOLTAGE table: each value is on the part's own row.
    REF = [
        "**REF6025, REF6045, REF6050**",
        "### Electrical Characteristics",
        "|**PARAMETER**|**TEST CONDITI**|**ONS**|**MIN**<br>**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|",
        "|**OUTPUT VOLTAGE**||||||",
        "||REF6025||2.5|||",
        "||REF6045||4.5|||",
        "||REF6050||5|||",
        "|VOUT|Output voltage|REF6045|4.5|4.52||V|",
        "|ISC|Short-circuit current|||10.5||mA|",
    ]

    def test_output_voltage_table_rows(self):
        pins = ["VIN", "EN", "FILT", "SS", "OUT_S", "OUT_F", "GND_F", "GND_S"]
        for mpn, vref, row in [("REF6025", 2.5, "||REF6025||2.5|||"), ("REF6045", 4.5, "||REF6045||4.5|||"), ("REF6050", 5.0, "||REF6050||5|||")]:
            v, ln, _ = values(E.reference, self.REF, mpn, pins)
            self.assertAlmostEqual(v["vref"], vref, places=9, msg=mpn)
            self.assertEqual(ln["vref"], at(self.REF, row), mpn)
            # the short-circuit current row carries no part name and is shared by all three
            self.assertAlmostEqual(v["ilim"], 0.0105, places=9, msg=mpn)

    # REF6045 / REF6050 share the line-regulation and supply-current rows: the merged MIN/TYP
    # column holds the typical alone beside the maximum, the variant cell "REF6045," continues into the next row, and
    # the 25 C typical of a variant group sits on the row above the line-regulation label row.
    REF_REG = [
        "**REF6025, REF6030, REF6033, REF6041, REF6045, REF6050**",
        "## 7.5 Electrical Characteristics",
        "||**PARAMETER**||**TEST CONDITION**|**S**|**MIN**<br>**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|---|",
        "||Output voltage accuracy||||-0.05%|0.05%||",
        "|**LINE AN**|**D LOAD REGULATION**|||||||",
        "|||REF6025|V05 V<=V<=55 V|TA= 25C|4|20||",
        "||||OUT+ . IN .|TA= -40C to +125C||30||",
        "|||REF6030,<br>||TA= 25C|4|20||",
        "|ΔVO(ΔVI)|Line regulation|REF6033,<br>REF6041,<br>REF6045|VOUT+ 0.25 V<=VIN <=5.5 V|TA= -40C to +125C||30|ppm/V|",
        "|||REF6050|V03 V<=V<=55 V|TA= 25C|7|60||",
        "||||OUT+ . IN .|TA= -40C to +125C||120||",
        "|||REF6025,<br>||TA= 25C|2|20||",
        "|||REF6030,|IL= 0 mA to 4 mA,|||||",
        "|||REF6033,<br>REF6041|VIN = VOUT+ 600 mV|TA= -40C to +125C||30||",
        "|ΔVO(ΔIL)|Load regulation, sourcing and sinking|REF6045|IL= 0 mA to 3.5 mA,|TA= 25C|2|20|ppm/mA|",
        "||||VIN = VOUT+ 600 mV|TA= -40C to +125C||30||",
        "|**PARAMETER**|**TEST CONDITI**|**ONS**|**MIN**<br>**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|",
        "||REF6025,<br>|TA= 25C|0.82|0.90||",
        "|ICC<br>Supply current|REF6045,<br>|TA= 25C|0.83|0.95||",
        "||REF6050<br>Active mode, VEN= 5 V|TA= -40C to +125C||1.15||",
    ]

    def test_iq_and_line_regulation_from_variant_group_rows(self):
        pins = ["VIN", "OUT_F", "GND_F", "EN", "SS", "FILT", "OUT_S", "GND_S"]
        v, ln, miss = values(E.reference, self.REF_REG, "REF6045", pins)
        self.assertAlmostEqual(v["iq"], 0.83e-3, places=12)
        self.assertEqual(ln["iq"], at(self.REF_REG, "|ICC<br>Supply current|REF6045,<br>|TA= 25C|0.83|0.95||"))
        self.assertAlmostEqual(v["lnr"], 4e-6, places=12)
        self.assertEqual(ln["lnr"], at(self.REF_REG, "|||REF6030,<br>||TA= 25C|4|20||"))
        self.assertNotIn("iq", miss)
        self.assertNotIn("lnr", miss)
        v, ln, miss = values(E.reference, self.REF_REG, "REF6050", pins)
        self.assertAlmostEqual(v["iq"], 0.83e-3, places=12)
        self.assertEqual(ln["iq"], at(self.REF_REG, "|ICC<br>Supply current|REF6045,<br>|TA= 25C|0.83|0.95||"))
        self.assertAlmostEqual(v["lnr"], 7e-6, places=12)
        self.assertEqual(ln["lnr"], at(self.REF_REG, "|||REF6050|V03 V<=V<=55 V|TA= 25C|7|60||"))
        self.assertNotIn("iq", miss)
        self.assertNotIn("lnr", miss)


class Mosfet(unittest.TestCase):
    # One part, several rows per figure: Rds(on) at VGS = 10 V and at 5 V, and V(BR)DSS at 25 C with the TJ = 150 C
    # limit on the continuation row. Each value must come from its own row.
    MOS = [
        "**NCV8411**",
        "## Electrical Characteristics",
        "|**Symbol**|**Parameter**||**Conditions**|**Min**|**Typ**|**Max**|**Units**|",
        "|---|---|---|---|---|---|---|---|",
        "|VGS(th)|Gate Threshold Voltage||VGS = VDS, ID = 1 mA|1.2|1.8|2.5|V|",
        "|RDS(on)|Drain-Source On Resistance|VGS = 10 V, ID = 5 A|||23|mOhm|",
        "|||VGS = 5 V, ID = 5 A|||28|mOhm|",
        "|V(BR)DSS|Drain-to-Source Breakdown Voltage|ID = 250 uA, VGS = 0 V|46|||V|",
        "|||TJ = 150 C||46|||",
        "|VSD|Source Drain Forward On Voltage|IS = 5 A, VGS = 0 V|||0.8||V|",
    ]

    def test_rds_rows_and_breakdown_temperature_row(self):
        v, ln, _ = values(E.mosfet, self.MOS, "NCV8411", ["D", "G", "S", "Tj"])
        self.assertAlmostEqual(v["vto"], 1.8, places=9)
        self.assertEqual(v["rds_vgs"], 10.0)
        self.assertAlmostEqual(v["rds_on"], 0.023, places=9)
        self.assertEqual(v["rds_vgs2"], 5.0)
        self.assertAlmostEqual(v["rds_on2"], 0.028, places=9)
        self.assertEqual(ln["rds_on"], at(self.MOS, "|RDS(on)|Drain-Source On Resistance|VGS = 10 V"))
        self.assertEqual(ln["rds_on2"], at(self.MOS, "|||VGS = 5 V, ID = 5 A|||28|mOhm|"))
        # the 25 C breakdown row, not the TJ = 150 C continuation row
        self.assertEqual(v["vbr"], 46.0)
        self.assertEqual(ln["vbr"], at(self.MOS, "|V(BR)DSS|Drain-to-Source Breakdown Voltage"))
        self.assertAlmostEqual(v["vsd"], 0.8, places=9)
        self.assertEqual(v["vsd_i"], 5.0)

    # 2N7002: an "Inverse Diode" table has its own Symbol / Value / Unit header, so it is not in
    # the MIN/TYP/MAX rows: the forward voltage drop 0.85 V typ at IF = 0.3 A, VGS = 0, Tj = 25 C is the body-diode VSD.
    INV = [
        "**2N7002**",
        "## Inverse Diode",
        "||Symbol|Value|Unit|",
        "|---|---|---|---|",
        "|Max. Forward Current (continuous)<br>at Tamb= 25 C|IF|0.3|A|",
        "|Forward Voltage Drop (typ.)<br>at VGS= 0, IF= 0.3 A, Tj= 25 C|VF|0.85|V|",
        "## Electrical Characteristics",
        "|**Symbol**|**Parameter**||**Conditions**|**Min**|**Typ**|**Max**|**Units**|",
        "|---|---|---|---|---|---|---|---|",
        "|VGS(th)|Gate Threshold Voltage||VGS = VDS, ID = 1 mA|1.2|1.8|2.5|V|",
        "|RDS(on)|Drain-Source On Resistance|VGS = 10 V, ID = 5 A|||5||Ohm|",
        "|Ciss|Input Capacitance||VDS = 25 V, VGS = 0 V||60||pF|",
    ]

    def test_inverse_diode_table_gives_vsd(self):
        v, ln, miss = values(E.mosfet, self.INV, "2N7002_0", ["1", "2", "3"])
        self.assertAlmostEqual(v["vsd"], 0.85, places=9)
        self.assertAlmostEqual(v["vsd_i"], 0.3, places=9)
        self.assertEqual(ln["vsd"], at(self.INV, "|Forward Voltage Drop (typ.)"))
        self.assertNotIn("vsd", miss)
        self.assertIn("crss", miss)
        self.assertIn("coss", miss)


class TriStateBuffer(unittest.TestCase):
    # SN74LVC125A switching table: one tpd row per supply; the record takes the 3.3 V row, not the 1.8 V or 5 V row.
    BUF = [
        "**SN74LVC125A**",
        "## 7.6 Switching Characteristics",
        "|**PARAMETER**|**FROM**|**TO**|**VCC**|**TA = 25C**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|---|---|",
        "|tpd|A|Y|1.8 V +- 0.15 V|1|4.5|11.8||",
        "|||2.5 V +- 0.2 V|1|2.7|5.8||",
        "|||3.3 V +- 0.3 V|1|2.5|4.6||",
        "|||5 V +- 0.5 V|1|1.9|3.4||",
    ]

    def test_tpd_row_is_the_3_3_v_row(self):
        lines = list(self.BUF)
        v, ln, _ = values(E.tri_buffer, lines, "SN74LVC125A_BUF", ["A", "OE", "Y", "VCC", "GND"])
        self.assertAlmostEqual(v["tpd"], 2.5, places=9)
        self.assertEqual(ln["tpd"], at(lines, "3.3 V +- 0.3 V"))


class LoadSwitch(unittest.TestCase):
    # TPS25942A / TPS25944A share one current-limit table: the I(LIM) rows for TPS25942 are used, the TPS25944-only
    # I(FAULT) row is not; the I(OS) short-circuit rows are flagged and not used as current-limit residuals.
    EFUSE = [
        "**TPS25942A, TPS25944A**",
        "## 7.5 Electrical Characteristics",
        "||PARAMETER|TEST CONDITIONS|MIN|TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|||R(ILIM)= 150 kOhm, (V(IN)- V(OUT)) = 1 V|0.53|0.58|0.63||",
        "|||R(ILIM)= 88.7 kOhm, (V(IN)- V(OUT)) = 1 V|0.9|0.99|1.07||",
        "|||R(ILIM)= 42.2 kOhm, (V(IN)- V(OUT)) = 1 V|1.92|2.08|2.25||",
        "||Current limit|R(ILIM)= 20 kOhm, (V(IN)- V(OUT)) = 1 V|4.09|4.45|4.81||",
        "|I(LIM)|I(LIM) for TPS25942|R(ILIM)= 16.9 kOhm, (V(IN)- V(OUT)) = 1 V|4.78|5.2|5.62|A|",
        "||I(FAULT) for TPS25944|R(ILIM)= OPEN, open resistor current limit|0.35|0.45|0.55||",
        "|I(OS)|Short-circuit current limit|R(ILIM)= 24.9 kOhm, V(VIN)= 12 V|3.21|3.49|3.77|A|",
        "|tCB|Circuit-breaker timeout|TPS25944 only||2.5||ms|",
    ]

    def test_efuse_variant_rows_and_ios_flag(self):
        pins = ["DMODE", "dVdT", "EN_UVLO", "FLTb", "GND", "ILIM", "IMON", "IN0", "OUT0", "OVP", "PAD", "PGOOD", "PGTH"]
        v, ln, _ = values(E.loadsw, self.EFUSE, "TPS25942A_TRANS", pins)
        self.assertAlmostEqual(v["ilim"], 0.58, places=9)
        self.assertAlmostEqual(v["r_ilim"], 150000.0, places=6)
        self.assertAlmostEqual(v["ilim2"], 0.99, places=9)
        self.assertAlmostEqual(v["ilim3"], 2.08, places=9)
        self.assertEqual(v["ilim_short"], 1.0)
        self.assertEqual(ln["ilim_short"], at(self.EFUSE, "|I(OS)|Short-circuit current limit"))
        # the TPS25944-only timeout row is not this part's figure, and no current-limit row comes from I(FAULT)
        self.assertNotIn("t_flt", v)
        self.assertNotIn("ilim4", v)

    # TPS2511: the CURRENT LIMIT heading row is the current limit; the two IOS rows below it are not residuals and
    # set the ilim_short flag. The output discharge is the RDCHG row, not the DP/DM shorting resistances.
    TPS2511 = [
        "**TPS2511**",
        "## 7.5 Electrical Characteristics",
        "||PARAMETER|TEST CONDITIONS|MIN|TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|**DISCHARGE**|||||||",
        "|RDCHG|Discharge resistance|VOUT = 4 V|400|500|630|Ohm|",
        "|**CURRENT LIMIT**|||||||",
        "|||R(ILIM_SET) = 44.2 kOhm|1060|1160|1270||",
        "|IOS|OUT short-circuit current limit|R(ILIM_SET) = 22.1 kOhm|2110|2300|2550|mA|",
        "|||R(ILIM_SET) = 16.9 kOhm|2760|3025|3330||",
        "|**BC 1.2 DCP MODE**|||||||",
        "|RDCHG_SHORT|Resistance between DP/DM and GND|VDP = 0.8 V|400|700|1300|kOhm|",
    ]

    def test_ios_rows_are_flagged_and_rdchg_is_not_a_short(self):
        pins = ["PWPD", "DM", "DP", "EN", "IN", "ILIM_SET", "OUT", "CS_B", "GND"]
        v, ln, _ = values(E.loadsw, self.TPS2511, "TPS2511", pins)
        self.assertAlmostEqual(v["ilim"], 1.16, places=9)
        self.assertAlmostEqual(v["r_ilim"], 44200.0, places=6)
        self.assertNotIn("ilim2", v, "the IOS rows are not current-limit residuals")
        self.assertEqual(v["ilim_short"], 1.0)
        self.assertEqual(ln["ilim_short"], at(self.TPS2511, "|IOS|OUT short-circuit current limit"))
        # the output discharge comes from the RDCHG row, not RDCHG_SHORT
        self.assertEqual(v["qod"], 1.0)
        self.assertAlmostEqual(v["rdis"], 500.0, places=6)
        self.assertEqual(ln["qod"], at(self.TPS2511, "|RDCHG|Discharge resistance"))

    # A plain load switch with a fixed current limit (IPS row under a CURRENT LIMIT heading): the limit and its
    # min/max bounds are kept; the IOS short-circuit row is skipped.
    TPS2530 = [
        "**TPS2530**",
        "## ELECTRICAL CHARACTERISTICS",
        "||PARAMETER|TEST CONDITIONS|MIN|TYP|MAX|UNIT|",
        "|---|---|---|---|---|---|---|",
        "|**CURRENT LIMIT**|||||||",
        "|IOS<br>(3)|Current-limit, See Figure 7|VIN = 3.3 V or 5 V|0.75|1|1.25|A|",
        "|tON|Output rise time|CL = 1 uF|||450||us|",
    ]

    def test_plain_load_switch_fixed_limit_rows(self):
        v, ln, _ = values(E.loadsw, self.TPS2530, "TPS2530_TRANS", ["FLT_B", "EN", "IN", "OUT", "GND"])
        self.assertAlmostEqual(v["ilim"], 1.0, places=9)
        self.assertAlmostEqual(v["ilim_min"], 0.75, places=9)
        self.assertAlmostEqual(v["ilim_max"], 1.25, places=9)
        self.assertEqual(ln["ilim"], at(self.TPS2530, "|IOS<br>(3)|Current-limit"))

    # TPS2511 / TPS2543: the headline is the EC table's default RILIM row (TPS2511:
    # RILIM_SET = 22.1 kOhm, 2.3 A; TPS2543: VILIM_SEL = VIN, RILIM_HI = 20 kOhm, 2.51 A); the IOS rows are the
    # current-limit rows and the other settings are rows 2-3.
    TPS2511_EC = [
        "**TPS2511**",
        "## 6.5 Electrical Characteristics",
        "Conditions are 4.5 V <= VIN <= 5.5 V, VEN = VIN and RILIM_SET = 22.1 kΩ. Typical values are at 25C.",
        "||**PARAMETER**|**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|",
        "|**CURRENT LIMIT**|||||||",
        "|||RILIM_SET = 44.2 kΩ|1060|1160|1270||",
        "|IOS|OUT short-circuit current limit|RILIM_SET = 22.1 kΩ|2110|2300|2550|mA|",
        "|||RILIM_SET = 16.9 kΩ|2760|3025|3330||",
        "|RDCHG|Discharge resistance|VOUT = 4 V|400|500|630|Ohm|",
    ]
    TPS2543_EC = [
        "**TPS2543**",
        "## Electrical Characteristics",
        "Unless otherwise noted: 4.5 V <= VIN <= 5.5 V, VEN = VIN, VILIM_SEL = VIN. RILIM_HI = 20 kΩ, RILIM_LO = 80.6 kΩ.",
        "||**PARAMETER**|**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|",
        "|**ILIMSEL**|**CURRENT LIMIT**||||||",
        "|||VILIM_SEL = 0 V, RILIM_LO = 210 kΩ|205|240|275||",
        "|||VILIM_SEL = 0 V, RILIM_LO = 80.6 kΩ|575|625|680||",
        "|IOS|OUT short circuit current limit|VILIM_SEL = 0 V, RILIM_LO = 22.1 kΩ|2120|2275|2430|mA|",
        "|||VILIM_SEL = VIN, RILIM_HI = 20 kΩ|2340|2510|2685||",
        "|||VILIM_SEL = VIN, RILIM_HI = 16.9 kΩ|2770|2970|3170||",
    ]

    def test_headline_is_the_ec_default_current_limit(self):
        v, ln, _ = values(E.loadsw, self.TPS2511_EC, "TPS2511", ["PWPD", "DM", "DP", "EN", "IN", "ILIM_SET", "OUT", "CS_B", "GND"])
        self.assertAlmostEqual(v["ilim"], 2.3, places=9)
        self.assertAlmostEqual(v["r_ilim"], 22100.0, places=6)
        self.assertEqual(ln["ilim"], at(self.TPS2511_EC, "|IOS|OUT short-circuit current limit|RILIM_SET = 22.1 kΩ|2110|2300"))
        self.assertAlmostEqual(v["ilim2"], 1.16, places=9)
        self.assertAlmostEqual(v["r_ilim2"], 44200.0, places=6)
        self.assertAlmostEqual(v["ilim3"], 3.025, places=9)
        self.assertAlmostEqual(v["r_ilim3"], 16900.0, places=6)
        self.assertEqual(v["ilim_ios"], 1.0)
        pins = ["IN", "DM_OUT", "DP_OUT", "ILIM_SEL", "EN", "CTL1", "CTL2", "CTL3", "STATUS_B", "DP_IN", "DM_IN", "OUT", "FAULT_B", "GND", "ILIM_HI", "ILIM_LO", "PWPD"]
        v, ln, _ = values(E.loadsw, self.TPS2543_EC, "TPS2543_TRANS", pins)
        self.assertAlmostEqual(v["ilim"], 2.51, places=9)
        self.assertAlmostEqual(v["r_ilim"], 20000.0, places=6)
        self.assertEqual(ln["ilim"], at(self.TPS2543_EC, "|VILIM_SEL = VIN, RILIM_HI = 20 kΩ|2340|2510"))
        self.assertAlmostEqual(v["ilim2"], 2.97, places=9)
        self.assertAlmostEqual(v["r_ilim2"], 16900.0, places=6)
        self.assertAlmostEqual(v["ilim3"], 0.24, places=9)
        self.assertAlmostEqual(v["r_ilim3"], 210000.0, places=6)
        self.assertEqual(v["ilim_ios"], 1.0)


class Supervisor(unittest.TestCase):
    # LM3722 / LM3723 / LM3724 share one table: the reset threshold rows are per ordering code, the output-type
    # rows name the part; LM3724 is open-drain (leakage row) and active-low.
    SUP = [
        "**LM3722, LM3723, LM3724**",
        "## Electrical Characteristics",
        "|**Symbol**|**Parameter**||**Conditions**|**Min**|**Typ**|**Max**|**Units**|",
        "|---|---|---|---|---|---|---|---|",
        "|VCC|VCC Range|||**1.0**||**5.5**|V|",
        "|VTH|Reset Threshold|LM3724-4.63||4.54<br>**4.50**|4.63|4.72<br>**4.75**|V|",
        "|||LM3724-3.08||3.03<br>**3.00**|3.08|3.14<br>**3.15**||",
        "|tRP|Reset Active Timeout Period|||**100**|190|**560**|ms|",
        "|VOH|RESET Output Voltage High<br>(LM3723)|1.8V < VCC < VTHmin, ISOURCE= 150uA|**0.8VCC**|||V|",
        "|IIN|RESET Output Leakage Current<br>(LM3724)|VCC> VTH, RESET = 5.5V|||**0.5**|uA|",
        "|3|RESET<br>LM3722/LM3724|Active-low output. RESET remains low while VCC is below the reset threshold voltage|||",
    ]

    def test_threshold_rows_and_output_type(self):
        pins = ["RESET_N", "VCC", "MR_N", "GND_1", "GND"]
        a, la, _ = values(E.supervisor, self.SUP, "LM3724_4P63_TRANS", pins)
        b, lb, _ = values(E.supervisor, self.SUP, "LM3724_3P08_TRANS", pins)
        self.assertAlmostEqual(a["vth"], 4.63, places=9)
        self.assertAlmostEqual(b["vth"], 3.08, places=9)
        self.assertEqual(la["vth"], at(self.SUP, "|VTH|Reset Threshold|LM3724-4.63"))
        self.assertEqual(lb["vth"], at(self.SUP, "|||LM3724-3.08"))
        self.assertEqual(a["delay"], 0.19)
        self.assertEqual(a["open_drain"], 1.0, "LM3724 has the leakage row; the VOH row names LM3723 only")
        self.assertEqual(la["open_drain"], at(self.SUP, "|IIN|RESET Output Leakage Current<br>(LM3724)"))
        self.assertEqual(a["active_high"], 0.0)
        self.assertEqual((a["vin_min"], a["vin_max"]), (1.0, 5.5))

    def test_output_configuration_is_not_guessed(self):
        # a doc that mentions both open-drain and push-pull but has no output row for this ordering code: no flag
        lines = [
            "**LM3704X, LM3704Y**",
            "## Electrical Characteristics",
            "|**Symbol**|**Parameter**||**Conditions**|**Min**|**Typ**|**Max**|**Units**|",
            "|---|---|---|---|---|---|---|---|",
            "|VTH|Reset Threshold|LM3704-3.08||3.03|3.08|3.14|V|",
            "|tRP|Reset Active Timeout Period|||100|200|560|ms|",
            "|VOH|RESET Output Voltage High<br>(LM3705X)|VCC = 3 V||0.8VCC||V|",
            "|IIN|RESET Output Leakage Current<br>(LM3705Y)|VCC> VTH|||0.5|uA|",
            "The device is available in open-drain and push-pull output configurations.",
        ]
        v, _, miss = values(E.supervisor, lines, "LM3704X_3P08_TRANS", ["RESET_N", "PFO_N", "VCC", "MR_N", "PFI", "GND"])
        self.assertNotIn("open_drain", v, "the md does not tie X/Y to the output type")
        self.assertIn("open_drain", miss)


class Ldo(unittest.TestCase):
    # NCV8774DT33 / NCV8774DT50 share one table whose cells carry one line per output voltage: each part takes its
    # own condition (Vin = 4.5 V to 28 V for 3.3 V, Vin = 6 V to 28 V for 5.0 V).
    NCV8774 = [
        "**NCV8774DT33, NCV8774DT50**",
        "**ELECTRICAL CHARACTERISTICS**",
        "|**Parameter**||**Test Conditions**|**Symbol**|**Min**|**Typ**|**Max**|**Unit**|",
        "|---|---|---|---|---|---|---|---|",
        "|Output Voltage (Accuracy %)|3.3 V<br>5.0 V|TJ = 25C<br>Vin= 4.5 V to 28 V, Iout= 0 mA to 350 mA<br>Vin= 6 V to 28 V, Iout= 0 mA to 350 mA|Vout|3.234<br>4.9<br>(-2 %)|3.3<br>5.0|3.366<br>5.1<br>(+2%)|V|",
        "|Line Regulation|3.3 V<br>5.0 V|Vin= 4.5 V to 28 V, Iout= 5 mA<br>Vin= 6 V to 28 V, Iout= 5 mA|Regline|-20|0|20|mV|",
        "|Load Regulation||Iout= 0.1 mA to 350 mA|Regload|-35|0|35|mV|",
    ]

    def test_variant_condition_per_part(self):
        pins = ["IN", "OUT", "GND"]
        a, la, _ = values(E.ldo, self.NCV8774, "NCV8774DT33", pins)
        b, lb, _ = values(E.ldo, self.NCV8774, "NCV8774DT50", pins)
        self.assertEqual((a["vset"], b["vset"]), (3.3, 5.0))
        self.assertEqual(la["vset"], at(self.NCV8774, "|Output Voltage (Accuracy %)|3.3 V<br>5.0 V"))
        self.assertEqual((a["line_dvin"], a["line_vmid"]), (23.5, 16.25))
        self.assertEqual((b["line_dvin"], b["line_vmid"]), (22.0, 17.0))
        self.assertEqual(la["line_dvin"], at(self.NCV8774, "|Line Regulation|3.3 V<br>5.0 V"))
        # load regulation has no variant cell: both parts use the one row (350 mA - 0.1 mA)
        self.assertAlmostEqual(a["load_di"], 0.3499, places=9)
        self.assertAlmostEqual(b["load_di"], 0.3499, places=9)

    # TPS79318: the typical quiescent current is on the continuation line above the "Quiescent current (GND
    # current)" label row (170 uA; the 220 uA maximum is in the label row); the PSRR row names TPS79328 and the
    # other TPS793xx variants, so this part takes neither the row nor the TPS79333 output voltage.
    TPS793 = [
        "**TPS79318, TPS79333**",
        "## Electrical Characteristics",
        "|**PARAM**|**ETER**|**TEST CON**|**DITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|---|",
        "|VOUT|Output voltage|TPS79318, 1.8 V, TJ = 25C|1.782||1.818||",
        "||TPS79333|3.3 V, TJ = 25C||3.3|||V|",
        "|||0 uA < IO < 200 mA,|TJ = 25C||170|||",
        "|Quiescent current (GND|current)|0 uA < IO < 200 mA||||220|uA|",
        "|PSRR|Ripple rejection|VOUT = 1.8 V, f = 1 kHz, TPS79328|||||",
        "|Output current limit||VO = 0 V||285||600|mA|",
        "|High-level enable input voltage||2.7 V < VI < 5.5 V||2|||V|",
    ]

    def test_iq_from_continuation_line_and_variant_psrr(self):
        pins = ["IN", "GND", "EN", "NR", "OUT"]
        v, ln, _ = values(E.ldo, self.TPS793, "TPS79318", pins)
        self.assertEqual(v["vset"], 1.8)
        self.assertEqual(ln["vset"], at(self.TPS793, "|VOUT|Output voltage|TPS79318, 1.8 V"))
        self.assertAlmostEqual(v["iq"], 170e-6, places=12)
        self.assertEqual(ln["iq"], at(self.TPS793, "0 uA < IO < 200 mA,|TJ = 25C||170"))
        self.assertNotIn("psrr_db", v, "the PSRR row names TPS79328, not this part")
        self.assertAlmostEqual(v["ilim_min"], 0.285, places=9)
        self.assertEqual(v["ven_min"], 2.0)

    # TPS78001 / TPS78342: one ground-current pair under two rows: the no-load row (IOUT = 0 mA, 420 nA typical)
    # and the full-load row (IOUT = 150 mA, 5 uA or 8 uA). The quiescent current is the no-load row; the full-load
    # row is never iq, and the 500 nA title/feature bullet does not replace the table row.
    TPS78001 = [
        "**TPS78001**",
        "## Electrical Characteristics",
        "||**PARAMETER**|**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|",
        "|VFB|Internal reference|TJ = 25C, VIN = 4.0V, IOUT = 75mA||1.216||V|",
        "|ICL|Output current limit|VOUT = 0.90 x VOUT(NOM)|150|230|400|mA|",
        "|||IOUT = 0mA||420|800|nA|",
        "|IGND|Ground pin current|IOUT = 150mA||5||uA|",
        "|ISHDN|Shutdown current (IGND)|VEN <= 0.4V||18|130|nA|",
    ]
    TPS78342 = [
        "**TPS783xx 500-nA IQ, 150-mA, Ultralow Quiescent Current Low-Dropout Linear Regulator**",
        "- Low Quiescent Current (IQ): 500 nA",
        "## Electrical Characteristics",
        "||**PARAMETER**|**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|",
        "|VOUT|Output voltage|TPS78342, 4.2 V, TJ = 25C|4.158||4.242||",
        "|ILIM|Output current limit|VOUT = 0.90 x VOUT(nom)|150|230|400|mA|",
        "|I|NDi|IOUT = 0 mA||420|800|nA|",
        "|GND|G pn current|IOUT = 150 mA||8||uA|",
        "|ISHDN(GND)|Shutdown current at GND pin|VEN <= 0.4 V||18|150|nA|",
    ]

    def test_iq_is_the_no_load_row_for_tps78001_and_tps78342(self):
        v, ln, _ = values(E.ldo, self.TPS78001, "TPS78001", ["IN", "GND", "EN", "FB", "OUT"])
        self.assertAlmostEqual(v["iq"], 420e-9, places=12)
        self.assertEqual(ln["iq"], at(self.TPS78001, "|IOUT = 0mA||420|800|nA|"))
        self.assertNotAlmostEqual(v["iq"], 5e-6, places=9, msg="the IOUT = 150 mA row is not the quiescent current")
        v, ln, _ = values(E.ldo, self.TPS78342, "TPS78342", ["EN", "IN", "OUT", "GND_1", "GND_2"])
        self.assertAlmostEqual(v["iq"], 420e-9, places=12)
        self.assertEqual(ln["iq"], at(self.TPS78342, "|I|NDi|IOUT = 0 mA||420|800|nA|"))
        self.assertNotAlmostEqual(v["iq"], 8e-6, places=9, msg="the IOUT = 150 mA row is not the quiescent current")
        self.assertNotAlmostEqual(v["iq"], 500e-9, places=9, msg="the title/feature bullet does not replace the table row")

    def test_iq_row_order_and_full_load_only(self):
        # the same pair with the full-load row first and the no-load row below it: the no-load row still wins
        lines = [
            "**DEMO123**",
            "## Electrical Characteristics",
            "||**PARAMETER**|**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
            "|---|---|---|---|---|---|---|",
            "|IGND|Ground pin current|IOUT = 150 mA||5||uA|",
            "|||IOUT = 0 mA||420|800|nA|",
        ]
        v, ln, _ = values(E.ldo, lines, "DEMO123", ["IN", "GND", "EN", "NR", "OUT"])
        self.assertAlmostEqual(v["iq"], 420e-9, places=12)
        self.assertEqual(ln["iq"], at(lines, "|IOUT = 0 mA||420|800|nA|"))
        # a table that gives the ground current only at full load has no quiescent current (never the full-load row)
        lines = [
            "**DEMO456**",
            "## Electrical Characteristics",
            "||**PARAMETER**|**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
            "|---|---|---|---|---|---|---|",
            "|IGND|Ground pin current|IOUT = 150 mA||5||uA|",
        ]
        v, _, _ = values(E.ldo, lines, "DEMO456", ["IN", "GND", "EN", "NR", "OUT"])
        self.assertNotIn("iq", v, "a full-load row is never iq")

    # TPS79901: an adjustable LDO whose relative line/load regulation is %/V and %/mA of VOUT, and
    # whose dropout table writes the test current as the OCR-glued "I200 mA" with a VOUT(nom) <= 3.3 V row (100 mV
    # typ) and a >= 3.3 V row (90 mV typ).
    TPS79901 = [
        "**TPS79901**",
        "## Electrical Characteristics",
        "||**PARAMETER**|**TEST CONDI**|**TIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|---|",
        "|VFB|Internal reference|||1.169|1.193|1.217|V|",
        "|ΔVO(ΔVI)|Line regulation|VOUT(NOM) + 0.3 V<=VIN <=|6.5 V||0.02||%/V|",
        "|ΔVO(ΔIO)|Load regulation|500 uA<=IOUT <=200 mA|||0.002||%/mA|",
        "|V|Dropout voltage|I200 mA|VOUT(nom) <=3.3 V||100|175|mV|",
        "|DO|(VIN= VOUT(nom)- 0.1 V)|OUT=|VOUT(nom) >=3.3 V||90|160||",
    ]
    TPS78601 = [
        "**TPS78601**",
        "## Electrical Characteristics",
        "|**PARAMETER**||**TEST CONDITIONS**|**MIN**|**TYP**|**MAX**|**UNIT**|",
        "|---|---|---|---|---|---|---|",
        "|Internal reference, VFB (TPS78601)|||1.200|1.225|1.250|V|",
        "|Output voltage line regulation (ΔVOUT%|/VIN)|VOUT+ 1 V<=VIN <=5.5 V||5|12|%/V|",
    ]

    def test_adjustable_relative_regulation_and_glued_dropout_current(self):
        v, ln, miss = values(E.ldo, self.TPS79901, "TPS79901", ["IN", "GND", "EN", "FB", "OUT"])
        self.assertEqual(v["vref"], 1.193)
        self.assertAlmostEqual(v["vdo"], 0.1, places=9)
        self.assertAlmostEqual(v["i_vdo"], 0.2, places=9)
        self.assertEqual(ln["vdo"], at(self.TPS79901, "|V|Dropout voltage|I200 mA|VOUT(nom) <=3.3 V"))
        self.assertAlmostEqual(v["line_pct_v"], 0.02, places=9)
        self.assertEqual(ln["line_pct_v"], at(self.TPS79901, "|ΔVO(ΔVI)|Line regulation"))
        self.assertAlmostEqual(v["load_pct_ma"], 0.002, places=9)
        self.assertEqual(ln["load_pct_ma"], at(self.TPS79901, "|ΔVO(ΔIO)|Load regulation"))
        for k in ("vdo", "line_reg", "load_reg"):
            self.assertNotIn(k, miss, k)

    def test_line_regulation_above_one_percent_per_volt_is_a_misprint(self):
        v, ln, miss = values(E.ldo, self.TPS78601, "TPS78601", ["EN", "IN", "GND", "OUT", "NR_FB"])
        self.assertEqual(v["vref"], 1.225)
        self.assertNotIn("line_pct_v", v)
        self.assertIn("line_reg", miss)
        self.assertIn("vdo", miss)


class Conditions(unittest.TestCase):
    LINES = ["title", "|td|delay|CL= 2 nF||20|45|ns|", "at VDD = 12 V, no load"]

    def test_a_reading_stands_on_its_line(self):
        t = {"ti/X.md": {"tpd": [20.0, "ns", 2, "|20|45|"], "vdd_test": [12.0, "V", 3, "VDD = 12 V"]}}
        got = E.conditions("ti/X.md", self.LINES, t)
        self.assertEqual(got["tpd"], {"v": 20.0, "unit": "ns", "line": 1})
        self.assertEqual(got["vdd_test"]["line"], 2)
        self.assertEqual(E.conditions("ti/Y.md", self.LINES, t), {})

    def test_a_text_that_is_not_there_is_refused(self):
        for line, token in [(1, "|20|45|"), (2, "|25|45|"), (9, "x"), (0, "title"), (2, "")]:
            with self.assertRaises(ValueError):
                E.conditions("ti/X.md", self.LINES, {"ti/X.md": {"tpd": [20.0, "ns", line, token]}})


class Pipeline(unittest.TestCase):
    """The plan -> facts step: 1-based md lines, the about text, and a negative flag that cites the section heading."""

    MD = (
        "<!-- ti DEMO1 sha 0123456789abcdef pages [1] identity A -->\n"
        "**DEMO1**\n"
        "\n"
        "## Electrical Characteristics\n"
        "\n"
        "||PARAMETER|TEST CONDITIONS|MIN|TYP|MAX|UNIT|\n"
        "|---|---|---|---|---|---|---|\n"
        "|RON|On resistance|||140||mOhm|\n"
        "|VIH|High-level input voltage|EN|2.1|||V|\n"
        "|tR|Output rise time|CL = 1 uF|||450||us|\n"
    )

    def test_facts_are_one_based_and_names_its_source(self):
        with tempfile.TemporaryDirectory() as d:
            md = os.path.join(d, "md")
            os.makedirs(md)
            with open(os.path.join(md, "demo.md"), "w", encoding="utf-8") as f:
                f.write(self.MD)
            plan = {"parts": [{"id": "deadbeef00000001", "mpn": "DEMO1", "template": "loadsw", "doc": "demo.md", "pins": ["VIN", "VOUT", "EN", "GND"]}]}
            pp = os.path.join(d, "plan.json")
            with open(pp, "w", encoding="utf-8") as f:
                json.dump(plan, f)
            out = os.path.join(d, "facts.json")
            argv = sys.argv
            # an entry read from a PDF table (encrypted_figures.py) survives a rebuild
            pdf = {"mpn": "DEMO2", "doc": "x/DEMO2.pdf", "values": {}}
            with open(out, "w", encoding="utf-8") as f:
                json.dump({"parts": {"02": pdf, "03": {"mpn": "OLD", "doc": "old.md", "values": {}}}}, f)
            sys.argv = ["encrypted_facts.py", "--plan", pp, "--md", md, "--out", out]
            try:
                E.main()
            finally:
                sys.argv = argv
            with open(out, encoding="utf-8") as fh:
                facts = json.load(fh)
            about = facts["about"]
            self.assertIn("1-based", about)
            self.assertNotIn("V10", about)
            self.assertEqual(facts["parts"]["02"], pdf)
            self.assertNotIn("03", facts["parts"])
            self.assertEqual(facts["count"], 2)
            p = facts["parts"]["deadbeef00000001"]
            lines = self.MD.splitlines()
            # every cited line is the 1-based editor line of the row that holds the value
            self.assertEqual(p["values"]["ron"]["line"], next(i for i, l in enumerate(lines, 1) if "|RON|" in l))
            self.assertEqual(p["values"]["ron"]["page"], 1)
            self.assertEqual(p["values"]["ron"]["v"], 0.14)
            # a negative flag (no output-discharge row) cites the electrical-characteristics heading, never 0
            self.assertEqual(p["values"]["qod"]["v"], 0.0)
            heading = next(i for i, l in enumerate(lines, 1) if "Electrical Characteristics" in l)
            self.assertEqual(p["values"]["qod"]["line"], heading)


if __name__ == "__main__":
    unittest.main(verbosity=2)
