#!/usr/bin/env python3
"""Repair library models whose parameters never arrive (corrected copies in library/raw-fix/dsfix).

Some vendor files call a helper subcircuit with a parameter name the helper does not know, so the value is dropped and the
part runs on the helper's own default. paramfix.json lists the files where that changes what the part does, with the reason,
the repair and the datasheet figures it was checked against. It also lists files with a number that does not read. For every listed part this script writes

    <lib>/raw-fix/dsfix/<vendor>/<MPN>.lib            the part, then the helpers it calls, with the call repaired
    <lib>/raw-fix/dsfix/<vendor>/<MPN>.change.json    what changed, why, the source file with its hash, the figures

The vendor file is only read: a source whose hash is not the listed one is refused. No model text is kept in the repository.

Repairs (`fix` of a group):
    rename   {"helper": NAME, "names": {passed: declared}}      the call uses the name the helper declares
    helper   {"helper": NAME, "use": NAME, "from": SOURCE}      the call uses the maker's own helper with matching names
    text     {"old": TEXT, "new": TEXT, "count": N}             a number that does not read, found exactly N times in the part
    set      {PARAMETER: [listed value, corrected value]}       with either of the two: a slip the model's own figures prove

    python -I tools/model-index/paramfix.py [--lib DIR] [--out DIR] [--check]
    python -I tools/model-index/paramfix.py --bench --bspice PATH [--lib DIR]      figures before and after, in ngspice

Then, on the library the catalogue is built from:
    python -I tools/model-index/dsfix_apply.py [--lib DIR] --ids-out FILE
    bspice models validate --ids FILE --force
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
TABLE = os.path.join(HERE, "paramfix.json")
SUB = re.compile(r"\s*\.subckt\s+(\S+)", re.I)
ENDS = re.compile(r"\s*\.ends\b", re.I)


def write(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(text)


def read_table():
    with open(TABLE, encoding="utf-8") as fh:
        return json.load(fh)


def roots(lib):
    return {"raw": os.path.join(lib, "raw"),
            "kicad": os.path.join(lib, "..", "sources", "models", "KiCad-Spice-Library", "Models")}


def read_source(lib, src):
    """The text lines of a listed source file; refuses a file that is not the one the repair was made for."""
    path = os.path.normpath(os.path.join(roots(lib)[src["source"]], src["file"]))
    with open(path, "rb") as fh:
        data = fh.read()
    got = hashlib.sha256(data).hexdigest()
    if got != src["sha256"]:
        raise SystemExit(f"{path}: sha256 {got} is not the listed {src['sha256']}; check the repair again")
    return data.decode("latin-1").splitlines()


def split_file(lines):
    """({NAME: lines of the subcircuit}, lines outside every subcircuit that carry a card)."""
    subs, outside, cur, depth = {}, [], None, 0
    for ln in lines:
        m = SUB.match(ln)
        if m:
            depth += 1
            if depth == 1:
                cur = subs.setdefault(m.group(1).upper(), [])
                if cur:          # a repeated name: the first definition counts
                    cur = []
        if depth:
            cur.append(ln)
            if ENDS.match(ln):
                depth -= 1
        elif re.match(r"\s*(\.(model|param|func)\b|\+)", ln, re.I):
            outside.append(ln)
    return subs, outside


def logical(lines):
    """[(first index, last index, joined text)] of the cards, continuation and comment lines folded in."""
    out = []
    for i, ln in enumerate(lines):
        s = ln.strip()
        if s.startswith("+") and out:
            out[-1][1] = i
            out[-1][2] += " " + s[1:].split(";")[0]
        elif s and not s.startswith("*"):
            out.append([i, i, s.split(";")[0]])
    return out


def callee(card, names):
    """The subcircuit an X card calls: the last word before the parameters that is a known subcircuit."""
    if not re.match(r"x", card, re.I):
        return None
    head = re.split(r"\bparams\s*:", card, flags=re.I)[0]
    words = [w for w in re.sub(r"\s*=\s*", "=", head).split() if "=" not in w]
    for w in reversed(words[1:]):
        if w.upper() in names:
            return w.upper()
    return None


def rename_call(lines, helper, names, known):
    """(lines, count): in every call of `helper` the passed parameter names become the declared ones."""
    out, n = list(lines), 0
    for a, b, card in logical(lines):
        if callee(card, known) != helper.upper():
            continue
        for old, new in names.items():
            pat = re.compile(r"(?<![\w.{])" + re.escape(old) + r"(?=\s*=)", re.I)
            for i in range(a, b + 1):
                out[i], k = pat.subn(new, out[i])
                n += k
    return out, n


def swap_helper(lines, helper, use, known):
    out, n = list(lines), 0
    for a, b, card in logical(lines):
        if callee(card, known) != helper.upper():
            continue
        for i in range(a, b + 1):
            out[i], k = re.subn(r"(?<!\S)" + re.escape(helper) + r"(?!\S)", use, out[i], flags=re.I)
            n += k
    return out, n


def set_value(lines, name, old, new):
    pat = re.compile(r"(?<![\w.{])(" + re.escape(name) + r"\s*=\s*)" + re.escape(old) + r"(?![\w.])", re.I)
    out, n = [], 0
    for ln in lines:
        ln, k = pat.subn(lambda m: m.group(1) + new, ln)
        out.append(ln)
        n += k
    return out, n


def replace_text(lines, old, new):
    """(lines, count): `old` as a whole number or word becomes `new`; comment lines stay."""
    pat = re.compile(r"(?<![\w.])" + re.escape(old) + r"(?![\w.])")
    out, n = [], 0
    for ln in lines:
        if not ln.lstrip().startswith("*"):
            ln, k = pat.subn(lambda _: new, ln)
            n += k
        out.append(ln)
    return out, n


def closure(subs, name):
    """The subcircuits `name` calls, directly or through another one, in calling order."""
    seen, todo = [], [name.upper()]
    while todo:
        n = todo.pop(0)
        if n in seen:
            continue
        seen.append(n)
        for _, _, card in logical(subs[n]):
            c = callee(card, subs)
            if c:
                todo.append(c)
    return seen[1:]


def repair(lib, group, mpn, cache):
    """The corrected text of one part: [part subcircuit, helpers..., cards outside every subcircuit]."""
    def load(src):
        key = (src["source"], src["file"])
        if key not in cache:
            cache[key] = split_file(read_source(lib, src))
        return cache[key]
    subs, outside = load(group["from"])
    subs = dict(subs)
    fix = group["fix"]
    part = subs[mpn.upper()]
    if fix["kind"] == "rename":
        part, n = rename_call(part, fix["helper"], fix["names"], subs)
    elif fix["kind"] == "helper":
        other, more = load(fix["from"])
        outside = outside + more
        subs[fix["use"].upper()] = other[fix["use"].upper()]
        part, n = swap_helper(part, fix["helper"], fix["use"], subs)
        for h in closure(other, fix["use"]):
            subs[h] = other[h]
    elif fix["kind"] == "text":
        part, n = replace_text(part, fix["old"], fix["new"])
        if n != fix["count"]:
            raise SystemExit(f"{mpn}: {fix['old']} found {n} times, expected {fix['count']}")
    else:
        raise SystemExit(f"unknown repair {fix['kind']}")
    if not n:
        raise SystemExit(f"{mpn}: the repair found nothing to change")
    for name, (old, new) in fix.get("set", {}).items():
        part, n = set_value(part, name, old, new)
        if n != 1:
            raise SystemExit(f"{mpn}: {name}={old} found {n} times, expected once")
    subs[mpn.upper()] = part
    text = list(part)
    for h in closure(subs, mpn):
        text += ["", *subs[h]]
    return text + ([""] + outside if outside else [])


def changes_of(fix):
    if fix["kind"] == "rename":
        ch = {f"{fix['helper']} parameter": [", ".join(fix["names"]), ", ".join(fix["names"].values())]}
    elif fix["kind"] == "text":
        ch = {fix.get("where", "text"): [fix["old"], fix["new"]]}
    else:
        ch = {"helper subcircuit": [fix["helper"], fix["use"]]}
    return {**ch, **{k: [float(a), float(b)] for k, (a, b) in fix.get("set", {}).items()}}


def record(group, mpn, part):
    src = group["from"]
    fig = part.get("figures")
    rec = {
        "part": f"{group['vendor']}/{mpn}", "mpn": mpn, "model": {"id": part["id"], "mpn": mpn},
        "doc": {k: fig[k] for k in ("url", "sha256") if k in fig} if fig else {},
        "basis": "text repair" if group["fix"]["kind"] == "text" else "parameter repair", "why": group["why"], "changes": changes_of(group["fix"]),
        "specs_used": [{"spec": s["spec"], "min": s.get("min"), "typ": s.get("typ"), "max": s.get("max"), "pages": fig["pages"]}
                       for s in fig["specs"]] if fig else [],
        "checks": [s for s in fig["specs"] if "after" in s] if fig else [],
        "original_file": f"{src['source']}/{src['file']}", "original_sha256": src["sha256"],
    }
    if group["fix"]["kind"] == "helper":
        h = group["fix"]["from"]
        rec["helper_file"], rec["helper_sha256"] = f"{h['source']}/{h['file']}", h["sha256"]
    return rec


def header(rec):
    what = "text" if rec["basis"] == "text repair" else "parameters"
    out = [f"* {rec['mpn']}: {what} repaired by BetterSPICE", f"* Original: {rec['original_file']}; the vendor file is not changed"]
    if "helper_file" in rec:
        out.append(f"* Helper: {rec['helper_file']}")
    out.append("* Changed: " + ", ".join(f"{k} {a} -> {b}" for k, (a, b) in rec["changes"].items()))
    out.append(f"* Reason: {rec['why']}")
    for s in rec["checks"]:
        lim = " ".join(f"{k} {s[k]:g}" for k in ("min", "typ", "max") if s.get(k) is not None)
        out.append(f"* {s['spec']}: datasheet {lim}, was {s['before']:g}, now {s['after']:g}")
    return out


def build(lib, out, table):
    cache, done = {}, []
    for g in table["groups"]:
        for mpn, part in g["parts"].items():
            text = repair(lib, g, mpn, cache)
            rec = record(g, mpn, part)
            d = os.path.join(out, g["vendor"])
            os.makedirs(d, exist_ok=True)
            base = os.path.join(d, mpn)
            write(base + ".lib", "\n".join(header(rec) + text) + "\n")
            write(base + ".change.json", json.dumps(rec, indent=1) + "\n")
            done.append(part["id"])
    return done


def run_dc(bspice, path, name, amps):
    """Voltage of a two-pin part at each current, vendor text converted and run in ngspice."""
    flags = 0x08000000 if os.name == "nt" else 0
    env = dict(os.environ, BSPICE_PORT="1")
    conv = subprocess.run([bspice, "models", "convert", path, name], stdin=subprocess.DEVNULL, capture_output=True, text=True,
                          timeout=60, creationflags=flags, env=env, encoding="utf-8", errors="replace")
    lines = conv.stdout.splitlines()
    out = []
    with tempfile.TemporaryDirectory(dir=os.environ.get("PARAMFIX_TMP")) as td:
        for a in amps:
            deck = os.path.join(td, "d.cir")
            write(deck, "\n".join(["paramfix bench", *lines, f"I1 0 a {a:g}", f"X1 a 0 {name}", ".op", ".end"]) + "\n")
            r = subprocess.run([bspice, "ngspice", deck, "--out", "json"], stdin=subprocess.DEVNULL, capture_output=True, text=True,
                               timeout=60, creationflags=flags, env=env, encoding="utf-8", errors="replace")
            try:
                s = {x["raw"].lower(): x["values"] for x in json.loads(r.stdout[r.stdout.index("{"):])["series"]}
                out.append(s["a"][-1])
            except (ValueError, KeyError, IndexError):
                out.append(None)
    return out


def bench(lib, table, bspice, store):
    bad = 0
    with tempfile.TemporaryDirectory(dir=os.environ.get("PARAMFIX_TMP")) as td:
        build(lib, td, table)
        for g in table["groups"]:
            src = os.path.normpath(os.path.join(roots(lib)[g["from"]["source"]], g["from"]["file"]))
            for mpn, part in g["parts"].items():
                specs = [s for s in (part.get("figures") or {}).get("specs", []) if "amps" in s]
                if not specs:
                    continue
                amps = [s["amps"] for s in specs]
                was = run_dc(bspice, src, mpn, amps)
                now = run_dc(bspice, os.path.join(td, g["vendor"], mpn + ".lib"), mpn, amps)
                for s, a, b in zip(specs, was, now):
                    s["before"], s["after"] = (None if a is None else float(f"{a:.5g}")), (None if b is None else float(f"{b:.5g}"))
                    ok = b is not None and s.get("min", b) <= b <= s.get("max", b)
                    bad += not ok
                    print(f"{mpn:22s} {s['spec']:32s} min {s.get('min')} typ {s.get('typ')} max {s.get('max')}  was {s['before']}  now {s['after']}  {'ok' if ok else 'OUTSIDE'}", flush=True)
    if store:
        save(table)
    return bad


def save(table):
    write(TABLE, json.dumps(table, indent=1, ensure_ascii=True) + "\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", default=os.environ.get("BSPICE_LIB", "D:/BetterSPICETest/models/library"))
    ap.add_argument("--out", help="where to write (default <lib>/raw-fix/dsfix)")
    ap.add_argument("--check", action="store_true", help="build in memory only: every source and every repair is found")
    ap.add_argument("--bench", action="store_true")
    ap.add_argument("--write", action="store_true", help="with --bench: store the measured figures in paramfix.json")
    ap.add_argument("--bspice", default=os.environ.get("BSPICE", "bspice"))
    a = ap.parse_args()
    table = read_table()
    if a.bench:
        bad = bench(a.lib, table, a.bspice, a.write)
        print(f"{bad} figures outside the datasheet")
        return 1 if bad else 0
    if a.check:
        cache = {}
        n = sum(1 for g in table["groups"] for m in g["parts"] if repair(a.lib, g, m, cache))
        print(f"{n} parts can be repaired from the library")
        return 0
    done = build(a.lib, a.out or os.path.join(a.lib, "raw-fix", "dsfix"), table)
    print(f"{len(done)} corrected copies written")
    return 0


if __name__ == "__main__":
    sys.exit(main())
