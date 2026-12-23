"""paramfix.py: python -I tools/model-index/test_paramfix.py"""
import copy
import hashlib
import importlib.util
import json
import math
import os
import re
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("paramfix", os.path.join(HERE, "paramfix.py"))
pf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pf)

PARTS = """* parts
.SUBCKT BIG a k PARAMS: TJ=27
X1 a n HELP PARAMS: TJ={TJ} A=0.067
+ N=1 AREA=3
X2 n k OTHER PARAMS: A=5
.ENDS
.SUBCKT HELP a k PARAMS: TJ=27 A_dio=0.0145 N=1 AREA=1
D1 a k DX {A_dio}
.ENDS
.SUBCKT OTHER a k PARAMS: A=1
R1 a k {A}
.ENDS
.SUBCKT UNUSED a k
R1 a k 1
.ENDS
.model DX D(IS=1n)
"""
HELPERS = """.SUBCKT GOOD a k PARAMS: A=1
X1 a k DEEP PARAMS: Q={A}
.ENDS
.SUBCKT DEEP a k PARAMS: Q=1
R1 a k {Q}
.ENDS
"""


def group(fix, parts=("BIG",)):
    src = {"source": "raw", "file": "p.lib", "sha256": hashlib.sha256(PARTS.encode()).hexdigest()}
    return {"vendor": "v", "why": "test", "from": src, "fix": fix, "parts": {p: {"id": p.lower()} for p in parts}}


class Repair(unittest.TestCase):
    def setUp(self):
        self.td = tempfile.TemporaryDirectory()
        self.lib = self.td.name
        os.makedirs(os.path.join(self.lib, "raw"))
        for n, t in (("p.lib", PARTS), ("h.lib", HELPERS)):
            pf.write(os.path.join(self.lib, "raw", n), t)

    def tearDown(self):
        self.td.cleanup()

    def text(self, fix):
        return "\n".join(pf.repair(self.lib, group(fix), "BIG", {}))

    def test_rename_reaches_only_the_named_helper(self):
        t = self.text({"kind": "rename", "helper": "HELP", "names": {"A": "A_dio"}})
        self.assertIn("X1 a n HELP PARAMS: TJ={TJ} A_dio=0.067", t)
        self.assertIn("AREA=3", t)
        self.assertIn("X2 n k OTHER PARAMS: A=5", t)
        self.assertTrue(t.startswith(".SUBCKT BIG"), "the part comes first: dsfix_apply reads its name")
        self.assertIn(".model DX", t)
        self.assertNotIn("UNUSED", t)

    def test_helper_comes_with_what_it_calls(self):
        h = {"source": "raw", "file": "h.lib", "sha256": hashlib.sha256(HELPERS.encode()).hexdigest()}
        t = self.text({"kind": "helper", "helper": "HELP", "use": "GOOD", "from": h, "set": {"A": ["0.067", "0.67"]}})
        self.assertIn("X1 a n GOOD PARAMS: TJ={TJ} A=0.67", t)
        self.assertIn(".SUBCKT DEEP", t)
        self.assertNotIn(".SUBCKT HELP", t)

    def test_a_number_that_does_not_read(self):
        table = "* 1.1.75\n.SUBCKT T a b\nE1 a b TABLE {V(a)}\n+ ( (12,1.65)(14,1.1.75)(16,11.1.75) )\n.ENDS\n"
        pf.write(os.path.join(self.lib, "raw", "t.lib"), table)
        g = group({"kind": "text", "where": "threshold", "old": "1.1.75", "new": "1.75", "count": 1}, ("T",))
        g["from"] = {"source": "raw", "file": "t.lib", "sha256": hashlib.sha256(table.encode()).hexdigest()}
        self.assertIn("(12,1.65)(14,1.75)(16,11.1.75)", "\n".join(pf.repair(self.lib, g, "T", {})))
        self.assertEqual(pf.record(g, "T", {"id": "t"})["changes"], {"threshold": ["1.1.75", "1.75"]})
        g["fix"]["count"] = 2
        with self.assertRaises(SystemExit):
            pf.repair(self.lib, g, "T", {})

    def test_a_repair_that_finds_nothing_is_refused(self):
        with self.assertRaises(SystemExit):
            self.text({"kind": "rename", "helper": "HELP", "names": {"ZZ": "A_dio"}})
        with self.assertRaises(SystemExit):
            self.text({"kind": "rename", "helper": "HELP", "names": {"A": "A_dio"}, "set": {"TJ": ["99", "1"]}})

    def test_a_changed_source_is_refused(self):
        g = group({"kind": "rename", "helper": "HELP", "names": {"A": "A_dio"}})
        g["from"]["sha256"] = "0" * 64
        with self.assertRaises(SystemExit):
            pf.repair(self.lib, g, "BIG", {})

    def test_files_and_record(self):
        out = os.path.join(self.lib, "out")
        g = group({"kind": "rename", "helper": "HELP", "names": {"A": "A_dio"}})
        self.assertEqual(pf.build(self.lib, out, {"groups": [g]}), ["big"])
        with open(os.path.join(out, "v", "BIG.change.json")) as fh:
            rec = json.load(fh)
        self.assertEqual((rec["model"]["id"], rec["mpn"], rec["changes"]), ("big", "BIG", {"HELP parameter": ["A", "A_dio"]}))
        with open(os.path.join(self.lib, "raw", "p.lib")) as fh:
            self.assertEqual(fh.read(), PARTS)


