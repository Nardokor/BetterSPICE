"""Take catalog entries that are not real parts out of the user-facing model library (owner 2026-11-21: "only real parts
in there"), through the same fragment flow index.py and audit_apply.py use for macromodel building blocks.

A non-part is a catalog entry no maker sells as a part: a helper sub-model a vendor file defines for its own parts
(`DIO1`, `DMOD`, `esd1913`, `sw21568`), an open-source PDK primitive (SKY130 cells and devices), a generic behavioural or
macro block (`3_and`, `Generic4Pin`, `UniversalOpAmp2`), a test fixture. The list is made outside this tool (agent NP1,
with the evidence per entry); this tool only applies it, reversibly.

What `apply` does (vendor model files are never touched, so every real part that instantiates a helper still finds the
helper's text by name in its file, and a circuit that names a removed entry by p.model + p.lib still simulates):
  * the entries leave ui/public/catalog/models-*.json (not listed, not searchable, not in Assign model, not counted)
  * each is listed in fragments.json (`audit: true`, `nonpart: <class>`), like the audit's other fragments
  * each is journalled in library/broken/audit/journal/<kind>.json (op `fragment`, agent `nonparts`): audit_apply.py
    restore brings them back, and tools/model-index/audit/zz-nonparts.json (op `fragment`) makes audit_apply.py apply
    reproduce the removal on the next rebuild
  * their datasheet marks leave datasheet-check.json; their model-status / model-params records are kept in the journal
    rows (the caller runs `bspice models reshard` afterwards, which drops records of ids no longer listed)
  * categories.json is recounted (total, kinds, status counts, fragments)

Usage:
    python -I tools/model-index/nonparts_apply.py dry   --list L.json [--out R.json]
    python -I tools/model-index/nonparts_apply.py apply --list L.json --backup DIR [--out R.json]
    python -I tools/model-index/nonparts_apply.py undo  (then `bspice models reshard` to recount status / params)
    python -I tools/model-index/nonparts_apply.py lookup   rewrite fragments.json rows + fragment-params/ from the journal
                                                           (after a rebuild whose audit_apply.py step rewrote fragments.json)
    every command: [--catalog DIR] [--broken DIR] [--decision FILE]   an installed model store or a copy (default: this repo's)

L.json: {"entries": [{"id", "cls", "why", "parents": [...] (optional)}]}.
"""
import argparse
import datetime
import glob
import json
import os
import shutil
import sys
from collections import Counter, defaultdict

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))
CAT = os.path.join(REPO, "ui", "public", "catalog")
BROKEN = os.path.join(REPO, "library", "broken")
DECISION = os.path.join(HERE, "audit", "zz-nonparts.json")
AGENT = "nonparts"


def load_json(p, default=None):
    if not os.path.isfile(p):
        return default
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def save_json(p, d, compact=True):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    tmp = p + ".tmp"
    with open(tmp, "w", encoding="utf-8", newline="\n") as fh:
        if compact:
            json.dump(d, fh, ensure_ascii=False, separators=(",", ":"))
        else:
            json.dump(d, fh, ensure_ascii=False, indent=1)
    os.replace(tmp, p)


def load_catalog(cat=CAT):
    cats = load_json(os.path.join(cat, "categories.json"))
    ents = {}
    for kind, fs in cats["files"].items():
        for f in fs:
            for e in load_json(os.path.join(cat, f), []):
                ents[e["id"]] = (kind, e)
    return cats, ents


def records(cat, sub):
    """{id: (file, record)} of model-status / model-params."""
    out = {}
    for p in glob.glob(os.path.join(cat, sub, "*.json")):
        if os.path.basename(p) == "index.json":
            continue
        for i, r in (load_json(p, {}) or {}).get("models", {}).items():
            out[i] = (os.path.basename(p), r)
    return out


