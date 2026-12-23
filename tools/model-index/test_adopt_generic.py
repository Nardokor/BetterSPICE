"""Tests for adopt_generic.py (run: python -I tools/model-index/test_adopt_generic.py).

Builds a tiny catalog and a generic-run record file in a temp folder, adopts the records and checks every written
shard, the guards (non-part, already live, over-limit, not live, class mismatch), the removed stale N-port records,
the index, idempotency, dry run and sharding."""
import hashlib
import json
import os
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import adopt_generic as a


def w(p, d):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w", encoding="utf-8") as fh:
        json.dump(d, fh)


def r(p):
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def wl(p, rows):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row) + "\n")


def nport():
    return {"equiv": {"type": "nport", "p": {"g1_0": 1e-6}}, "err": 0.0, "max": 0.0, "how": "the generic N-port loads the pins only"}


def net(units=None, **kw):
    rec = {"class": "equivalent", "family": "network", "err": 0.1007, "limit": 1.0, "max": 2.293e-09,
           "how": "Measured on the vendor model. The vendor's own network, 2 elements, DC 0.10 %, AC 0.01 %.",
           "equiv": {"type": "multi", "nodes": 2, "p": {}, "units": units or [{"type": "res", "p": {"r": 1.0}, "pins": [0, 1]}, {"type": "cap", "p": {"c": 1e-9}, "pins": [1, 0]}]}}
    rec.update(kw)
    return rec


def param_fit(kind="npn", cls="approx", **kw):
    rec = {"class": cls, "family": "params", "err": 0.14, "how": "fitted",
           "params": {"class": cls, "fit_err": {"ic_ib100u_5v": 0.14}, "note": "Behavioural fit", "params": {"bf": 140.0},
                      "pinmap": [0, 1, 2], "type": kind}}
    rec.update(kw)
    return rec


def hashes(root):
    out = {}
    for d, _, fs in os.walk(root):
        for f in fs:
            p = os.path.join(d, f)
            out[os.path.relpath(p, root)] = hashlib.sha256(open(p, "rb").read()).hexdigest()
    return out