class Repoint(unittest.TestCase):
    """dsfix_apply.py points the catalogue at the corrected copies this script writes."""

    def test_the_source_counts_follow_every_entry(self):
        spec = importlib.util.spec_from_file_location("dsfix_apply", os.path.join(HERE, "dsfix_apply.py"))
        da = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(da)
        with tempfile.TemporaryDirectory() as t:
            fixed, cat = os.path.join(t, "lib", "raw-fix", "dsfix", "acme"), os.path.join(t, "cat")
            os.makedirs(fixed)
            os.makedirs(cat)
            rows = []
            for i, src in enumerate(("raw", "kicad", "kicad")):
                name = f"P{i}"
                pf.write(os.path.join(fixed, name + ".lib"), f"* fixed\n.SUBCKT {name} a k\n.ENDS\n")
                pf.write(os.path.join(fixed, name + ".change.json"), json.dumps({"mpn": name, "model": {"id": name}, "changes": {}}))
                rows.append({"id": name, "mpn": name, "source": src, "file": "x.lib", "line": 1})
            pf.write(os.path.join(cat, "models-other.json"), json.dumps(rows))
            pf.write(os.path.join(cat, "categories.json"), json.dumps({"sources": {"raw": {"count": 5}, "kicad": {"count": 5}, "rawfix": {"count": 1}}}))
            for _ in range(2):  # a second run moves nothing
                da.main(["--lib", os.path.join(t, "lib"), "--catalog", cat])
                with open(os.path.join(cat, "categories.json"), encoding="utf-8") as fh:
                    self.assertEqual({k: v["count"] for k, v in json.load(fh)["sources"].items()}, {"raw": 4, "kicad": 3, "rawfix": 4})


class Table(unittest.TestCase):
    table = pf.read_table()

    def test_ids_are_unique_and_every_group_says_why(self):
        ids = [p["id"] for g in self.table["groups"] for p in g["parts"].values()]
        self.assertEqual(len(ids), len(set(ids)))
        for g in self.table["groups"]:
            self.assertTrue(g["why"] and re.fullmatch(r"[0-9a-f]{64}", g["from"]["sha256"]))

    def test_figures_carry_their_page_and_the_repair_helped(self):
        """A repaired figure is inside the datasheet range, or listed here with how far TDK's own model misses it."""
        known = {("CT1206S14BAUTOG", "varistor voltage at 1 mA (V)"): 0.001, ("CT1206K30G", "clamping voltage at 5 A (V)"): 0.033,
                 ("CT1206K40G", "clamping voltage at 5 A (V)"): 0.032}
        seen = set()
        for g in self.table["groups"]:
            for mpn, p in g["parts"].items():
                f = p.get("figures")
                if not f:
                    continue
                self.assertTrue(f["url"].startswith("http") and f["pages"], mpn)
                for s in f["specs"]:
                    lo, hi, v = s.get("min", -math.inf), s.get("max", math.inf), s["after"]
                    miss = max(0.0, lo / v - 1 if lo > 0 else 0.0, v / hi - 1)
                    if miss:
                        seen.add((mpn, s["spec"]))
                        self.assertLessEqual(miss, known.get((mpn, s["spec"]), 0.0), f"{mpn} {s['spec']} {v}")
        self.assertEqual(seen, set(known))


if __name__ == "__main__":
    unittest.main()