def plan(lst, ents):
    """-> (accepted [(id, cls, why, parents)], skipped [{id, why}])"""
    acc, skip, seen = [], [], set()
    for x in lst["entries"]:
        i = x.get("id")
        if not i or i in seen:
            skip.append({"id": i, "why": "no id or listed twice"})
            continue
        seen.add(i)
        if i not in ents:
            skip.append({"id": i, "why": "not a live catalog entry (already removed, a fragment, or a stale id)"})
            continue
        if not x.get("cls") or not x.get("why"):
            skip.append({"id": i, "why": "no class or no evidence"})
            continue
        acc.append((i, x["cls"], x["why"], x.get("parents") or []))
    return acc, skip


LOOKUP = "fragment-params"


def write_lookup(cat=CAT, broken=BROKEN):
    """What keeps a circuit saved with a removed entry's `modelId` working, from every journal row of this tool:
    fragments.json rows (id, mpn, kind, source, file, line, pins, type, dialect, encrypted, manufacturer: Catalog::find_id
    in bs-models falls back to them, so Simulate finds the file and definition as before) and
    <catalog>/fragment-params/<kind>.json (the live-view fits the reshard dropped from model-params, same record format;
    the app and `bspice app add_part` read them when model-params has no record of the id). Neither is a library list.
    Rerunnable: rows audit_apply.py wrote for the same ids are replaced, fits already in fragment-params are kept when a
    journal row (written by audit_apply.py) carries none."""
    rows = []
    for p in sorted(glob.glob(os.path.join(broken, "audit", "journal", "*.json"))):
        rows += [r for r in (load_json(p, {}) or {}).get("entries", []) if r.get("agent") == AGENT]
    ids = {r["entry"]["id"] for r in rows}
    fp = os.path.join(cat, "fragments.json")
    fl = [x for x in load_json(fp, []) if x["id"] not in ids and x.get("nonpart") is None]
    for r in sorted(rows, key=lambda r: r["entry"]["id"]):
        e = r["entry"]
        fl.append({"id": e["id"], "mpn": e["mpn"], "kind": e["kind"], "source": e["source"], "file": e["file"], "line": e["line"],
                   "pins": e.get("pins", []), "type": e.get("type", ""), "dialect": e.get("dialect", ""), "encrypted": bool(e.get("encrypted")),
                   "manufacturer": e.get("manufacturer"), "parents": r.get("parents") or ["(not a part)"], "reason": r.get("why", ""),
                   "audit": True, "nonpart": r.get("nonpart") or "nonpart"})
    save_json(fp, fl)
    d = os.path.join(cat, LOOKUP)
    old = {}
    for q in glob.glob(os.path.join(d, "*.json")):
        old.update((load_json(q, {}) or {}).get("models", {}))
    by_kind = defaultdict(dict)
    for r in rows:
        i, k = r["entry"]["id"], r["entry"]["kind"]
        f = r.get("params") or old.get(i)
        if f:
            by_kind[k][i] = f
    for q in glob.glob(os.path.join(d, "*.json")):
        if os.path.splitext(os.path.basename(q))[0] not in by_kind:
            os.remove(q)
    for k, m in by_kind.items():
        save_json(os.path.join(d, f"{k}.json"), {"kind": k, "about": "live-view fits of catalog entries taken out of the library as "
                                                 "non-parts (nonparts_apply.py); keyed by catalog id like model-params, not a library list",
                                                 "models": dict(sorted(m.items()))})
    if not by_kind and os.path.isdir(d) and not os.listdir(d):
        os.rmdir(d)
    return len(ids), sum(len(m) for m in by_kind.values())


