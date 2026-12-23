"""Adopt the records of `bspice models generic` into the live-view catalog stores.

`bspice models generic` (docs/MODELS.md "One automatic run") writes one record per catalog model to
`<catalog>/model-generic/records.jsonl` (+ `records.json`, `_stats.json`). That store is a report, not a live
record: the live view and `bspice models live-cover` read `model-params/<kind>[-n].json` and
`model-equiv/<kind>[-n].json`. This tool copies the live records of a generic run into those two stores:

  * a live record with `params` (class exact | approx) -> `model-params/<kind>.json`, by catalog id, as stored
    (the generic record's `params` is already a model-params record);
  * a live record with `equiv` (class equivalent | functional) -> `model-equiv/<kind>.json`, wrapped as
    `{equiv, err, max, how[, limit, over_limit, built_from_datasheet, class, family]}`: the generic record keeps
    the engine object bare and the error/limit figures beside it. `class` is stored only for a stand-in whose family
    states it (built from a datasheet or a part number);
  * a stale N-port loading record (`model-equiv`, `equiv.type == "nport"`) of an id that now gets a `params` fit
    is removed: the fit is the live view, and the N-port would only be a placeholder fallback.

What is NOT adopted:
  * non-part ids (`non-parts.json`; never live, whatever record they get);
  * ids listed in `--exclude`;
  * ids that are already live (an existing `exact` / `approx` model-params record or a non-N-port model-equiv
    record) - a live record is never replaced, so the pass loses nothing. With `--live-cover` a stored record that
    report counts as over its limit may be replaced;
  * records that are not live (placeholder, none, accurate-only, encrypted, non-part) or are `over_limit`;
  * a record whose class would not be the class `live_cover` reads from it (counted as `class_mismatch`).

Stored records known to be wrong (`--wrong FILE`, ids of fits a later measurement disproved): the new live record
replaces the stored one. When the new record is not live, the stored one is taken out, so the part is no longer live.
Without a new record the stored one stays and is counted as `wrong_no_new_record`, its ids are in the report.

Limits: the generic run stores its own verdict in the record and live-cover must repeat it. `limit` is carried as
stored. For the vendor-network family the generic run stores a normalised error (`err` = worst figure / its limit,
`limit: 1.0`) and the raw AC figure in `max`; live-cover then judges `err <= limit` and `max <= 0.02` (its
network AC limit), the same verdict. For a functional gate the limit is the delay tolerance (0.2), which
live-cover honours over its default 0.0; supervisor / loadsw / reg records carry the family's 1.0. Magnetics
records store the raw DC/AC figures with no `limit`, so live-cover's 0.01 / 0.02 network limits apply.

The written shards follow the catalog convention (`pool::write_shards`): ids sorted, at most 7.5 MB per file,
`<kind>.json` for one file or `<kind>-1..n.json` for several, headers kept and `count` / `classes` / `generated`
refreshed, old shards of a rewritten kind removed after the new ones are in place, and `model-equiv/index.json`
recomputed (kinds -> shard count, count -> records). `model-equiv/_stats.json` and `_rejected.json` belong to
`bspice models equiv` and are not touched (neither the UI nor live-cover reads them). `model-status` is not touched.

Usage:
    python -I tools/model-index/adopt_generic.py [--catalog DIR] [--from PATH ...] [--ids FILE] [--exclude FILE]
                                                 [--live-cover FILE] [--wrong FILE] [--kind K] [--apply] [--report FILE]

`--from` takes a generic-run folder (its `records.jsonl`, else `records.json`) or a records file; default
`<catalog>/model-generic`. Repeat it to merge several runs (later ones win, e.g. an alone rerun over the first
pass). Without `--apply` it is a dry run. Run it while nothing else writes the catalog (the same rule as
`bspice models reshard`); a later `bspice models reshard` / `models validate` / `models equiv` is compatible.

The data run itself is `bspice models generic --all --jobs N`; this tool only moves the finished records. The
catalog gets bigger by the adopted records (the 500-part survey: about 0.8 MB for 337 adopted ids, about 2.5 KB
each, the largest 92 KB).
"""
import argparse
import collections
import json
import os
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))
CAT = os.path.join(REPO, "ui", "public", "catalog")
MAX_SHARD = 7_500_000
LIVE = {"exact", "approx", "equivalent", "functional"}
FUNCTIONAL_TYPES = {"gate", "not", "and", "or", "nand", "nor", "xor", "dff", "counter4", "tri", "timer"}
PARAMS_ABOUT = ("Live-view parameters per catalog model id: engine type/variant/params (numeric only), "
                "class exact | approx | accurate-only. See docs/MODELS.md.")
