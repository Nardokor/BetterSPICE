#!/usr/bin/env python3
"""File-format compatibility test (docs/COMPATIBILITY.md, M10).

tests/compat/files holds circuits (.bsc) and parts (.bspart) saved by released versions; the file name starts with the
first release that contained that exact file. For each one the current bspice must open it with no error and reproduce the
frozen reference in tests/compat/expected.json:
  .bsc     `bspice validate` exits 0, `bspice op` gives the frozen node voltages, `bspice tran` gives the frozen summary
           (the final value, minimum and maximum of every series, the number of points)
  .bspart  `bspice parts validate` exits 0
The reference was taken once from the 1.0 development build (the released builds of 0.2 to 0.9 are not runnable here); it is
regenerated only on purpose:  python tools/test/compat.py --update
Prints one JSON line per check ({"id","ok","skip","ms","msg"}) for the tier runner. BSPICE_BIN or BSPICE names the binary.
"""
import json, math, os, subprocess, sys, time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
DIR = REPO / "tests" / "compat"
EXP = DIR / "expected.json"
REL, ABS = 1e-6, 1e-9          # op: node voltages
TREL = 1e-4                    # tran: relative to the signal's own span
ENV = dict(os.environ, BSPICE_PORT="1")
ENV.setdefault("BSPICE_PSPICE", "off")  # PSpice is never started, unless BSPICE_PSPICE names it


def bspice():
    for k in ("BSPICE_BIN", "BSPICE", "BSPICE_EXE"):
        if os.environ.get(k) and Path(os.environ[k]).exists():
            return os.environ[k]
    for p in ("target/quick/bspice.exe", "target/release/bspice.exe", "target/release/bspice"):
        if (REPO / p).exists():
            return str(REPO / p)
    return None


def run(exe, *args, timeout=120):
    r = subprocess.run([exe, *args], capture_output=True, text=True, timeout=timeout, env=ENV, stdin=subprocess.DEVNULL, cwd=str(REPO))
    return r.returncode, r.stdout, r.stderr


def op_of(exe, f):
    rc, out, err = run(exe, "op", str(f))
    if rc != 0:
        raise RuntimeError(f"op exit {rc}: {(out or err)[:200]}")
    j = json.loads(out)
    return dict(zip(j["net_names"], j["node_v"]))


def tran_of(exe, f):
    rc, out, err = run(exe, "tran", str(f), "--out", "json", timeout=300)
    if rc != 0:
        raise RuntimeError(f"tran exit {rc}: {(out or err)[:200]}")
    j = json.loads(out)
    s = {}
    for x in j.get("series", []):
        v = [a for a in x["values"] if isinstance(a, (int, float)) and math.isfinite(a)]
        if v:
            s[x["name"]] = {"last": v[-1], "min": min(v), "max": max(v), "n": len(x["values"])}
    return s


def close(a, b, span):
    return abs(a - b) <= max(ABS, REL * abs(b)) if span is None else abs(a - b) <= TREL * max(span, 1e-12) + 1e-12


def compare(exp, got):
    bad = []
    for k, v in exp["op"].items():
        if k not in got["op"] or not close(got["op"][k], v, None):
            bad.append(f"op {k}: {got['op'].get(k)} != {v}")
    for k, e in exp["tran"].items():
        g = got["tran"].get(k)
        if g is None:
            bad.append(f"tran {k} missing")
            continue
        span = e["max"] - e["min"]
        for m in ("last", "min", "max"):
            if not close(g[m], e[m], max(span, abs(e[m]) * 1e-3)):
                bad.append(f"tran {k} {m}: {g[m]} != {e[m]}")
        if g["n"] != e["n"] and abs(g["n"] - e["n"]) > 0.02 * e["n"]:
            bad.append(f"tran {k} points {g['n']} != {e['n']}")
    return bad[:3]


def emit(id_, ok, t0, msg="", skip=False):
    print(json.dumps({"id": id_, "ok": ok, "skip": skip, "ms": int((time.time() - t0) * 1000), "msg": msg}), flush=True)


def main():
    update = "--update" in sys.argv
    exe = bspice()
    t0 = time.time()
    if not exe:
        emit("compat", True, t0, "no bspice binary: skipped", skip=True)
        return 0
    expected = {} if update else json.loads(EXP.read_text(encoding="utf8"))
    files = sorted((DIR / "files").iterdir())
    fails = 0
    out = {}
    for f in files:
        t = time.time()
        id_ = "compat/" + f.name
        try:
            if f.suffix == ".bspart":
                rc, o, e = run(exe, "parts", "validate", str(f))
                ok = rc == 0
                emit(id_, ok, t, "" if ok else f"parts validate exit {rc}: {(o or e)[:200]}")
                fails += not ok
                continue
            rc, o, e = run(exe, "validate", str(f))
            if rc != 0:
                emit(id_, False, t, f"validate exit {rc}: {(o or e)[:200]}")
                fails += 1
                continue
            got = {"op": op_of(exe, f), "tran": tran_of(exe, f)}
            if update:
                out[f.name] = got
                emit(id_, True, t, "reference written")
                continue
            if f.name not in expected:
                emit(id_, False, t, "no frozen reference (run --update on purpose)")
                fails += 1
                continue
            bad = compare(expected[f.name], got)
            emit(id_, not bad, t, "; ".join(bad))
            fails += bool(bad)
        except Exception as ex:  # a file that does not open is the failure this test exists for
            emit(id_, False, t, f"{type(ex).__name__}: {str(ex)[:200]}")
            fails += 1
    if update:
        EXP.write_text(json.dumps(out, indent=0, sort_keys=True, separators=(",", ":")) + "\n", encoding="utf8")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