def apply(acc, backup, stamp, cat=CAT, broken=BROKEN, decision=DECISION):
    cats, ents = load_catalog(cat)
    want = {i: (c, w, p) for i, c, w, p in acc}

    def bk(p):
        # a store on another drive or outside the repo keeps its path below the backup, without the drive colon
        full = os.path.abspath(p)
        inside = os.path.normcase(full).startswith(os.path.normcase(REPO) + os.sep)
        dst = os.path.join(backup, os.path.relpath(full, REPO) if inside else full.replace(":", "").lstrip("\\/"))
        if os.path.exists(p) and not os.path.exists(dst):
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            shutil.copy2(p, dst)

    status, params = records(cat, "model-status"), records(cat, "model-params")
    dsp = os.path.join(cat, "datasheet-check.json")
    ds = load_json(dsp, None)
    journal = defaultdict(list)
    for kind, fs in cats["files"].items():
        for f in fs:
            p = os.path.join(cat, f)
            arr = load_json(p, [])
            keep = []
            for e in arr:
                if e["id"] in want:
                    c, w, par = want[e["id"]]
                    row = {"op": "fragment", "keep": None, "why": f"not a real part ({c}): {w}", "agent": AGENT,
                           "parents": par or None, "nonpart": c, "entry": e}
                    if e["id"] in status:
                        row["status"] = status[e["id"]][1]
                    if e["id"] in params:
                        row["params"] = params[e["id"]][1]
                    if ds and e["id"] in ds.get("models", {}):
                        row["dscheck"] = ds["models"][e["id"]]
                    journal[kind].append(row)
                else:
                    keep.append(e)
            if len(keep) != len(arr):
                bk(p)
                save_json(p, keep)
    for kind, rows in journal.items():
        jp = os.path.join(broken, "audit", "journal", f"{kind}.json")
        bk(jp)
        doc = load_json(jp, {"kind": kind, "generated": stamp, "count": 0, "entries": []})
        new = {r["entry"]["id"] for r in rows}
        doc["entries"] = [r for r in doc["entries"] if not (r.get("agent") == AGENT and r["entry"]["id"] in new)] + rows
        doc["count"] = len(doc["entries"])
        save_json(jp, doc)
    rows = [r for rs in journal.values() for r in rs]
    new_ids = {r["entry"]["id"] for r in rows}
    bk(os.path.join(cat, "fragments.json"))
    for k in journal:
        bk(os.path.join(cat, LOOKUP, f"{k}.json"))
    write_lookup(cat, broken)
    if ds:
        bk(dsp)
        gone = [i for i in ds.get("models", {}) if i in want]
        for i in gone:
            del ds["models"][i]
        ds["count"] = len(ds["models"])
        save_json(dsp, ds, compact=False)
    bk(decision)
    prev = [x for x in (load_json(decision, {}) or {}).get("fragment", []) if x["id"] not in new_ids]
    save_json(decision, {"kind": "nonparts", "generated": stamp, "agent": AGENT,
                         "about": "catalog entries that are not real parts (helper sub-models, PDK primitives, generic blocks, test fixtures): "
                                  "out of the user-facing catalog, listed in fragments.json; the vendor files keep their text (nonparts_apply.py)",
                         "fragment": sorted(prev + [{"id": r["entry"]["id"], "mpn": r["entry"]["mpn"], "kind": r["entry"]["kind"], "class": r["nonpart"],
                                                     "why": r["why"], "parents": r["parents"] or ["(not a part)"]} for r in rows], key=lambda x: x["id"])},
              compact=False)
    sys.path.insert(0, HERE)
    import retire
    cp = os.path.join(cat, "categories.json")
    bk(cp)
    cats = load_json(cp)
    n = len(rows)
    a = cats.setdefault("audit", {})
    a["fragments"] = a.get("fragments", 0) + n
    old = a.get("nonparts", {})
    by = Counter(old.get("by_class", {}))
    by.update(r["nonpart"] for r in rows)
    a["nonparts"] = {"applied": stamp, "removed": old.get("removed", 0) + n, "by_class": dict(by)}
    if "fragments" in cats:
        cats["fragments"] += n
    retire.recount(cat, cats, broken)
    return n