EQUIV_ABOUT = ("Live-view equivalents of vendor subcircuits per catalog id: "
               "{equiv: {type, variant?, p, pins?}, err, max, band, how}. See docs/MODELS.md.")


def compact(v):
    return json.dumps(v, separators=(",", ":"), ensure_ascii=False)


# ----------------------------------------------------------------------------------------------- records

def _records_of(path):
    """id -> record from a generic-run folder or one records file."""
    if os.path.isdir(path):
        jsonl = os.path.join(path, "records.jsonl")
        if os.path.isfile(jsonl):
            path = jsonl
        else:
            path = os.path.join(path, "records.json")
    if not os.path.isfile(path):
        raise SystemExit(f"adopt_generic: no records at {path} (run `bspice models generic` first, or pass --from)")
    m = {}
    if path.endswith(".jsonl"):
        with open(path, encoding="utf-8") as fh:
            for line in fh:
                line = line.strip()
                if line:
                    r = json.loads(line)
                    if r.get("id"):
                        m[r["id"]] = r  # a later line wins (a retry / an alone rerun)
        return m
    with open(path, encoding="utf-8") as fh:
        doc = json.load(fh)
    if isinstance(doc, dict) and isinstance(doc.get("records"), dict):
        return {i: r for i, r in doc["records"].items() if isinstance(r, dict)}
    raise SystemExit(f"adopt_generic: {path} has no `records` object")


def load_records(paths):
    m = {}
    for p in paths:
        m.update(_records_of(p))
    return m


def states_class(rec):
    """True when the family of `rec` states the class itself (a stand-in for a model that cannot be measured), so the
    class is stored with the record as `bspice models equiv` stores it. A nominal inductor from the maker's part-number
    code is `functional`; its `ind` type alone would read as `equivalent`, a match to a measured vendor model."""
    return bool(rec.get("built_from_datasheet")) or str(rec.get("family") or "").startswith("partnum-")


def expected_class(rec):
    """What `live_cover::class_of` reads from the record this tool would write for `rec` (params first, else equiv)."""
    if rec.get("params") is not None:
        pc = rec["params"].get("class")
        if pc in ("exact", "approx"):
            return pc
    e = rec.get("equiv")
    if e is None:
        return "none"
    t = e.get("type")
    if not t:
        return "none"
    if states_class(rec) and rec.get("class") in LIVE:
        return rec["class"]
    if t == "nport":
        has = any(k in e for k in ("table", "function", "outputs", "func")) or any(
            k in (e.get("p") or {}) for k in ("table", "function", "outputs", "func")
        )
        return "functional" if has else "placeholder"
    if t == "multi":
        units = e.get("units") or []
        if units and all(u.get("type") in FUNCTIONAL_TYPES for u in units):
            return "functional"
        return "equivalent"
    return "functional" if t in FUNCTIONAL_TYPES else "equivalent"


def equiv_record(rec):
    """The model-equiv record for a generic record holding a bare engine `equiv` (or a full record)."""
    if "equiv" in rec["equiv"]:
        out = dict(rec["equiv"])
    else:
        out = {"equiv": rec["equiv"]}
    out["err"] = rec.get("err")
    out["max"] = rec.get("max")
    out["how"] = rec.get("how", "")
    # carry the generic run's own limit: network err is normalised (limit 1.0; max raw against 0.02), a functional
    # gate carries its delay tolerance (0.2), supervisor / loadsw / reg carry 1.0; magnetics has none and keeps
    # live-cover's 0.01 / 0.02 network limits
    if rec.get("limit") is not None:
        out["limit"] = rec["limit"]
    if rec.get("limit_max") is not None:
        out["limit_max"] = rec["limit_max"]
    if rec.get("over_limit"):
        out["over_limit"] = True
    if rec.get("built_from_datasheet"):
        out["built_from_datasheet"] = True
    if states_class(rec):
        out["class"] = rec["class"]
        if rec.get("family"):
            out["family"] = rec["family"]
    return out


# ------------------------------------------------------------------------------------------------- shards

def shard_files(dirpath, kind):
    """The existing files of a kind, as `pool::shard_files`: `<kind>.json`, else `<kind>-1..n.json`."""
    v = []
    if os.path.isfile(os.path.join(dirpath, kind + ".json")):
        v.append(kind + ".json")
    for i in range(1, 100):
        f = f"{kind}-{i}.json"
        if os.path.isfile(os.path.join(dirpath, f)):
            v.append(f)
        else:
            break
    return v


