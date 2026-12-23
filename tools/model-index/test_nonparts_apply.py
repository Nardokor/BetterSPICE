"""Tests for nonparts_apply.py (run: python -I tools/model-index/test_nonparts_apply.py).
Builds a tiny catalog in a temp folder, applies a removal list, checks every output, undoes it and checks the catalog is
back byte for byte where it matters (entries, fragments, datasheet marks, counts)."""
import json
import os
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import nonparts_apply as n


def w(p, d):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w", encoding="utf-8") as fh:
        json.dump(d, fh)


def r(p):
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def ent(i, mpn, kind="diode"):
    return {"id": i, "mpn": mpn, "kind": kind, "manufacturer": "Acme", "dialect": "pspice", "encrypted": False, "pins": [],
            "file": "acme/x.lib", "line": 1, "description": "", "source": "raw", "type": "model", "st": "w"}


class ApplyUndo(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="np-test-")
        self.cat = os.path.join(self.t, "catalog")
        self.broken = os.path.join(self.t, "broken")
        self.dec = os.path.join(self.t, "audit", "zz-nonparts.json")
        w(os.path.join(self.cat, "categories.json"), {"total": 3, "kinds": {"diode": 2, "npn": 1}, "fragments": 10,
                                                      "files": {"diode": ["models-diode.json"], "npn": ["models-npn.json"]},
                                                      "status_counts": {"w": 3}, "audit": {"fragments": 4}})
        w(os.path.join(self.cat, "models-diode.json"), [ent("a1", "1N4148"), ent("h1", "DIO1")])
        w(os.path.join(self.cat, "models-npn.json"), [ent("a2", "2N3904", "npn")])
        w(os.path.join(self.cat, "fragments.json"), [{"id": "f0", "mpn": "BLK", "audit": True}])
        w(os.path.join(self.cat, "datasheet-check.json"), {"about": "x", "count": 2, "models": {"a1": {"o": "PASS"}, "h1": {"o": "PASS"}}})
        w(os.path.join(self.cat, "model-status", "diode.json"), {"kind": "diode", "models": {"a1": {"s": "works"}, "h1": {"s": "works"}}})
        w(os.path.join(self.cat, "model-params", "diode.json"), {"kind": "diode", "models": {"h1": {"t": "d"}}})
        w(os.path.join(self.broken, "catalog", "_summary.json"), {"total": 0})

    def tearDown(self):
        shutil.rmtree(self.t, ignore_errors=True)

    def test_apply_then_undo(self):
        cats, ents = n.load_catalog(self.cat)
        acc, skip = n.plan({"entries": [{"id": "h1", "cls": "helper", "why": "used inside 74HC123", "parents": ["74hc123"]},
                                        {"id": "zz", "cls": "helper", "why": "x"}]}, ents)
        self.assertEqual([a[0] for a in acc], ["h1"])
        self.assertEqual(len(skip), 1)
        self.assertEqual(n.apply(acc, os.path.join(self.t, "bk"), "T", cat=self.cat, broken=self.broken, decision=self.dec), 1)
        self.assertEqual([e["id"] for e in r(os.path.join(self.cat, "models-diode.json"))], ["a1"])
        c = r(os.path.join(self.cat, "categories.json"))
        self.assertEqual((c["total"], c["kinds"]["diode"], c["fragments"], c["audit"]["fragments"]), (2, 1, 11, 5))
        fr = r(os.path.join(self.cat, "fragments.json"))
        self.assertEqual([(x["id"], x.get("nonpart")) for x in fr], [("f0", None), ("h1", "helper")])
        self.assertNotIn("h1", r(os.path.join(self.cat, "datasheet-check.json"))["models"])
        # what keeps a saved circuit's modelId working: the full fragments row (Catalog::find_id) and the fit by id
        self.assertEqual((fr[1]["type"], fr[1]["file"], fr[1]["line"]), ("model", "acme/x.lib", 1))
        self.assertEqual(r(os.path.join(self.cat, "fragment-params", "diode.json"))["models"], {"h1": {"t": "d"}})
        j = r(os.path.join(self.broken, "audit", "journal", "diode.json"))["entries"][0]
        self.assertEqual((j["op"], j["agent"], j["status"], j["params"], j["dscheck"]), ("fragment", "nonparts", {"s": "works"}, {"t": "d"}, {"o": "PASS"}))
        d = r(self.dec)
        self.assertEqual([(x["id"], x["class"]) for x in d["fragment"]], [("h1", "helper")])
        # undo
        self.assertEqual(n.undo(cat=self.cat, broken=self.broken, decision=self.dec), 1)
        self.assertEqual(sorted(e["id"] for e in r(os.path.join(self.cat, "models-diode.json"))), ["a1", "h1"])
        c = r(os.path.join(self.cat, "categories.json"))
        self.assertEqual((c["total"], c["fragments"], c["audit"]["fragments"]), (3, 10, 4))
        self.assertNotIn("nonparts", c["audit"])
        self.assertEqual([x["id"] for x in r(os.path.join(self.cat, "fragments.json"))], ["f0"])
        self.assertEqual(r(os.path.join(self.cat, "datasheet-check.json"))["models"]["h1"], {"o": "PASS"})
        self.assertEqual(r(os.path.join(self.cat, "model-status", "diode.json"))["models"]["h1"], {"s": "works"})
        self.assertEqual(r(os.path.join(self.broken, "audit", "journal", "diode.json"))["entries"], [])
        self.assertFalse(os.path.exists(self.dec))
        self.assertFalse(os.path.exists(os.path.join(self.cat, "fragment-params")))


    def test_the_command_line_works_on_another_store(self):
        lst = os.path.join(self.t, "l.json")
        w(lst, {"entries": [{"id": "h1", "cls": "helper", "why": "called by 74HC123"}]})
        bk = os.path.join(self.t, "bk")
        where = ["--catalog", self.cat, "--broken", self.broken, "--decision", self.dec]
        n.main(["dry", "--list", lst] + where)
        self.assertEqual(len(r(os.path.join(self.cat, "models-diode.json"))), 2)
        n.main(["apply", "--list", lst, "--backup", bk] + where)
        self.assertEqual([e["id"] for e in r(os.path.join(self.cat, "models-diode.json"))], ["a1"])
        saved = [os.path.join(d, f) for d, _, fs in os.walk(bk) for f in fs if f == "models-diode.json"]
        self.assertEqual(len(saved), 1)
        self.assertEqual(len(r(saved[0])), 2)

    def test_second_apply_adds_to_the_first(self):
        bk = os.path.join(self.t, "bk")
        _, ents = n.load_catalog(self.cat)
        acc, _ = n.plan({"entries": [{"id": "h1", "cls": "helper", "why": "used inside 74HC123"}]}, ents)
        n.apply(acc, bk, "T1", cat=self.cat, broken=self.broken, decision=self.dec)
        _, ents = n.load_catalog(self.cat)
        acc, _ = n.plan({"entries": [{"id": "a2", "cls": "generic-block", "why": "generic"}]}, ents)
        n.apply(acc, bk, "T2", cat=self.cat, broken=self.broken, decision=self.dec)
        self.assertEqual(sorted(x["id"] for x in r(os.path.join(self.cat, "fragments.json")) if x.get("nonpart")), ["a2", "h1"])
        self.assertEqual(sorted(x["id"] for x in r(self.dec)["fragment"]), ["a2", "h1"])
        c = r(os.path.join(self.cat, "categories.json"))
        self.assertEqual((c["total"], c["audit"]["nonparts"]["removed"], c["fragments"]), (1, 2, 12))
        self.assertEqual(n.undo(cat=self.cat, broken=self.broken, decision=self.dec), 2)
        c = r(os.path.join(self.cat, "categories.json"))
        self.assertEqual((c["total"], c["fragments"], c["audit"]["fragments"]), (3, 10, 4))


if __name__ == "__main__":
    unittest.main()