def undo(cat=CAT, broken=BROKEN, decision=DECISION):
    cats = load_json(os.path.join(cat, "categories.json"))
    back = defaultdict(list)
    st, pa, dc = {}, {}, {}
    for p in glob.glob(os.path.join(broken, "audit", "journal", "*.json")):
        doc = load_json(p)
        keep = []
        for r in doc["entries"]:
            if r.get("agent") == AGENT:
                back[doc["kind"]].append(r["entry"])
                for d, k in ((st, "status"), (pa, "params"), (dc, "dscheck")):
                    if k in r:
                        d[r["entry"]["id"]] = (r["entry"]["kind"], r[k])
            else:
                keep.append(r)
        if len(keep) != len(doc["entries"]):
            doc["entries"] = keep
            doc["count"] = len(keep)
            save_json(p, doc)
    ids = {e["id"] for es in back.values() for e in es}
    for kind, es in back.items():
        f = cats["files"][kind][-1]
        arr = load_json(os.path.join(cat, f), [])
        have = {e["id"] for e in arr}
        save_json(os.path.join(cat, f), arr + [e for e in es if e["id"] not in have])
    fp = os.path.join(cat, "fragments.json")
    fl = load_json(fp, [])
    save_json(fp, [x for x in fl if x["id"] not in ids])  # also rows audit_apply.py wrote from zz-nonparts.json (no `nonpart` key)
    write_lookup(cat, broken)  # no journal rows left: fragment-params goes
    # status / params records go back into the kind's first file; `bspice models reshard` then re-splits and recounts
    for sub, recs in (("model-status", st), ("model-params", pa)):
        by_kind = defaultdict(dict)
        for i, (k, r) in recs.items():
            by_kind[k][i] = r
        for k, rs in by_kind.items():
            cands = sorted(glob.glob(os.path.join(cat, sub, f"{k}.json")) + glob.glob(os.path.join(cat, sub, f"{k}-*.json")))
            if not cands:
                continue
            doc = load_json(cands[0])
            doc.setdefault("models", {}).update(rs)
            save_json(cands[0], doc)
    dsp = os.path.join(cat, "datasheet-check.json")
    ds = load_json(dsp, None)
    if ds is not None and dc:
        ds["models"].update({i: r for i, (_, r) in dc.items()})
        ds["models"] = dict(sorted(ds["models"].items()))
        ds["count"] = len(ds["models"])
        save_json(dsp, ds, compact=False)
    if os.path.exists(decision):
        os.remove(decision)
    sys.path.insert(0, HERE)
    import retire
    cats = load_json(os.path.join(cat, "categories.json"))
    a = cats.get("audit", {})
    n = len(ids)
    if "nonparts" in a:
        a.pop("nonparts")
        a["fragments"] = max(0, a.get("fragments", 0) - n)
        if "fragments" in cats:
            cats["fragments"] -= n
    retire.recount(cat, cats, broken)
    print(f"restored {n} entries (run `bspice models reshard` to recount model-status / model-params)")
    return n


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["dry", "apply", "undo", "lookup"])
    ap.add_argument("--list")
    ap.add_argument("--out")
    ap.add_argument("--backup")
    ap.add_argument("--catalog", default=CAT)
    ap.add_argument("--broken", default=BROKEN)
    ap.add_argument("--decision", default=DECISION)
    a = ap.parse_args(argv)
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    if a.cmd == "undo":
        return undo(a.catalog, a.broken, a.decision)
    if a.cmd == "lookup":
        n, f = write_lookup(a.catalog, a.broken)
        print(f"fragments.json rows {n}, fragment-params fits {f}")
        return
    lst = load_json(a.list)
    cats, ents = load_catalog(a.catalog)
    acc, skip = plan(lst, ents)
    before = Counter(k for k, _ in ents.values())
    after = Counter(before)
    for i, *_ in acc:
        after[ents[i][0]] -= 1
    rep = {"generated": stamp, "listed": len(lst["entries"]), "accepted": len(acc), "skipped": skip,
           "entries_before": sum(before.values()), "entries_after": sum(after.values()),
           "by_class": dict(Counter(c for _, c, _, _ in acc)), "before": dict(before), "after": dict(after)}
    if a.out:
        save_json(a.out, rep, compact=False)
    print({k: v for k, v in rep.items() if k != "skipped"}, "skipped", len(skip))
    if a.cmd == "apply":
        if not a.backup:
            sys.exit("--backup DIR required")
        n = apply(acc, a.backup, stamp, a.catalog, a.broken, a.decision)
        print("applied", n)


if __name__ == "__main__":
    main()
