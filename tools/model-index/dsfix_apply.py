"""Point catalog entries at their datasheet-corrected copy (agent FXD1, datasheet program).

The fixer (part-check/tool/fxd1_fix.py) writes, per fixed part, library/raw-fix/dsfix/<vendor>/<MPN>.lib (header with the
datasheet, the change and the before / after figures, then the corrected card) and <MPN>.change.json beside it. The vendor
original in library/raw is never touched. This script repoints the part's catalog entry at the corrected copy so the app
places and simulates the corrected model, and keeps the original reachable:

    entry.file / line / source  -> the raw-fix copy (source "rawfix", file "dsfix/<vendor>/<MPN>.lib")
    entry.original              -> {id, source, file, line}: where the vendor model still is (library/raw/...)
    entry.dsfix                 -> {datasheet, changed, basis, pages, specs}: what the app says about the correction

The entry's id and mpn do not change, so saved circuits, aliases, model-status and the datasheet-check records keep working.
Rerunnable (an entry that already carries `dsfix` is updated, not repointed twice). Run it again after every rebuild of the
catalog (index.py re-creates the vendor entry), then `bspice models validate --ids <file> --force` on the ids it prints.

    python -I tools/model-index/dsfix_apply.py [--lib D:/BetterSPICETest/models/library] [--catalog DIR ...] [--dry]
                                               [--ids-out FILE]
"""
import argparse
import collections
import glob
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))


def norm(s):
    return re.sub(r"[^a-z0-9]", "", (s or "").lower())


def model_line(path):
    """(1-based line, name) of the first .model / .subckt card of the corrected file."""
    for n, line in enumerate(open(path, encoding="utf-8", errors="replace"), 1):
        m = re.match(r"\s*\.(?:model|subckt)\s+(\S+)", line, re.I)
        if m:
            return n, m.group(1).split("(")[0]
    return None, None


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", default=os.environ.get("BSPICE_LIB", "D:/BetterSPICETest/models/library"))
    ap.add_argument("--catalog", action="append")
    ap.add_argument("--dry", action="store_true")
    ap.add_argument("--ids-out")
    a = ap.parse_args(argv)
    cats = a.catalog or [os.path.join(REPO, "ui", "public", "catalog")]
    fixes = []
    for cj in sorted(glob.glob(os.path.join(a.lib, "raw-fix", "dsfix", "*", "*.change.json"))):
        c = json.load(open(cj, encoding="utf-8"))
        lib = cj[:-len(".change.json")] + ".lib"
        if not os.path.exists(lib):
            print("missing", lib)
            continue
        rel = os.path.relpath(lib, os.path.join(a.lib, "raw-fix")).replace("\\", "/")
        line, name = model_line(lib)
        pages = sorted({p for s in c.get("specs_used", []) for p in s.get("pages", [])})
        ch = ", ".join("%s %s -> %s" % (k, "%.6g" % o if isinstance(o, (int, float)) else o, "%.6g" % n if isinstance(n, (int, float)) else n)
                       for k, (o, n) in c["changes"].items())
        fixes.append({"id": (c.get("model") or {}).get("id"), "rel": rel, "line": line, "name": name, "mpn": c.get("mpn"),
                      "dsfix": {"datasheet": (c.get("doc") or {}).get("url"), "changed": ch, "basis": c.get("basis", "typical"),
                                "pages": pages, "specs": len(c.get("checks", []))}})
    byid = {f["id"]: f for f in fixes if f["id"]}
    ids_done, warn, reverted = [], [], []
    for cat in cats:
        moved = collections.Counter()  # source -> entries that left it for rawfix
        for sf in sorted(glob.glob(os.path.join(cat, "models-*.json"))):
            txt = open(sf, encoding="utf-8").read()
            arr = json.loads(txt)
            changed = False
            for e in arr:
                f = byid.get(e["id"])
                if not f:
                    if "dsfix" in e and "original" in e:   # the correction was withdrawn: back to the vendor model
                        o = e.pop("original")
                        e["source"], e["file"], e["line"] = o["source"], o["file"], o["line"]
                        del e["dsfix"]
                        changed = True
                        reverted.append(e["id"])
                        if o["source"] != "rawfix":
                            moved[o["source"]] -= 1
                    continue
                if norm(f["name"]) != norm(e["mpn"]):
                    warn.append(f"{e['id']}: card name {f['name']} != entry mpn {e['mpn']}; not repointed")
                    continue
                if "original" not in e:
                    e["original"] = {"id": e["id"], "source": e["source"], "file": e["file"], "line": e["line"]}
                    if e["source"] != "rawfix":
                        moved[e["source"]] += 1
                e["source"], e["file"], e["line"] = "rawfix", f["rel"], f["line"]
                e["dsfix"] = f["dsfix"]
                changed = True
                ids_done.append(e["id"])
            if changed and not a.dry:
                open(sf, "w", encoding="utf-8", newline="").write(json.dumps(arr, ensure_ascii=False, separators=(",", ":")))
        cj_path = os.path.join(cat, "categories.json")
        if os.path.exists(cj_path) and any(moved.values()) and not a.dry:
            cd = json.load(open(cj_path, encoding="utf-8"))
            for s, n in moved.items():
                cd["sources"][s]["count"] -= n
                cd["sources"]["rawfix"]["count"] += n
            old = open(cj_path, encoding="utf-8").read()
            nl = chr(10) if old.endswith(chr(10)) else ""
            open(cj_path, "w", encoding="utf-8", newline="").write(json.dumps(cd, ensure_ascii=False, indent=1) + nl)
        print(f"{cat}: {len(reverted)} withdrawn corrections put back on the vendor model")
        print(f"{cat}: {len(set(ids_done))} entries pointed at their corrected copy ({sum(moved.values())} moved to rawfix)")
        ids_done_cat = ids_done
        ids_done = []
        reverted = []
    for w in warn:
        print("WARN", w)
    if a.ids_out:
        open(a.ids_out, "w").write("\n".join(sorted(set(ids_done_cat))) + "\n")


if __name__ == "__main__":
    main()