class Adopt(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="adopt-test-")
        self.cat = os.path.join(self.t, "catalog")
        self.src = os.path.join(self.t, "rest")
        w(os.path.join(self.cat, "non-parts.json"), {"non_parts": {"np1": "helper/fragment name"}})
        # existing model-params: live1 is exact (must stay), acc is accurate-only (must be replaced)
        w(os.path.join(self.cat, "model-params", "other.json"), {
            "kind": "other", "about": a.PARAMS_ABOUT, "classes": {"exact": 1},
            "models": {"live1": {"class": "exact", "dev": {"worst": 0.2, "pass": True}, "params": {"r": 2.0}, "type": "res"}}})
        w(os.path.join(self.cat, "model-params", "nmos.json"), {
            "kind": "nmos", "about": a.PARAMS_ABOUT, "classes": {"accurate-only": 1},
            "models": {"acc1": {"class": "accurate-only", "note": "no model family fitted", "params": {}, "type": "nmos"}}})
        # existing model-equiv: net1 and det1 are N-port placeholders (must be replaced), eq_live is live (must stay),
        # np1 is a non-part (must stay), par1's N-port must be dropped when its params fit is adopted
        w(os.path.join(self.cat, "model-equiv", "other.json"), {
            "kind": "other", "about": a.EQUIV_ABOUT, "count": 3, "generated": "0",
            "models": {"net1": nport(), "det1": nport(), "np1": nport(),
                       "eq_live": {"equiv": {"type": "cap", "p": {"c": 1e-9}}, "err": 0.01, "max": 0.02, "how": "capacitor"}}})
        w(os.path.join(self.cat, "model-equiv", "npn.json"), {
            "kind": "npn", "about": a.EQUIV_ABOUT, "count": 1, "generated": "0", "models": {"par1": nport()}})
        w(os.path.join(self.cat, "model-equiv", "index.json"), {"kinds": {"npn": 1, "other": 1}, "generated": "0", "count": 5})
        self.rows = [
            # net1: placeholder -> network record; normalised err + limit 1.0 must be carried
            dict(id="net1", kind="other", mpn="N1", **net()),
            # net2: none -> network record
            dict(id="net2", kind="other", mpn="N2", **net(err=0.5, max=0.001)),
            # mag1: magnetics, raw err/max, no limit in the record
            dict(id="mag1", kind="other", mpn="M1", **net(err=1e-06, max=9.97e-07, family="magnetics", limit=None)),
            # gate1: functional gate with its delay tolerance
            dict(id="gate1", kind="logic", mpn="G1", **{
                "class": "functional", "family": "gate", "err": 0.07717, "limit": 0.2, "max": 0.07717, "how": "truth table",
                "equiv": {"type": "gate", "variant": "lut2x1_p", "p": {"family": "hc", "tpd": 1.1e-08}, "pins": [0, 1, 2]}}),
            # det1: placeholder -> supervisor with limit 1.0
            dict(id="det1", kind="other", mpn="D1", **{
                "class": "equivalent", "family": "detector", "err": 0.01604, "limit": 1.0, "max": 0.002689, "how": "detector",
                "equiv": {"type": "supervisor", "p": {"vth": 3.9, "vhys": 0.19}, "pins": [0, 1, 2]}}),
            # par1: placeholder -> params fit; stale N-port in model-equiv/npn.json dropped
            dict(id="par1", kind="npn", mpn="Q1", **param_fit("npn")),
            # acc1: accurate-only -> params fit (replaces the accurate-only record)
            dict(id="acc1", kind="nmos", mpn="A1", **{
                "class": "approx", "family": "accurate", "err": 0.6004, "limit": 1.0, "max": 1.1, "how": "MOS level 3 fit",
                "params": {"class": "approx", "detail": "MOS level 3 fitted", "fit_err": {"id": 0.6004}, "gate": "Id(Vgs)",
                           "headline": "NMOS fitted", "limit": 1.0, "note": "fitted", "over_limit": False,
                           "params": {"vto": 0.6, "kp": 6.36e-4}, "sizes": {}, "type": "nmos"}}),
            # np1: non-part -> skipped
            dict(id="np1", kind="other", mpn="NP1", **net()),
            # live1: already exact in model-params -> skipped
            dict(id="live1", kind="other", mpn="L1", **param_fit("other", "approx")),
            # eq_live: already a live cap equivalent -> skipped
            dict(id="eq_live", kind="other", mpn="E1", **net()),
            # over1: live class but over its limit -> skipped
            dict(id="over1", kind="other", mpn="O1", **net(over_limit=True, err=2.0)),
            # none1: not live -> skipped
            {"id": "none1", "kind": "other", "mpn": "X1", "class": "none", "family": "nport", "reason": "no fit"},
            # bad1: no equiv type, so live_cover would read class none, not equivalent -> skipped
            {"id": "bad1", "kind": "other", "mpn": "B1", "class": "equivalent", "family": "network", "equiv": {"p": {}}},
            # b1: datasheet stand-in: class / family / built_from_datasheet carried for live_cover
            dict(id="b1", kind="other", mpn="B2", **{
                "class": "equivalent", "family": "datasheet-cap", "built_from_datasheet": True, "err": 0.013, "max": 0.013,
                "how": "built from the datasheet", "equiv": {"type": "cap", "p": {"c": 4.7e-9}}}),
            # pn1: nominal inductor from the part number: functional, though the type `ind` alone reads as equivalent
            dict(id="pn1", kind="other", mpn="B3", **{
                "class": "functional", "family": "partnum-inductor", "err": 0, "max": 0,
                "how": "Built from the part number", "equiv": {"type": "ind", "p": {"l": 1e-5}, "pins": [0, 1]}}),
            # bad2: a measured inductor fit recorded as functional: live_cover reads equivalent -> skipped
            dict(id="bad2", kind="other", mpn="B4", **{
                "class": "functional", "family": "ind", "err": 0.001, "max": 0.002, "how": "inductor",
                "equiv": {"type": "ind", "p": {"l": 1e-5}, "pins": [0, 1]}}),
        ]
        wl(os.path.join(self.src, "records.jsonl"), self.rows)

    def tearDown(self):
        shutil.rmtree(self.t, ignore_errors=True)

    def run_plan(self):
        recs = a.load_records([self.src])
        eq, _ = a.load_dir(os.path.join(self.cat, "model-equiv"))
        pa, _ = a.load_dir(os.path.join(self.cat, "model-params"))
        np = set(r("{}".format(os.path.join(self.cat, "non-parts.json")))["non_parts"])
        return recs, a.plan(recs, sorted(recs), eq, pa, np)

    def test_dry_run_writes_nothing(self):
        before = hashes(self.cat)
        recs, (p_up, e_up, e_del, st) = self.run_plan()
        rep = os.path.join(self.t, "report.json")
        a.main(["--catalog", self.cat, "--from", self.src, "--report", rep])
        self.assertEqual(hashes(self.cat), before)
        self.assertEqual(r(rep)["counters"], dict(sorted(st.items())))
        self.assertNotIn("applied", r(rep))
        # no file was written by plan/main
        self.assertEqual(hashes(self.cat), before)

    def test_adopt_writes_live_records_and_keeps_live_ones(self):
        before = hashes(self.cat)
        recs, (p_up, e_up, e_del, st) = self.run_plan()
        self.assertEqual(dict(st), {
            "adopt_equiv": 7, "adopt_params": 2, "drop_stale_nport": 1, "skip_non_part": 1,
            "skip_already_live_params": 1, "skip_already_live_equiv": 1, "skip_over_limit": 1,
            "skip_not_live": 1, "class_mismatch": 2})
        out = a.apply(self.cat, p_up, e_up, e_del, "2026-12-16T00:00:00Z")
        self.assertEqual(out["model_params_records"], 2)
        self.assertEqual(out["model_equiv_records"], 7)
        self.assertEqual(out["stale_nport_removed"], 1)
        self.assertEqual(out["index_kinds"], {"logic": 1, "other": 1})
        self.assertEqual(out["index_count"], 9)
        # --- model-equiv/other.json: 8 records (net1 replaced, net2/mag1/det1/b1/pn1 added, np1 and eq_live kept)
        d = r(os.path.join(self.cat, "model-equiv", "other.json"))
        self.assertEqual(d["kind"], "other")
        self.assertEqual(d["count"], 8)
        self.assertEqual(d["parts"], 1)
        self.assertEqual(d["generated"], "2026-12-16T00:00:00Z")
        self.assertEqual(sorted(d["models"]), ["b1", "det1", "eq_live", "mag1", "net1", "net2", "np1", "pn1"])
        # net1: wrapped, normalised err and limit 1.0 carried
        n1 = d["models"]["net1"]
        self.assertEqual(n1["equiv"]["type"], "multi")
        self.assertEqual(n1["equiv"]["units"][0]["pins"], [0, 1])
        self.assertEqual(n1["err"], 0.1007)
        self.assertEqual(n1["max"], 2.293e-09)
        self.assertEqual(n1["limit"], 1.0)
        self.assertNotIn("over_limit", n1)
        self.assertIn("Measured on the vendor model", n1["how"])
        # net2: same shape
        self.assertEqual(d["models"]["net2"]["limit"], 1.0)
        self.assertEqual(d["models"]["net2"]["err"], 0.5)
        # mag1: no limit in the generic record -> none stored -> live-cover's 0.01 / 0.02 network limits apply
        self.assertNotIn("limit", d["models"]["mag1"])
        self.assertEqual(d["models"]["mag1"]["err"], 1e-06)
        self.assertEqual(d["models"]["mag1"]["max"], 9.97e-07)
        # det1: replaced placeholder, supervisor with its 1.0 limit
        self.assertEqual(d["models"]["det1"]["equiv"]["type"], "supervisor")
        self.assertEqual(d["models"]["det1"]["limit"], 1.0)
        self.assertNotIn("over_limit", d["models"]["det1"])
        # b1: datasheet stand-in keeps built flag, class and family
        b1 = d["models"]["b1"]
        self.assertEqual((b1["built_from_datasheet"], b1["class"], b1["family"]), (True, "equivalent", "datasheet-cap"))
        self.assertNotIn("limit", b1)
        # pn1: its stated class goes with the record, without the datasheet flag
        pn1 = d["models"]["pn1"]
        self.assertEqual((pn1["class"], pn1["family"]), ("functional", "partnum-inductor"))
        self.assertNotIn("built_from_datasheet", pn1)
        self.assertNotIn("class", n1)
        # np1 (non-part) and eq_live (live) are byte-identical to before
        self.assertEqual(d["models"]["np1"], nport())
        self.assertEqual(d["models"]["eq_live"]["equiv"]["type"], "cap")
        # --- model-equiv/logic.json: new kind, default header
        g = r(os.path.join(self.cat, "model-equiv", "logic.json"))
        self.assertEqual(g["kind"], "logic")
        self.assertEqual(sorted(g["models"]), ["gate1"])
        self.assertEqual(g["models"]["gate1"]["limit"], 0.2)
        self.assertEqual(g["models"]["gate1"]["equiv"]["type"], "gate")
        self.assertEqual(g["models"]["gate1"]["equiv"]["variant"], "lut2x1_p")
        # --- model-equiv/npn.json: par1's N-port removed
        self.assertEqual(r(os.path.join(self.cat, "model-equiv", "npn.json"))["models"], {})
        # --- model-params: par1 added, acc1 replaced, live1 untouched (file not rewritten)
        self.assertEqual(hashes(self.cat)["model-params\\other.json"], before["model-params\\other.json"])
        pn = r(os.path.join(self.cat, "model-params", "npn.json"))
        self.assertEqual(pn["classes"], {"approx": 1})
        self.assertEqual(pn["models"]["par1"]["params"], {"bf": 140.0})
        self.assertEqual(pn["models"]["par1"]["type"], "npn")
        self.assertEqual(pn["models"]["par1"]["pinmap"], [0, 1, 2])
        pm = r(os.path.join(self.cat, "model-params", "nmos.json"))
        self.assertEqual(pm["classes"], {"approx": 1})
        self.assertEqual(pm["models"]["acc1"]["class"], "approx")
        self.assertEqual(pm["models"]["acc1"]["params"], {"vto": 0.6, "kp": 6.36e-4})
        self.assertEqual(sorted(pm["models"]), ["acc1"])
        # --- index: kinds -> shard count, count -> records; the emptied npn kind is not listed
        idx = r(os.path.join(self.cat, "model-equiv", "index.json"))
        self.assertEqual(idx["kinds"], {"logic": 1, "other": 1})
        self.assertEqual(idx["count"], 9)
        self.assertEqual(idx["generated"], "2026-12-16T00:00:00Z")
        # --- a reader that walks every kind's shards sees the same records as the files
        for k, n in (("other", 8), ("logic", 1)):
            got = {}
            for f in a.shard_files(os.path.join(self.cat, "model-equiv"), k):
                got.update(r(os.path.join(self.cat, "model-equiv", f))["models"])
            self.assertEqual(len(got), n)

    def test_second_run_is_idempotent(self):
        recs, (p_up, e_up, e_del, st) = self.run_plan()
        a.apply(self.cat, p_up, e_up, e_del, "t1")
        after = hashes(self.cat)
        recs, (p_up, e_up, e_del, st) = self.run_plan()
        self.assertEqual(st["adopt_params"], 0)
        self.assertEqual(st["adopt_equiv"], 0)
        self.assertEqual(st["skip_already_live_params"], 3)   # par1, acc1, live1
        self.assertEqual(st["skip_already_live_equiv"], 8)    # net1, net2, mag1, gate1, det1, b1, pn1, eq_live
        self.assertEqual(a.apply(self.cat, p_up, e_up, e_del, "t2"), {})
        self.assertEqual(hashes(self.cat), after)

    def test_records_json_fallback_and_later_line_wins(self):
        # records.json (no jsonl): object keyed by id -> the same records
        shutil.rmtree(self.src)
        w(os.path.join(self.src, "records.json"), {"records": {x["id"]: x for x in self.rows}, "class": "equivalent"})
        recs = a.load_records([self.src])
        self.assertEqual(len(recs), len(self.rows))
        self.assertIn("net1", recs)
        # jsonl: a later line for an id wins (retry / alone rerun)
        wl(os.path.join(self.src, "records.jsonl"), [
            {"id": "r1", "kind": "other", "class": "placeholder", "family": "nport"},
            {"id": "r1", "kind": "other", "class": "equivalent", "family": "network", "err": 0.1, "limit": 1.0, "max": 0.0,
             "how": "later", "equiv": {"type": "multi", "nodes": 1, "p": {}, "units": [{"type": "res", "p": {"r": 1.0}, "pins": [0, 1]}]}},
        ])
        self.assertEqual(a.load_records([self.src])["r1"]["class"], "equivalent")

    def test_added_and_stale_records_of_one_kind(self):
        # one kind gets a new equivalent and loses a stale N-port in the same pass: both changes stay
        cat = os.path.join(self.t, "cat3")
        w(os.path.join(cat, "model-equiv", "npn.json"), {"kind": "npn", "models": {"stale": nport(), "keep": nport()}, "count": 2})
        recs = {"stale": {"id": "stale", "kind": "npn", **param_fit()}, "new": {"id": "new", "kind": "npn", **net()}}
        eq, _ = a.load_dir(os.path.join(cat, "model-equiv"))
        p_up, e_up, e_del, _ = a.plan(recs, sorted(recs), eq, {}, set())
        a.apply(cat, p_up, e_up, e_del, "t")
        self.assertEqual(sorted(r(os.path.join(cat, "model-equiv", "npn.json"))["models"]), ["keep", "new"])
        self.assertEqual(sorted(r(os.path.join(cat, "model-params", "npn.json"))["models"]), ["stale"])

    def test_exclude_and_over_limit_records(self):
        eq = {"other": {"bad": net(), "good": net()}, "npn": {}}
        pa = {"npn": {"fit": param_fit()["params"], "hidden": param_fit()["params"]}}
        recs = {i: {"id": i, "kind": "other", **net()} for i in ("bad", "good", "never")}
        recs["fit"] = {"id": "fit", "kind": "npn", **param_fit()}
        recs["hidden"] = {"id": "hidden", "kind": "npn", **net()}
        p_up, e_up, _, st = a.plan(recs, sorted(recs), eq, pa, set(), {"never"})
        self.assertEqual((dict(p_up), dict(e_up), st["skip_excluded"]), ({}, {}, 1))  # stored records count as live
        p_up, e_up, _, st = a.plan(recs, sorted(recs), eq, pa, set(), {"never"}, {"good"})
        self.assertEqual(sorted(e_up["other"]), ["bad"])
        self.assertEqual(sorted(p_up["npn"]), ["fit"])
        self.assertEqual((st["skip_already_live_equiv"], st["skip_behind_params"]), (1, 1))

    def test_a_record_known_to_be_wrong_is_replaced_or_taken_out(self):
        cat = os.path.join(self.t, "cat4")
        fit = param_fit("nmos")["params"]
        cap = {"equiv": {"type": "cap", "p": {"c": 1e-9}}, "err": 0.0, "max": 0.0, "how": "capacitor"}
        w(os.path.join(cat, "model-params", "nmos.json"), {"kind": "nmos", "models": {i: fit for i in ("new_fit", "new_net", "gone", "wait", "good")}})
        w(os.path.join(cat, "model-equiv", "nmos.json"), {"kind": "nmos", "count": 1, "models": {"gone_eq": cap}})
        src = os.path.join(self.t, "run4")
        better = param_fit("nmos")
        better["params"] = dict(better["params"], params={"bf": 1.0})
        none = {"class": "none", "kind": "nmos"}
        wl(os.path.join(src, "records.jsonl"), [
            dict(id="new_fit", kind="nmos", **better), dict(id="new_net", kind="nmos", **net()),
            dict(id="gone", **none), dict(id="gone_eq", **none), dict(id="good", **none)])
        wrong = os.path.join(self.t, "wrong.txt")
        with open(wrong, "w", encoding="utf-8") as fh:
            fh.write("new_fit\nnew_net\ngone\ngone_eq\nwait\n")
        rep = os.path.join(self.t, "rep4.json")
        a.main(["--catalog", cat, "--from", src, "--wrong", wrong, "--report", rep, "--apply"])
        pa = r(os.path.join(cat, "model-params", "nmos.json"))["models"]
        eq = r(os.path.join(cat, "model-equiv", "nmos.json"))["models"]
        # not live and not on the list: the live record stays. No new record: the stored one stays, and is reported
        self.assertEqual(sorted(pa), ["good", "new_fit", "wait"])
        self.assertEqual(pa["new_fit"]["params"], {"bf": 1.0})
        self.assertEqual(sorted(eq), ["new_net"])
        self.assertEqual(r(rep)["ids_by_result"], {"adopted": ["new_fit", "new_net"], "withdrawn": ["gone", "gone_eq"], "wrong_no_new_record": ["wait"]})

    def test_sharding_and_old_shard_removal(self):
        cat = os.path.join(self.t, "cat2")
        src = os.path.join(self.t, "rest2")
        w(os.path.join(cat, "model-equiv", "other.json"), {"kind": "other", "models": {"old": nport()}, "count": 1})
        rows = []
        for i in range(12):
            rows.append({"id": f"e{i:02d}", "kind": "other", "mpn": f"E{i}", "class": "equivalent", "family": "network",
                         "err": 0.01, "limit": 1.0, "max": 0.0, "how": "x" * 400,
                         "equiv": {"type": "multi", "nodes": 2, "p": {}, "units": [{"type": "res", "p": {"r": float(i + 1)}, "pins": [0, 1]}]}})
        wl(os.path.join(src, "records.jsonl"), rows)
        old_max = a.MAX_SHARD
        a.MAX_SHARD = 1200
        try:
            recs = a.load_records([src])
            eq, _ = a.load_dir(os.path.join(cat, "model-equiv"))
            pa = {}
            p_up, e_up, e_del, st = a.plan(recs, sorted(recs), eq, pa, set())
            self.assertEqual(st["adopt_equiv"], 12)
            out = a.apply(cat, p_up, e_up, e_del, "t")
            files = sorted(os.listdir(os.path.join(cat, "model-equiv")))
            shards = [f for f in files if f.startswith("other")]
            self.assertTrue(len(shards) > 1, shards)
            self.assertEqual(shards, [f"other-{i}.json" for i in range(1, len(shards) + 1)])
            self.assertNotIn("other.json", files)  # the old single shard is gone
            got = {}
            for f in shards:
                d = r(os.path.join(cat, "model-equiv", f))
                self.assertEqual(d["parts"], len(shards))
                self.assertGreaterEqual(d["part"], 1)
                got.update(d["models"])
            self.assertEqual(sorted(got), sorted([f"e{i:02d}" for i in range(12)] + ["old"]))  # 12 adopted + old kept
            self.assertEqual(out["index_kinds"], {"other": len(shards)})
            idx = r(os.path.join(cat, "model-equiv", "index.json"))
            self.assertEqual(idx["kinds"], {"other": len(shards)})
            self.assertEqual(idx["count"], 13)
        finally:
            a.MAX_SHARD = old_max


if __name__ == "__main__":
    unittest.main(verbosity=2)