def load_dir(dirpath):
    """kind -> {id: record} and kind -> header of its first shard."""
    models = collections.defaultdict(dict)
    headers = {}
    if not os.path.isdir(dirpath):
        return models, headers
    for f in sorted(os.listdir(dirpath)):
        if not f.endswith(".json") or f.startswith("_") or f == "index.json":
            continue
        with open(os.path.join(dirpath, f), encoding="utf-8") as fh:
            d = json.load(fh)
        kind = d.get("kind") or f.rsplit(".json", 1)[0].rsplit("-", 1)[0]
        if kind not in headers:
            headers[kind] = {k: v for k, v in d.items() if k != "models"}
        for i, v in (d.get("models") or {}).items():
            models[kind][i] = v
    return models, headers


def write_kind(dirpath, kind, models, base_header, stamp, equiv=False):
    """Write one kind as `pool::write_shards` does: ids sorted, 7.5 MB parts, new files before old ones go."""
    os.makedirs(dirpath, exist_ok=True)
    old = shard_files(dirpath, kind)
    parts = [[]]
    size = 0
    for i in sorted(models):
        v = models[i]
        s = len(i) + len(compact(v)) + 8
        if size + s > MAX_SHARD and parts[-1]:
            parts.append([])
            size = 0
        size += s
        parts[-1].append((i, v))
    names = []
    n = len(parts)
    for p, rows in enumerate(parts):
        name = f"{kind}.json" if n == 1 else f"{kind}-{p + 1}.json"
        h = dict(base_header)
        h["kind"] = kind
        h["generated"] = stamp
        h["part"] = p + 1
        h["parts"] = n
        if equiv:
            h["count"] = len(models)
        else:
            h["classes"] = dict(sorted(collections.Counter(v.get("class") for v in models.values()).items()))
        h["models"] = dict(rows)
        with open(os.path.join(dirpath, name + ".tmp"), "w", encoding="utf-8", newline="") as fh:
            fh.write(compact(h))
        names.append(name)
    for name in names:
        os.replace(os.path.join(dirpath, name + ".tmp"), os.path.join(dirpath, name))
    for f in old:
        if f not in names:
            os.remove(os.path.join(dirpath, f))
    return names


def write_index(ed, stamp):
    """Recompute model-equiv/index.json: kinds -> shard count (kinds with records only), count -> records."""
    shards = collections.Counter()
    recs = collections.Counter()
    if os.path.isdir(ed):
        for f in sorted(os.listdir(ed)):
            if not f.endswith(".json") or f.startswith("_") or f == "index.json":
                continue
            with open(os.path.join(ed, f), encoding="utf-8") as fh:
                d = json.load(fh)
            k = d.get("kind") or f.rsplit(".json", 1)[0].rsplit("-", 1)[0]
            shards[k] += 1
            recs[k] += len(d.get("models") or {})
    kinds = {k: shards[k] for k in sorted(shards) if recs[k] > 0}
    with open(os.path.join(ed, "index.json"), "w", encoding="utf-8", newline="") as fh:
        fh.write(compact({"kinds": kinds, "generated": stamp, "count": sum(recs.values())}))
    return {"kinds": kinds, "count": sum(recs.values())}


# -------------------------------------------------------------------------------------------------- plan

