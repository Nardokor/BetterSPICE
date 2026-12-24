"""Rebuild the model catalog end to end (run on main after merges):

    0. restore     retired entries go back into the shards (retire.py restore), so they are judged again
    1. index       tools/model-index/index.py (catalog shards, fragments.json; bakes status + issues); corrected models in
                   library/raw-fix/audit/<kind>/ are indexed with the rest of library/raw-fix (source `rawfix`)
    1b. audit      tools/model-index/audit_apply.py apply: the model-audit decisions (tools/model-index/audit/*.json: one
                   model per part, rekinds, renames, maker / metadata merges, corrected models, retired junk) go into the
                   shards; aliases.json maps every dropped id to its keeper (saved circuits keep resolving); reversible
                   with `audit_apply.py restore`
    2. reshard     bspice models reshard (status / params follow the catalog's ids and kinds)
    3. validate    bspice models validate --kind all: every id without a result (new or changed entries) plus,
                   with --retry-broken (default), every broken one, re-run with all current fixes
    3b. rekind     tools/model-index/rekind.py: entries that run but show no behaviour of their kind (the kind's bench finished
                   its pin / supply / polarity / gate-drive search without a pass) move to `other` and are validated there;
                   kind-overrides.json remembers them for the next index run
    4. check       bspice models check --out tools/model-index/check-report.json
    5. global-deps tools/model-index/global_deps.py (resolver index of generic parts; a change needs a bspice rebuild
                   and another --skip-index run, the script says so)
    6. replace     tools/model-index/replace.py (+ docs/replacements/*.json from the other agents)
    7. bake        tools/model-index/bake.py (st, issue, replacedBy into the shards)
    8. coverage    tools/model-index/coverage.py (docs/MODEL_COVERAGE.md)
    9. retire      only with --retire: every entry that does not run (not works / converted in ngspice, no PSpice
                   pass, no running replacedBy), encrypted ones included, leaves the catalog: records in
                   ui/public/catalog/broken/, library/broken/{README.md,index.csv}, copies of the model files in
                   library/broken/files/ (retire.py; originals stay, restore at the next rebuild reverses it)

Usage:
    python -I tools/model-index/rebuild.py [--jobs 6] [--skip-index] [--no-retry-broken] [--retire] [--bspice PATH]
                                           [--from STEP] [--only STEP,STEP]
"""
import argparse
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))
STEPS = ["restore", "index", "audit", "reshard", "validate", "rekind", "check", "global-deps", "replace", "bake", "coverage", "retire"]


os.environ.setdefault("BSPICE_PSPICE", "off")  # PSpice is never started, unless BSPICE_PSPICE names it


def run(cmd, ok=(0,), **kw):
    print("\n$ " + " ".join(cmd), flush=True)
    t0 = time.time()
    r = subprocess.run(cmd, cwd=REPO, **kw)
    print(f"  ({time.time() - t0:.0f} s, exit {r.returncode})", flush=True)
    if r.returncode not in ok:
        sys.exit(f"step failed: {' '.join(cmd)}")
    return r


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("--skip-index", action="store_true", help="keep the current shards (no index.py)")
    ap.add_argument("--no-retry-broken", action="store_true")
    ap.add_argument("--retire", action="store_true", help="run the retire step at the end")
    ap.add_argument("--bspice", default=os.path.join(REPO, "target", "release", "bspice.exe" if os.name == "nt" else "bspice"))
    ap.add_argument("--from", dest="start", default="restore", choices=STEPS)
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    py = [sys.executable, "-I"]
    tools = lambda name: os.path.join(HERE, name)
    only = [s for s in a.only.split(",") if s]
    todo = only or STEPS[STEPS.index(a.start):]
    if a.skip_index and "index" in todo:
        todo.remove("index")
    if not a.retire and "retire" in todo and "retire" not in only:
        todo.remove("retire")
    needs_bspice = any(s in todo for s in ("reshard", "validate", "rekind", "check"))
    if needs_bspice and not os.path.isfile(a.bspice):
        run(["cargo", "build", "--release", "-p", "bs-cli"])
    print("steps: " + ", ".join(todo))
    report = os.path.join(HERE, "check-report.json")
    gd = os.path.join(REPO, "crates", "bs-models", "data", "global-deps.tsv")
    for step in todo:
        if step == "restore":
            run(py + [tools("retire.py"), "restore"])
        elif step == "index":
            run(py + [tools("index.py"), "--jobs", str(a.jobs)])
        elif step == "audit":
            run(py + [tools("audit_apply.py"), "apply"])
        elif step == "reshard":
            run([a.bspice, "models", "reshard"])
        elif step == "validate":
            cmd = [a.bspice, "models", "validate", "--kind", "all", "--jobs", str(a.jobs)]
            if not a.no_retry_broken:
                cmd.append("--retry-broken")
            run(cmd)
        elif step == "rekind":
            moved = os.path.join(HERE, "rekind-moved.ids")
            if os.path.isfile(moved):
                os.remove(moved)
            run(py + [tools("rekind.py")])
            if os.path.isfile(moved) and os.path.getsize(moved) > 0:
                # the moved entries have no status for their new kind yet: file the records, run the `other` bench
                run([a.bspice, "models", "reshard"])
                run([a.bspice, "models", "validate", "--kind", "all", "--ids", moved, "--force", "--jobs", str(a.jobs)])
                os.remove(moved)
            # entries index.py's zener / capacitor / MOSFET rules moved (rekind_rules.py): one the new kind's bench calls
            # broken goes back to the kind it ran under, with a reverse override
            run(py + [tools("rekind_rules.py"), "--settle"])
            if os.path.isfile(moved) and os.path.getsize(moved) > 0:
                run([a.bspice, "models", "reshard"])
                run([a.bspice, "models", "validate", "--kind", "all", "--ids", moved, "--force", "--jobs", str(a.jobs)])
                os.remove(moved)
        elif step == "check":
            # exit 1 = some entries are not ok, which is what the report is for
            run([a.bspice, "models", "check", "--jobs", str(a.jobs), "--out", report], ok=(0, 1))
        elif step == "global-deps":
            before = open(gd, encoding="utf-8").read() if os.path.isfile(gd) else ""
            run(py + [tools("global_deps.py"), "--check", report])
            if open(gd, encoding="utf-8").read() != before:
                print("  NOTE: global-deps.tsv changed: review the diff, rebuild bspice (cargo build --release -p bs-cli) and run "
                      "`rebuild.py --skip-index --from validate` so the entries that need those parts are re-validated.")
        elif step == "replace":
            run(py + [tools("replace.py"), "--check", report])
        elif step == "bake":
            run(py + [tools("bake.py"), "--check", report])
        elif step == "coverage":
            run(py + [tools("coverage.py")])
        elif step == "retire":
            run(py + [tools("retire.py"), "retire"])
    print("\nrebuild done")


if __name__ == "__main__":
    main()