def plan(records, ids, eq_old, pa_old, nonparts, exclude=(), live_ids=None, wrong=(), detail=None):
    """Work out the upserts and removals. Returns (params upserts, equiv upserts, equiv removals, counters).

    `exclude`: ids never adopted. `live_ids`: the ids live-cover counts as live and within their limit;
    a stored record of any other id may be replaced. Without it every stored fit or equivalent counts as live.
    `wrong`: ids whose stored record is known to be wrong. `detail`: a dict that gets `params_removals`
    (kind -> ids), and the ids adopted, withdrawn and `wrong_no_new_record`."""
    detail = {} if detail is None else detail
    detail.update({"params_removals": collections.defaultdict(set), "adopted": [], "withdrawn": [], "wrong_no_new_record": []})
    p_del = detail["params_removals"]
    wrong = set(wrong)
    stored = {i: k for d in (pa_old, eq_old) for k, m in d.items() for i in m if i in wrong}

    def withdraw(i):
        k = stored.get(i)
        if k is None:
            return
        hit = False
        if pa_old.get(k, {}).get(i, {}).get("class") in ("exact", "approx"):
            p_del[k].add(i)
            hit = True
        e = eq_old.get(k, {}).get(i)
        if e is not None and e.get("equiv", {}).get("type") != "nport":
            e_del[k].add(i)
            hit = True
        if hit:
            st["withdrawn"] += 1
            detail["withdrawn"].append(i)

    p_up = collections.defaultdict(dict)
    e_up = collections.defaultdict(dict)
    e_del = collections.defaultdict(set)
    st = collections.Counter()
    for i in sorted(wrong - set(records)):
        if i in stored:
            st["wrong_no_new_record"] += 1
            detail["wrong_no_new_record"].append(i)
    for i in ids:
        r = records.get(i)
        if r is None:
            st["no_record"] += 1
            continue
        if r.get("class") not in LIVE:
            st["skip_not_live"] += 1
            if i in wrong:
                withdraw(i)
            continue
        if r.get("over_limit"):
            st["skip_over_limit"] += 1
            if i in wrong:
                withdraw(i)
            continue
        if i in nonparts:
            st["skip_non_part"] += 1
            continue
        if i in exclude:
            st["skip_excluded"] += 1
            continue
        kind = r.get("kind") or ""
        if not kind:
            st["skip_no_kind"] += 1
            continue
        if expected_class(r) != r["class"]:
            st["class_mismatch"] += 1
            continue
        # never replace a live record: 0 lost
        ex_p = pa_old.get(kind, {}).get(i)
        ex_e = eq_old.get(kind, {}).get(i)
        over = i in wrong or (live_ids is not None and i not in live_ids)
        if ex_p is not None and ex_p.get("class") in ("exact", "approx"):
            if not over:
                st["skip_already_live_params"] += 1
                continue
            if r.get("params") is None and i in wrong:  # the wrong fit goes, the equivalent comes in its place
                p_del[kind].add(i)
            elif r.get("params") is None:  # live-cover reads the stored params first: the equivalent would never be seen
                st["skip_behind_params"] += 1
                continue
        if not over and ex_e is not None and (ex_e.get("equiv", {}).get("type") != "nport" or ex_e.get("built_from_datasheet")):
            st["skip_already_live_equiv"] += 1
            continue
        if r.get("params") is not None:
            p_up[kind][i] = r["params"]
            detail["adopted"].append(i)
            st["adopt_params"] += 1
            if ex_e is not None and ex_e.get("equiv", {}).get("type") == "nport":  # stale N-port placeholder under a now-fitted id
                e_del[kind].add(i)
                st["drop_stale_nport"] += 1
        elif r.get("equiv") is not None:
            e_up[kind][i] = equiv_record(r)
            detail["adopted"].append(i)
            st["adopt_equiv"] += 1
        else:
            st["skip_no_payload"] += 1
    return p_up, e_up, e_del, st


def apply(cat, p_up, e_up, e_del, stamp, p_del=None, wrong=()):
    """Write the planned changes under `cat`. Returns counters."""
    out = collections.Counter()
    p_del = p_del or {}
    if not p_up and not e_up and not e_del and not p_del:
        return out
    pd = os.path.join(cat, "model-params")
    ed = os.path.join(cat, "model-equiv")
    pa_old, pa_hdr = load_dir(pd)
    eq_old, eq_hdr = load_dir(ed)
    for kind in sorted(set(p_up) | set(p_del)):
        ups = p_up.get(kind, {})
        models = dict(pa_old.get(kind, {}))
        for i in p_del.get(kind, ()):
            if models.pop(i, None) is not None:
                out["wrong_params_removed"] += 1
        models.update(ups)
        base = dict(pa_hdr.get(kind) or {"about": PARAMS_ABOUT})
        for k in ("part", "parts", "generated", "kind", "count", "classes"):
            base.pop(k, None)
        names = write_kind(pd, kind, models, base, stamp)
        out["model_params_files"] += len(names)
        out["model_params_records"] += len(ups)
    # one write per kind: the stale N-port records go out and the new ones come in together
    for kind in sorted(set(e_up) | set(e_del)):
        models = dict(eq_old.get(kind, {}))
        # only a stale N-port placeholder and an equivalent known to be wrong are dropped
        drop = [i for i in e_del.get(kind, ()) if models.get(i, {}).get("equiv", {}).get("type") == "nport"]
        bad = [i for i in e_del.get(kind, ()) if i in models and i not in drop and i in wrong]
        for i in drop + bad:
            del models[i]
        ups = e_up.get(kind, {})
        if not drop and not bad and not ups:
            continue
        models.update(ups)
        base = dict(eq_hdr.get(kind) or {"about": EQUIV_ABOUT})
        for k in ("part", "parts", "generated", "kind", "count", "classes"):
            base.pop(k, None)
        names = write_kind(ed, kind, models, base, stamp, equiv=True)
        out["model_equiv_files"] += len(names)
        out["model_equiv_records"] += len(ups)
        out["stale_nport_removed"] += len(drop)
        out["wrong_equiv_removed"] += len(bad)
    idx = write_index(ed, stamp)
    out["index_count"] = idx["count"]
    out["index_kinds"] = idx["kinds"]
    return out


# --------------------------------------------------------------------------------------------------- CLI

def main(argv=None):
    ap = argparse.ArgumentParser(description="Adopt the live records of `bspice models generic` into the live-view catalog stores.")
    ap.add_argument("--catalog", default=CAT, help="catalog folder (default ui/public/catalog)")
    ap.add_argument("--from", dest="src", action="append", default=None, metavar="PATH",
                    help="generic-run folder (records.jsonl / records.json) or a records file; repeatable; default <catalog>/model-generic")
    ap.add_argument("--ids", help="file of catalog ids, one per line (default: every record in --from)")
    ap.add_argument("--exclude", metavar="FILE", help="file of catalog ids never to adopt, one per line")
    ap.add_argument("--live-cover", metavar="FILE",
                    help="a `bspice models live-cover` report: a stored record it counts as over its limit may be replaced")
    ap.add_argument("--wrong", metavar="FILE",
                    help="ids whose stored record is known to be wrong: replaced by the new live record, taken out when the new record is not live")
    ap.add_argument("--kind", help="only adopt records of this catalog kind")
    ap.add_argument("--apply", action="store_true", help="write the shards (default: dry run, report only)")
    ap.add_argument("--report", help="write the report JSON here")
    a = ap.parse_args(argv)
    cat = os.path.abspath(a.catalog)
    src = a.src or [os.path.join(cat, "model-generic")]
    records = load_records(src)
    if a.ids:
        with open(a.ids, encoding="utf-8") as fh:
            ids = [l.strip() for l in fh if l.strip()]
    else:
        ids = sorted(records)
    if a.kind:
        ids = [i for i in ids if (records.get(i) or {}).get("kind") == a.kind]
    # a catalog without non-parts.json has no non-parts (as live_cover)
    nonparts = set()
    npp = os.path.join(cat, "non-parts.json")
    if os.path.isfile(npp):
        with open(npp, encoding="utf-8") as fh:
            nonparts = set(json.load(fh).get("non_parts") or {})
    eq_old, _ = load_dir(os.path.join(cat, "model-equiv"))
    pa_old, _ = load_dir(os.path.join(cat, "model-params"))
    exclude = set()
    if a.exclude:
        with open(a.exclude, encoding="utf-8") as fh:
            exclude = {l.strip() for l in fh if l.strip()}
    live_ids = None
    if a.live_cover:
        with open(a.live_cover, encoding="utf-8") as fh:
            live_ids = {i for i, v in json.load(fh)["models"].items() if v.get("live") and not v.get("over_limit")}
    wrong = set()
    if a.wrong:
        with open(a.wrong, encoding="utf-8") as fh:
            wrong = {l.strip() for l in fh if l.strip()}
    detail = {}
    p_up, e_up, e_del, st = plan(records, ids, eq_old, pa_old, nonparts, exclude, live_ids, wrong, detail)
    p_del = detail["params_removals"]
    rep = {
        "tool": "adopt_generic", "catalog": cat, "from": src, "records": len(records), "ids": len(ids),
        "counters": dict(sorted(st.items())),
        "params_kinds": {k: len(v) for k, v in sorted(p_up.items())},
        "equiv_kinds": {k: len(v) for k, v in sorted(e_up.items())},
        "equiv_removals": {k: len(v) for k, v in sorted(e_del.items())},
        "params_removals": {k: len(v) for k, v in sorted(p_del.items())},
    }
    stamp = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    if a.apply:
        rep["applied"] = dict(apply(cat, p_up, e_up, e_del, stamp, p_del, wrong))
    print(json.dumps(rep, indent=1))
    if a.report:
        rep["ids_by_result"] = {k: sorted(detail[k]) for k in ("adopted", "withdrawn", "wrong_no_new_record")}
        with open(a.report, "w", encoding="utf-8") as fh:
            json.dump(rep, fh, indent=1)


if __name__ == "__main__":
    main()
