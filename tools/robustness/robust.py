#!/usr/bin/env python3
"""Robustness table: the same circuits through BetterSPICE, ngspice and LTspice.

    python tools/robustness/robust.py decks   <sets...>            write the decks (bs-verify example `decks`)
    python tools/robustness/robust.py run     --mode tight|default  run every analysis through the three simulators
    python tools/robustness/robust.py report                       compare and write results JSON + tables
    python tools/robustness/robust.py ltreuse --mode M --old-dir D  reuse stored LTspice runs whose deck is unchanged

See docs/ROBUSTNESS.md for the method. Everything is written under --work (default
D:/BetterSPICE-temp/agents/robust2/work); the results JSON goes to tools/robustness/results.json.

LTspice is never started by this tool unless ROBUST_RUN_LTSPICE=1 is set: by default its column comes from `ltreuse`,
the stored records of an earlier run for every analysis whose deck is byte for byte the same, and every other analysis
gets an LTspice record with fail_class "not_rerun" that the summaries leave out.
"""
import argparse, ctypes, json, os, re, subprocess, sys, time, hashlib
from concurrent.futures import ThreadPoolExecutor
from ctypes import wintypes
from pathlib import Path
import numpy as np

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
LTSPICE = Path(os.environ.get("LTSPICE", os.path.join(os.environ.get("LOCALAPPDATA", ""), "Programs/ADI/LTspice/LTspice.exe")))
WORK = Path(os.environ.get("ROBUST_WORK", "D:/BetterSPICE-temp/agents/robust2/work"))
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", "D:/BetterSPICE-temp/agents/robust2/target"))
PROFILE = os.environ.get("ROBUST_PROFILE", "release")  # the cargo profile folder of bspice.exe and decks.exe (release, quick)
BSPICE = TARGET / PROFILE / "bspice.exe"
DECKS_EXE = TARGET / PROFILE / "examples" / "decks.exe"
RUN_LTSPICE = os.environ.get("ROBUST_RUN_LTSPICE") == "1"
NGDLL = REPO / "vendor" / "ngspice" / "bin" / "ngspice.dll"
TIMEOUT = float(os.environ.get("ROBUST_TIMEOUT", "180"))

# tolerances of crates/bs-verify (docs/VERIFICATION.md)
OP_ABS_V, OP_ABS_I, OP_REL = 1e-6, 1e-9, 1e-6
AC_DB, AC_DEG, AC_FLOOR_REL = 0.01, 0.1, 1e-8

SIMS = ("bs", "ng", "lt", "bn")  # bn = BetterSPICE with the convergence doctor (rescue) off
SIMNAME = {"bs": "BetterSPICE", "ng": "ngspice", "lt": "LTspice", "bn": "BetterSPICE (rescue off)"}


# ---------------------------------------------------------------- running processes

def env():
    e = dict(os.environ)
    e.setdefault("BSPICE_PSPICE", "off")  # PSpice is never started, unless BSPICE_PSPICE names it
    e["BSPICE_PORT"] = "1"
    e["BSPICE_AGENT_TOKEN"] = str(WORK.parent / "tmp" / "agent-token")
    e["BSPICE_NGSPICE"] = str(NGDLL)
    e["TMP"] = e["TEMP"] = str(WORK.parent / "tmp")
    return e


_u32 = ctypes.windll.user32 if os.name == "nt" else None


def visible_windows(pid):
    """Visible top-level windows owned by `pid` (LTspice must show none in batch mode)."""
    if _u32 is None:
        return 0
    n = [0]

    @ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
    def cb(h, _l):
        p = wintypes.DWORD()
        _u32.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and _u32.IsWindowVisible(h):
            n[0] += 1
        return True

    _u32.EnumWindows(cb, 0)
    return n[0]


def run_proc(cmd, cwd, timeout=TIMEOUT, watch_windows=False):
    """Run hidden with a timeout; on timeout kill only this PID (and its own children). Returns
    (returncode|None, stdout, stderr, wall seconds, windows_seen)."""
    si = subprocess.STARTUPINFO()
    si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    si.wShowWindow = 0
    t0 = time.perf_counter()
    p = subprocess.Popen([str(c) for c in cmd], cwd=str(cwd), env=env(), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, startupinfo=si, creationflags=0x08000000)
    seen = 0
    out = err = b""
    try:
        if watch_windows:
            while p.poll() is None and time.perf_counter() - t0 < timeout:
                seen = max(seen, visible_windows(p.pid))
                time.sleep(0.02)
            if p.poll() is None:
                raise subprocess.TimeoutExpired(cmd, timeout)
            out, err = p.communicate(timeout=10)
        else:
            out, err = p.communicate(timeout=timeout)
        rc = p.returncode
    except subprocess.TimeoutExpired:
        exited = p.poll() is not None  # the process ended but a pipe stayed open: not a timeout of the simulator
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(p.pid)], capture_output=True)
        try:
            out, err = p.communicate(timeout=10)
        except Exception:
            pass
        rc = p.returncode if exited else None
    return rc, out.decode("utf-8", "replace"), err.decode("utf-8", "replace"), time.perf_counter() - t0, seen


# ---------------------------------------------------------------- data

class Data:
    """x axis plus signals by lower-case name. tran / dc / op: real arrays. ac: array [2, n] = (dB, degrees)."""

    def __init__(self, kind, x, sigs, x_name=""):
        self.kind, self.x, self.sigs, self.x_name = kind, np.asarray(x, float), sigs, x_name

    def save(self, path):
        np.savez_compressed(path, kind=self.kind, x=self.x, x_name=self.x_name, names=json.dumps(list(self.sigs)),
                            **{f"s{i}": v for i, v in enumerate(self.sigs.values())})

    @staticmethod
    def load(path):
        z = np.load(path, allow_pickle=False)
        names = json.loads(str(z["names"]))
        return Data(str(z["kind"]), z["x"], {n: z[f"s{i}"] for i, n in enumerate(names)}, str(z["x_name"]))


def ac_pair(re_, im):
    c = np.asarray(re_, float) + 1j * np.asarray(im, float)
    return np.vstack([20 * np.log10(np.maximum(np.abs(c), 1e-300)), np.degrees(np.angle(c))])


def read_json(path):
    """A result file of bspice. Small ones with json; a big pretty-printed one (a long transient, gigabytes) line by line
    into float arrays, 8 bytes a number, because json.loads holds every number as a Python object (a 7 GB file took
    more than 13 GB)."""
    path = Path(path)
    if path.stat().st_size < float(os.environ.get("ROBUST_BIG_JSON", "300e6")):
        return json.loads(path.read_text())
    from array import array
    top, series, cur = {}, [], None
    want = ("t", "x", "values", "imag")
    key, buf, skip = None, None, 0
    key_re = re.compile(r'^\s*"([^"]+)":\s*(.*?),?\s*$')
    with open(path, "r", encoding="utf-8") as fh:
        for line in fh:
            s = line.strip()
            if skip and ("CONVERGENCE_AIDS" in s or "convergence doctor" in s.lower()):
                top.setdefault("diags", []).append({"message": s})
            if skip:  # inside a part we do not read: pretty-printed, so a line that opens ends with [ or {, one that closes starts with ] or }
                skip += (s.endswith("[") or s.endswith("{")) - (s.startswith("]") or s.startswith("}"))
                continue
            if buf is not None:
                if s.startswith("]"):
                    arr = np.frombuffer(buf, dtype=np.float64).copy()
                    (cur if key in ("values", "imag") else top)[key] = arr
                    buf = None
                else:
                    v = s.rstrip(",")
                    buf.append(float(v) if v not in ("null", "NaN") else float("nan"))
                continue
            m = key_re.match(s)
            if not m:
                continue
            k, rest = m.group(1), m.group(2)
            if rest == "[]" and k in want:
                (cur if k in ("values", "imag") else top)[k] = np.zeros(0)
                continue
            if rest == "[":
                if k in want:
                    key, buf = k, array("d")
                elif k == "series":
                    pass  # the list of series objects: their keys come next
                else:
                    skip = 1
                continue
            if rest in ("{", ):
                skip = 1
                continue
            if k == "name" and rest.startswith('"'):
                cur = {"name": json.loads(rest)}
                series.append(cur)
            elif k in ("analysis", "x_name", "plot") and rest.startswith('"'):
                top[k] = json.loads(rest)
    top["series"] = series
    return top


def load_bs(kind, j):
    if kind == "op":
        sigs = {}
        names, vals = j["net_names"], j["node_v"]
        for n in range(1, len(names)):
            sigs[f"v({names[n]})".lower()] = np.array([vals[n]])
        for pid, pins in zip(j["part_ids"], j["pin_i"]):
            if len(pins) == 2:
                sigs[f"i({pid})".lower()] = np.array([pins[0]])
            elif len(pins) == 4:
                sigs[f"i({pid}.p1)".lower()] = np.array([pins[0]])
                sigs[f"i({pid}.s1)".lower()] = np.array([pins[2]])
        return Data("op", [0.0], sigs)
    if kind == "ac":
        return Data("ac", j["f"], {s["name"].lower(): np.vstack([s["mag_db"], s["phase_deg"]]) for s in j["series"]})
    return Data(kind, j["t"], {s["name"].lower(): np.asarray(s["values"], float) for s in j["series"]}, j.get("x_name", ""))


def load_ng(kind, j):
    if kind == "op":
        return Data("op", [0.0], {s["name"].lower(): np.asarray(s["values"][:1], float) for s in j["series"]})
    if kind == "ac":
        return Data("ac", j["x"], {s["name"].lower(): ac_pair(s["values"], s.get("imag") or [0.0] * len(s["values"])) for s in j["series"]})
    return Data(kind, j["x"], {s["name"].lower(): np.asarray(s["values"], float) for s in j["series"]}, j.get("x_name", ""))


def read_raw(path):
    """LTspice binary .raw (UTF-16 header). Returns (header dict, variable names, array [nvars, npoints] real or complex)."""
    d = Path(path).read_bytes()
    mk = "Binary:\n".encode("utf-16le")
    i = d.find(mk)
    if i < 0:
        raise ValueError("not a binary LTspice raw file (ASCII raw is not supported)")
    head = d[:i].decode("utf-16le")
    body = d[i + len(mk):]
    hd = {}
    names = []
    inv = False
    for line in head.splitlines():
        if inv:
            p = line.split("\t")
            if len(p) >= 3:
                names.append(p[2])
            continue
        if line.startswith("Variables:"):
            inv = True
            continue
        if ":" in line:
            k, v = line.split(":", 1)
            hd[k.strip()] = v.strip()
    nv, npts = int(hd["No. Variables"]), int(hd["No. Points"])
    flags = hd.get("Flags", "").lower().split()
    if "fastaccess" in flags:
        raise ValueError("fastaccess raw file")
    if "complex" in flags:
        a = np.frombuffer(body[: npts * nv * 16], dtype="<f8").reshape(npts, nv, 2)
        arr = (a[:, :, 0] + 1j * a[:, :, 1]).T
    elif "double" in flags:
        arr = np.frombuffer(body[: npts * nv * 8], dtype="<f8").reshape(npts, nv).T.copy()
    else:
        rec = np.dtype([("x", "<f8"), ("v", "<f4", (nv - 1,))])
        a = np.frombuffer(body[: npts * rec.itemsize], dtype=rec)
        arr = np.vstack([a["x"][None, :], a["v"].T.astype(float)])
    return hd, names, arr


def load_lt(kind, rawpath):
    hd, names, arr = read_raw(rawpath)
    sigs = {}
    if kind == "op":
        for k, nm in enumerate(names):
            sigs[nm.lower()] = np.asarray(arr[k][:1], float)
        return Data("op", [0.0], sigs)
    x = arr[0]
    if kind == "ac":
        x = np.abs(x.real if np.iscomplexobj(x) else x)
        for k in range(1, len(names)):
            c = arr[k]
            sigs[names[k].lower()] = ac_pair(c.real, c.imag)
        return Data("ac", x, sigs)
    x = np.asarray(x.real if np.iscomplexobj(x) else x, float)
    if kind == "tran":
        x = np.abs(x)  # LTspice marks a time point that only changes the step with a negative sign
    for k in range(1, len(names)):
        sigs[names[k].lower()] = np.asarray(arr[k], float)
    return Data(kind, x, sigs, names[0])


# ---------------------------------------------------------------- failure classes

READ_PAT = re.compile(r"unknown subcircuit|unknown device|unknown model|unrecognized|unsupported|syntax|invalid|rejected the netlist|"
                      r"undefined|not found|unable to find|could not find|missing|illegal|can.?t find|no such|cannot|expected|"
                      r"unknown parameter|bad |malformed|no analysis", re.I)
CONV_PAT = re.compile(r"time ?step too small|timestep too small|singular matrix|no convergence|did not converge|failed to converge|"
                      r"convergence|gmin|source stepping|iteration limit|nonconv|NONCONV|too many iterations|matrix is singular|"
                      r"internal timestep|step too small|doAnalyses", re.I)


def classify(msg):
    if CONV_PAT.search(msg):
        return "converge"
    if READ_PAT.search(msg):
        return "read"
    return "other"


def norm_msg(msg):
    m = re.sub(r"[A-Za-z]:[\\/][^\s|]*", "<path>", msg)
    m = re.sub(r"\b\d+(\.\d+)?([eE][-+]?\d+)?[a-zA-Z]*\b", "#", m)
    m = re.sub(r"\s+", " ", m).strip()
    return m[:140]


# ---------------------------------------------------------------- the three runners

def bs_cmd(bsc, a, reltol):
    s = a["spec"]
    k = a["kind"]
    c = [BSPICE, k, bsc]
    if k == "tran":
        c += ["--stop", repr(s["stop"]), "--max-step", repr(s["maxStep"])]
    elif k == "ac":
        c += ["--source", s["source"], "--fstart", repr(s["fstart"]), "--fstop", repr(s["fstop"]), "--ppd", str(s["ppd"])]
    elif k == "dc":
        c += ["--source", s["source"], "--start", repr(s["start"]), "--stop", repr(s["stop"]), "--step", repr(s["step"])]
    if reltol:
        c += ["--reltol", repr(reltol)]
    return c


def json_diags(text):
    """Messages of diag objects printed by bspice (JSON, one object per line or one array)."""
    out = []
    for m in re.finditer(r'"message"\s*:\s*"((?:[^"\\]|\\.)*)"', text):
        out.append(m.group(1).encode().decode("unicode_escape", "ignore") if "\\" in m.group(1) else m.group(1))
    return out


def complete(kind, d, spec):
    """Did the run reach the end of the requested sweep?"""
    if d is None or len(d.x) == 0:
        return False
    if kind == "op":
        return len(d.sigs) > 0
    if kind == "tran":
        return d.x[-1] >= spec["stop"] * (1 - 1e-6)
    if kind == "ac":
        return d.x[-1] >= spec["fstop"] * (1 - 1e-6)
    if kind == "dc":
        st, sp, step = spec["start"], spec["stop"], abs(spec["step"])
        last = st + np.sign(sp - st) * np.floor(abs(sp - st) / step + 1e-9) * step  # last point of the sweep
        lo, hi = min(st, last), max(st, last)
        return bool(np.min(d.x) <= lo + 0.01 * step and np.max(d.x) >= hi - 0.01 * step)
    return True


def run_one(sim, job, outdir):
    """Run one simulator on one analysis. Returns a record (no arrays); arrays go to outdir/<id>.<sim>.npz."""
    a, bsc, mode = job["analysis"], job["bsc"], job["mode"]
    key = job["key"]
    rec = {"sim": sim, "ran": False, "read": True, "fail_class": "", "msg": "", "wall_s": None, "reported_s": None, "points": 0, "windows": 0}
    if sim == "lt" and not RUN_LTSPICE:
        rec.update(fail_class="not_rerun", msg="LTspice is not run by this tool (set ROBUST_RUN_LTSPICE=1), see ltreuse")
        return rec
    npz = outdir / f"{key}.{sim}.npz"
    kind = a["kind"]
    if sim in ("bs", "bn"):
        reltol = job["reltol"] if mode == "tight" else None
        res = outdir / f"{key}.bs.json"
        cmd = bs_cmd(bsc, a, reltol) + (["--rescue", "off"] if sim == "bn" else []) + ["--out", str(res)]
        rc, out, err, wall, _ = run_proc(cmd, REPO)
        rec["wall_s"] = wall
        if rc is None:
            rec.update(fail_class="timeout", msg=f"timeout after {TIMEOUT:.0f} s")
            return rec
        if rc != 0 or not res.exists():
            msgs = json_diags(out) + json_diags(err)
            rec["msg"] = "; ".join(dict.fromkeys(msgs))[:600] or (err.strip() or out.strip())[:300] or f"exit code {rc}"
            rec["fail_class"] = classify(rec["msg"])
            rec["read"] = rec["fail_class"] != "read"
            return rec
        jd = read_json(res)
        rec["rescued"] = any("CONVERGENCE_AIDS" in json.dumps(x) or "convergence doctor" in json.dumps(x).lower() for x in jd.get("diags", []))
        d = load_bs(kind, jd)
        res.unlink()
    else:
        deck = job["deck"]
        cir = outdir / f"{key}.{sim}.cir"
        if sim == "lt" and mode == "tight":
            deck = deck.replace(".end\n", ".options numdgt=15\n.end\n")
        cir.write_text(deck, encoding="utf-8")
        if sim == "ng":
            res = outdir / f"{key}.ng.json"
            rc, out, err, wall, _ = run_proc([BSPICE, "ngspice", cir, "--out", str(res)], REPO)
            rec["wall_s"] = wall
            if rc is None:
                rec.update(fail_class="timeout", msg=f"timeout after {TIMEOUT:.0f} s")
                return rec
            if rc != 0 or not res.exists():
                msgs = json_diags(out) + json_diags(err)
                rec["msg"] = "; ".join(dict.fromkeys(msgs))[:600] or f"exit code {rc}"
                rec["fail_class"] = classify(rec["msg"])
                rec["read"] = rec["fail_class"] != "read"
                return rec
            d = load_ng(kind, read_json(res))
            res.unlink()
        else:
            for f in (cir.with_suffix(".raw"), cir.with_suffix(".op.raw"), cir.with_suffix(".log")):
                f.exists() and f.unlink()
            rc, out, err, wall, seen = run_proc([LTSPICE, "-b", cir], outdir, watch_windows=True)
            rec["wall_s"], rec["windows"] = wall, seen
            log = cir.with_suffix(".log").read_text("utf-8", "replace") if cir.with_suffix(".log").exists() else ""
            m = re.search(r"Total elapsed time:\s*([\d.]+)", log)
            rec["reported_s"] = float(m.group(1)) if m else None
            raw = cir.with_suffix(".op.raw") if (kind == "op" and cir.with_suffix(".op.raw").exists()) else cir.with_suffix(".raw")
            if rc is None:
                rec.update(fail_class="timeout", msg=f"timeout after {TIMEOUT:.0f} s")
                return rec
            warn = sum(1 for l in log.splitlines() if "Ignoring unknown model parameter" in l)
            rec["ignored_params"] = warn
            lines = [l.strip() for l in log.splitlines()
                     if re.search(r"error|unknown|unable|too small|singular|fail|converge|not found|undefined|invalid|illegal|abort", l, re.I)
                     and "Ignoring unknown model parameter" not in l and not l.lstrip().startswith((".", "^", "*"))
                     and not l.startswith(("Circuit:", "Files loaded", "Start Time"))]
            if not raw.exists():
                rec["msg"] = "; ".join(dict.fromkeys(lines))[:600] or "no raw file written"
                rec["fail_class"] = classify(rec["msg"])
                rec["read"] = rec["fail_class"] != "read"
                return rec
            try:
                d = load_lt(kind, raw)
            except Exception as e:
                rec["msg"] = f"raw file unreadable: {e}"
                rec["fail_class"] = "other"
                return rec
            rec["lt_log_lines"] = lines[:6]
            if lines and not complete(kind, d, a["spec"]):
                rec["msg"] = "; ".join(dict.fromkeys(lines))[:600]
    rec["points"] = int(len(d.x))
    rec["ran"] = bool(complete(kind, d, a["spec"]))
    if not rec["ran"] and not rec["msg"]:
        rec["fail_class"] = "converge" if kind in ("tran", "dc") else "other"
        rec["msg"] = f"stopped early at {d.x[-1]:.6g}" if len(d.x) else "no points"
    elif not rec["ran"]:
        rec["fail_class"] = classify(rec["msg"])
    d.save(npz)
    return rec


# ---------------------------------------------------------------- comparison (the rules of bs-verify)

def interp(x, y, xq):
    n = len(x)
    k = np.searchsorted(x, xq, side="right")
    k1 = np.clip(k, 1, n - 1)
    x0, x1 = x[k1 - 1], x[k1]
    with np.errstate(divide="ignore", invalid="ignore"):
        v = y[k1 - 1] + (y[k1] - y[k1 - 1]) * (xq - x0) / (x1 - x0)
    v = np.where(x1 <= x0, y[k1], v)
    v = np.where(xq <= x[0], y[0], v)
    v = np.where(xq >= x[-1], y[-1], v)
    return v


def union_grid(a, b):
    lo, hi = max(a[0], b[0]), min(a[-1], b[-1])
    span = max(abs(hi - lo), 1e-300)
    v = np.sort(np.concatenate([a, b]))
    v = v[(v >= lo - 1e-15 * span) & (v <= hi + 1e-15 * span)]
    if len(v) == 0:
        return v
    keep = np.concatenate([[True], np.diff(v) > 1e-12 * span])
    return v[keep]


def sorted_xy(x, ys):
    idx = np.argsort(x, kind="stable")
    return x[idx], [y[idx] if y.ndim == 1 else y[:, idx] for y in ys]


def compare_signal(kind, name, xo, yo, xr, yr, extra):
    """Returns dict(pass, err, tol, at) for one signal, `o` = the simulator under test, `r` = the reference."""
    unit = "A" if name.startswith("i(") else "V"
    sc = extra.get("scale", 1.0)  # 1 = the verify tolerances; 10 = ten times looser
    floor = (OP_ABS_V if unit == "V" else OP_ABS_I) * sc
    op_rel = OP_REL * sc
    if kind == "op":
        o, r = float(yo[0]), float(yr[0])
        err = abs(o - r)
        rel = err / max(abs(r), 1e-300)
        return {"pass": bool(err <= floor or rel <= op_rel), "err": err, "tol": max(floor, op_rel * abs(r)), "unit": unit, "at": 0.0}
    if kind in ("tran", "dc"):
        xo, (yo,) = sorted_xy(xo, [yo])
        xr, (yr,) = sorted_xy(xr, [yr])
        g = union_grid(xo, xr)
        if len(g) < 2:
            return {"pass": False, "err": float("nan"), "tol": 0.0, "unit": unit, "at": 0.0, "note": "no common range"}
        a, b = interp(xo, yo, g), interp(xr, yr, g)
        e = np.abs(a - b)
        e = np.where(np.isnan(e), np.inf, e)
        i = int(np.argmax(e))
        if kind == "tran":
            rng = float(np.max(b) - np.min(b))
            tol = max(extra["tran_tol"] * sc * rng, max(floor, op_rel * float(np.max(np.abs(b)))))
            return {"pass": bool(e[i] <= tol), "err": float(e[i]), "tol": tol, "unit": unit, "at": float(g[i])}
        tolp = np.maximum(floor, op_rel * np.abs(b))
        ratio = float(np.max(e / tolp))
        return {"pass": ratio <= 1.0, "err": float(e[i]), "tol": float(tolp[i]), "unit": unit, "at": float(g[i])}
    raise ValueError(kind)


def compare_ac(names, o, r, ref_vmax_db, sc=1.0):
    """AC rules for all signals; returns {name: result}."""
    out = {}
    same = len(o.x) == len(r.x) and np.all(np.abs(o.x - r.x) <= 1e-9 * np.abs(r.x))
    floor_abs_db = 20 * np.log10(max(ref_vmax_db * AC_FLOOR_REL, 1e-300))
    for n, rn in names:
        so, sr = o.sigs[n], r.sigs[rn]
        if same:
            f, odb, oph, rdb, rph = o.x, so[0], so[1], sr[0], sr[1]
        else:
            lo, lr = np.log10(o.x), np.log10(r.x)
            g = union_grid(lo, lr)
            f = 10 ** g
            odb, rdb = interp(lo, so[0], g), interp(lr, sr[0], g)
            oph, rph = interp(lo, np.unwrap(np.radians(so[1])) * 180 / np.pi, g), interp(lr, np.unwrap(np.radians(sr[1])) * 180 / np.pi, g)
        floor = max(np.max(rdb) + 20 * np.log10(AC_FLOOR_REL), floor_abs_db)
        above = np.any((rdb < floor) & (odb >= floor + 20))
        m = rdb >= floor
        d = np.abs(odb - rdb)
        dph = np.abs(((oph - rph) + 180) % 360 - 180)
        d = np.where(np.isnan(d), np.inf, d)
        dph = np.where(np.isnan(dph), np.inf, dph)
        md = float(d[m].max()) if m.any() else 0.0
        mp = float(dph[m].max()) if m.any() else 0.0
        ok = md <= AC_DB * sc and mp <= AC_DEG * sc and not above
        out[n] = {"pass": bool(ok), "err": md, "err_phase": mp, "tol": AC_DB * sc, "unit": "dB", "at": 0.0}
    return out


def vmax_db(d):
    """Largest AC magnitude of any node voltage in `d` (linear)."""
    m = 0.0
    for n, s in d.sigs.items():
        if n.startswith("v("):
            m = max(m, float(np.max(10 ** (s[0] / 20))))
    return m


def compare_pair(kind, o, r, names, extra):
    res = {}
    if kind == "ac":
        return compare_ac(names, o, r, vmax_db(r), extra.get("scale", 1.0))
    for n, rn in names:
        res[n] = compare_signal(kind, n, o.x, o.sigs[n], r.x, r.sigs[rn], extra)
    return res


# ---------------------------------------------------------------- commands

def job_key(f, idx, mode):
    base = re.sub(r"[^A-Za-z0-9_.-]+", "_", f)
    return f"{base}__{idx}__{mode}"[-150:]


def cmd_decks(a):
    out = []
    for s in a.sets:
        p = Path(s)
        rc, o, e, w, _ = run_proc([DECKS_EXE] + (["--all"] if a.all else []) + [p], REPO, timeout=1200)
        if rc != 0:
            sys.exit(f"decks failed for {s}: {e[:500]}")
        out += json.loads(o)
    # file names relative to the repo
    for d in out:
        d["file"] = os.path.relpath(d["file"], REPO).replace("\\", "/") if os.path.isabs(d["file"]) else d["file"]
    # a circuit whose sidecar has no ngspice reference (a closed form, a datasheet window or a hand-written netlist, because
    # ngspice has no element for one of its parts) is not comparable here: the exported deck would leave that part out
    for d in out:
        if "error" in d:
            continue
        sc = REPO / (d["file"][:-4] + ".verify.json")
        if sc.exists():
            ref = json.loads(sc.read_text("utf-8")).get("reference")
            if ref in ("expect", "netlist"):
                d["error"] = f"not comparable with ngspice: the sidecar's reference is {ref}"
                continue
        for an in d.get("analyses", []):
            if an["kind"] not in ("op", "tran", "ac", "dc") and not an.get("error"):
                an["error"] = f"{an['kind']} analysis is not in this table"
    (WORK / a.out).write_text(json.dumps(out), encoding="utf-8")
    n = sum(len(d.get("analyses", [])) for d in out)
    print(f"{len(out)} circuits, {n} analyses, {sum(1 for d in out if 'error' in d)} skipped -> {WORK / a.out}")


def load_jobs(a):
    sets = json.loads((WORK / getattr(a, "decks", "decks.json")).read_text("utf-8"))
    jobs = []
    for d in sets:
        if "error" in d:
            continue
        for i, an in enumerate(d["analyses"]):
            if an.get("error"):
                continue
            if a.only and not re.search(a.only, d["file"]):
                continue
            jobs.append({"set": d, "analysis": an, "idx": i, "bsc": str(REPO / d["file"]), "reltol": d["reltol"],
                         "key": job_key(d["file"], i, a.mode), "mode": a.mode,
                         "deck": an["deck_tight" if a.mode == "tight" else "deck_default"]})
    if a.limit:
        jobs = jobs[: a.limit]
    return jobs


def mode_dir(a):
    return WORK / (f"{a.tag}_{a.mode}" if getattr(a, "tag", "") else a.mode)


def cmd_run(a):
    outdir = mode_dir(a)
    outdir.mkdir(parents=True, exist_ok=True)
    jobs = load_jobs(a)
    recs_path = outdir / "records.json"
    done = json.loads(recs_path.read_text("utf-8")) if recs_path.exists() and not a.fresh else {}
    only = a.sims.split(",") if a.sims else None  # run just these simulators and keep the other records
    # resume: an analysis that has a record of every simulator asked for is not run again (--fresh starts over)
    todo = [j for j in jobs if j["key"] not in done or (only and any(done[j["key"]].get(s, {}).get("fail_class") in (None, "not_rerun") for s in only))]
    print(f"{len(jobs)} jobs, {len(todo)} to run, mode {a.mode}, {a.workers} workers")
    t0 = time.time()

    def work(j):
        r = dict(done.get(j["key"], {})) if only else {}
        for s in (only or SIMS):
            try:
                r[s] = run_one(s, j, outdir)
            except Exception as e:  # a bug in this tool must not look like a simulator result
                r[s] = {"sim": s, "ran": False, "read": True, "fail_class": "tool_error", "msg": f"tool error: {e!r}", "wall_s": None}
        for s in SIMS:  # a simulator left out of --sims and never recorded for this analysis: not rerun (ltreuse fills LTspice)
            r.setdefault(s, {"sim": s, "ran": False, "read": True, "fail_class": "not_rerun", "msg": "not rerun", "wall_s": None, "points": 0})
        return j["key"], r

    n = 0
    with ThreadPoolExecutor(a.workers) as ex:
        for key, r in ex.map(work, todo):
            done[key] = r
            n += 1
            if n % 10 == 0:
                recs_path.write_text(json.dumps(done), encoding="utf-8")
                print(f"  {n}/{len(todo)} {time.time() - t0:.0f} s", flush=True)
    recs_path.write_text(json.dumps(done), encoding="utf-8")
    print(f"done in {time.time() - t0:.0f} s")


def fine_deck(deck, kind, spec):
    """The suite deck with tighter numerics, as bs-verify's refinement: op / dc at reltol 1e-10, tran at reltol / 100 and a 20x smaller step."""
    if kind == "tran":
        deck = re.sub(r"reltol=([0-9.e+-]+)", lambda m: f"reltol={float(m.group(1)) / 100:e}", deck, count=1)
        step = spec["maxStep"] / 20

        def fix(line):
            w = line.split()
            if w and w[0].lower() == ".tran":
                w[1] = f"{step:e}"
                if len(w) > 4:
                    w[4] = f"{step:e}"
                return " ".join(w)
            return line
        return chr(10).join(fix(l) for l in deck.splitlines()) + chr(10)
    return re.sub(r"reltol=([0-9.e+-]+)", "reltol=1e-10", deck, count=1)


def cmd_refine(a):
    """ngspice at tight numerics for every op, dc and tran analysis: the reference that says which simulator is closer."""
    outdir = mode_dir(a)
    jobs = [j for j in load_jobs(argparse.Namespace(mode=a.mode, only=a.only, limit=0, decks=a.decks)) if j["analysis"]["kind"] in ("op", "dc", "tran")]
    path = outdir / "records_fine.json"
    done = json.loads(path.read_text("utf-8")) if path.exists() else {}
    recs = json.loads((outdir / "records.json").read_text("utf-8"))
    # a refined transient costs about 20x the tight run: skip those whose tight run took more than --max-wall seconds (or failed)
    jobs = [j for j in jobs if j["analysis"]["kind"] != "tran" or (recs.get(j["key"], {}).get("ng", {}).get("ran") and (recs[j["key"]]["ng"]["wall_s"] or 0) <= a.max_wall)]
    todo = [j for j in jobs if j["key"] not in done]
    print(f"{len(todo)} refined ngspice runs")
    for n, j in enumerate(todo):
        j2 = dict(j, key=j["key"] + "_fine", deck=fine_deck(j["deck"], j["analysis"]["kind"], j["analysis"]["spec"]))
        done[j["key"]] = run_one("ng", j2, outdir)
        if n % 20 == 19:
            path.write_text(json.dumps(done), encoding="utf-8")
    path.write_text(json.dumps(done), encoding="utf-8")
    print("refine done")


def analysis_compare(j, rec, outdir):
    """Compare the three data sets of one analysis. Returns {pair: {signal: result}} and signal counts."""
    kind = j["analysis"]["kind"]
    d = j["set"]
    data = {}
    for s in SIMS:
        if rec[s]["ran"] and (outdir / f"{j['key']}.{s}.npz").exists():  # a reused LTspice run may have no waveforms
            data[s] = Data.load(outdir / f"{j['key']}.{s}.npz")
    # signals: the sidecar's list or every name the engine produced that ngspice also reports
    mp = d["map"]
    want = j["analysis"]["signals"] or sorted(mp)
    if kind == "ac":
        want = [w for w in want if w.startswith("V(")] if j["analysis"]["signals"] else want
    extra = {"tran_tol": d["tran_tol"]}
    # universe: the signals of the sidecar (or every node / current ngspice reports) that BetterSPICE produced;
    # without a BetterSPICE result, those ngspice produced
    universe = [w for w in want if w in mp and (w.lower() in data["bs"].sigs if "bs" in data else mp[w].lower() in data["ng"].sigs)] if ("bs" in data or "ng" in data) else []
    pairs = {"bs_vs_ng": ("bs", "ng"), "lt_vs_ng": ("lt", "ng"), "bs_vs_lt": ("bs", "lt"), "bn_vs_ng": ("bn", "ng"), "bn_vs_lt": ("bn", "lt")}
    fine = outdir / f"{j['key']}_fine.ng.npz"
    if not fine.exists() and j["mode"] == "default":
        tdir = outdir.parent / outdir.name.replace("default", "tight")
        fine = tdir / f"{j['key'].replace('__default', '__tight')}_fine.ng.npz"
    if fine.exists():
        data["ref"] = Data.load(fine)
        pairs.update({"bs_vs_ref": ("bs", "ref"), "ng_vs_ref": ("ng", "ref"), "lt_vs_ref": ("lt", "ref"), "bn_vs_ref": ("bn", "ref")})
    out = {}
    for pn, (so, sr) in pairs.items():
        if so not in data or sr not in data:
            continue
        o, r = data[so], data[sr]
        # BetterSPICE series are named as in the schematic, ngspice and LTspice vectors as in the deck (the map)
        key = lambda sim, w: w.lower() if sim in ("bs", "bn") else mp[w].lower()
        names = [(key(so, w), key(sr, w)) for w in universe if key(so, w) in o.sigs and key(sr, w) in r.sigs]
        missing = [w for w in universe if not (key(so, w) in o.sigs and key(sr, w) in r.sigs)]
        try:
            res = compare_pair(kind, o, r, names, extra) if names else {}
            res10 = compare_pair(kind, o, r, names, dict(extra, scale=10.0)) if names else {}
        except Exception as e:
            out[pn] = {"error": repr(e), "signals": 0}
            continue
        out[pn] = {"signals": len(res), "pass": sum(1 for v in res.values() if v["pass"]), "missing": len(missing),
                   "missing_names": missing[:5], "analysis_pass": bool(res) and all(v["pass"] for v in res.values()),
                   "pass_x10": sum(1 for v in res10.values() if v["pass"]), "analysis_pass_x10": bool(res10) and all(v["pass"] for v in res10.values()),
                   "worst": sorted(((n, v["err"], v["tol"]) for n, v in res.items() if not v["pass"]), key=lambda t: -(t[1] / max(t[2], 1e-300)))[:3]}
    # a reused LTspice run whose waveforms were not kept: its comparisons with ngspice (the same deck, so the same ngspice
    # input) come from the stored run and say so; BetterSPICE against LTspice cannot be computed without the waveforms
    lt = rec.get("lt", {})
    if lt.get("ran") and "lt" not in data and lt.get("reused_compare"):
        for pn in ("lt_vs_ng", "lt_vs_ref"):
            if pn in lt["reused_compare"]:
                out[pn] = dict(lt["reused_compare"][pn], reused=True)
    return out


def cmd_report(a):
    jobsel = argparse.Namespace(mode=a.mode, only=a.only, limit=0, decks=a.decks)
    jobs = load_jobs(jobsel)
    outdir = mode_dir(a)
    recs = json.loads((outdir / "records.json").read_text("utf-8"))
    rows = []
    for j in jobs:
        if j["key"] not in recs:
            continue
        rec = recs[j["key"]]
        for s in SIMS:
            rec.setdefault(s, {"sim": s, "ran": False, "read": True, "fail_class": "not_rerun", "msg": "not rerun", "wall_s": None, "points": 0})
        cmp_ = analysis_compare(j, rec, outdir)
        rows.append({"file": j["set"]["file"], "name": j["set"]["name"], "idx": j["idx"], "kind": j["analysis"]["kind"], "label": j["analysis"]["label"],
                     "vendor": j["set"]["vendor"], "devices": j["set"]["devices"], "mode": a.mode,
                     "runs": {s: {k: v for k, v in rec[s].items()} for s in SIMS}, "compare": cmp_})
    res = {"mode": a.mode, "rows": rows}
    Path(a.out).write_text(json.dumps(res, indent=1), encoding="utf-8")
    print(f"{len(rows)} analyses -> {a.out}")


def cmd_ltreuse(a):
    """Put the stored LTspice record of an earlier run into this run's records for every analysis whose deck (the one this
    mode runs) is byte for byte the deck of that run: same file, same kind, same text. Its waveforms are copied when they
    were kept, else its comparisons with ngspice are kept with it (`reused_compare`). Every other analysis keeps the
    "not_rerun" LTspice record. LTspice itself is not started."""
    old_work = Path(a.old_work)
    old_dir = old_work / a.old_dir
    old_recs = json.loads((old_dir / "records.json").read_text("utf-8"))
    old_decks = json.loads((old_work / a.old_decks).read_text("utf-8"))
    old_rows = {}
    if a.old_results:
        res = json.loads(Path(a.old_results).read_text("utf-8"))
        rows = res["sets"][a.old_set]["rows"] if "sets" in res else res["rows"]
        old_rows = {(r["file"], r["idx"]): r for r in rows}
    field = "deck_tight" if a.mode == "tight" else "deck_default"
    by_file = {}
    for d in old_decks:
        for i, an in enumerate(d.get("analyses", [])):
            if not an.get("error"):
                by_file.setdefault(d["file"], []).append((i, an))
    outdir = mode_dir(a)
    recs_path = outdir / "records.json"
    recs = json.loads(recs_path.read_text("utf-8"))
    jobs = load_jobs(argparse.Namespace(mode=a.mode, only=a.only, limit=0, decks=a.decks))
    n_same = n_npz = n_cmp = 0
    for j in jobs:
        if j["key"] not in recs:
            continue
        r = recs[j["key"]]
        r["lt"] = {"sim": "lt", "ran": False, "read": True, "fail_class": "not_rerun", "wall_s": None, "points": 0,
                   "msg": f"not rerun: the deck is new or differs from the {a.date} run, and LTspice is not run again"}
        match = [i for i, an in by_file.get(j["set"]["file"], []) if an["kind"] == j["analysis"]["kind"] and an[field] == j["deck"]]
        if not match:
            continue
        oi = match[0]
        okey = job_key(j["set"]["file"], oi, a.mode)
        olt = old_recs.get(okey, {}).get("lt")
        if not olt or olt.get("fail_class") == "tool_error":
            continue
        n_same += 1
        lt = dict(olt, reused_from=a.date, reused_key=okey)
        src = old_dir / f"{okey}.lt.npz"
        if src.exists():
            (outdir / f"{j['key']}.lt.npz").write_bytes(src.read_bytes())
            n_npz += 1
        elif olt.get("ran"):
            orow = old_rows.get((j["set"]["file"], oi))
            if orow:
                lt["reused_compare"] = {pn: orow["compare"][pn] for pn in ("lt_vs_ng", "lt_vs_ref") if pn in orow["compare"]}
                n_cmp += 1
        r["lt"] = lt
    recs_path.write_text(json.dumps(recs), encoding="utf-8")
    print(f"{len(jobs)} analyses: {n_same} with the deck of {a.date} (LTspice record reused, {n_npz} with waveforms, "
          f"{n_cmp} with stored comparisons only), {len(jobs) - n_same} not rerun")


SI = {"f": 1e-15, "p": 1e-12, "n": 1e-9, "u": 1e-6, "m": 1e-3, "k": 1e3, "meg": 1e6, "g": 1e9, "t": 1e12}


def si(tok):
    m = re.fullmatch(r"([-+]?[\d.]+(?:e[-+]?\d+)?)([a-z]*)", tok.strip().lower())
    if not m:
        raise ValueError(tok)
    suf = m.group(2)
    mult = 1.0 if not suf else (SI["meg"] if suf.startswith("meg") else SI.get(suf[0], 1.0))
    return float(m.group(1)) * mult


def card_spec(deck):
    """(kind, spec) of the first analysis card of a deck."""
    for l in deck.splitlines():
        w = l.split()
        if not w:
            continue
        c = w[0].lower()
        if c == ".op":
            return "op", {}
        if c == ".tran":
            return "tran", {"stop": si(w[2]), "maxStep": si(w[1])}
        if c == ".ac":
            return "ac", {"fstop": si(w[4]), "fstart": si(w[3]), "ppd": int(w[2])}
        if c == ".dc":
            return "dc", {"start": si(w[2]), "stop": si(w[3]), "step": si(w[4])}
    raise ValueError("no analysis card")


def cmd_vendor(a):
    """Vendor-model fixtures of `bspice verify-vendor`: the deck BetterSPICE builds (model extracted and converted, run on the
    ngspice library) and the direct deck (the untouched vendor file included), each through ngspice and LTspice."""
    src = Path(a.decks)
    outdir = WORK / "vendor"
    outdir.mkdir(parents=True, exist_ok=True)
    rows = []
    for f in sorted(src.glob("*.cir")):
        variant = "ours" if f.name.endswith(".ours.cir") else "direct"
        deck = f.read_text("utf-8", "replace")
        kind, spec = card_spec(deck)
        model = f.name.rsplit(".", 2)[0]
        job = {"analysis": {"kind": kind, "spec": spec}, "bsc": None, "mode": "default", "reltol": None, "key": f"vendor_{model}_{variant}", "deck": deck}
        recs = {}
        for sim in ("ng", "lt"):
            recs[sim] = run_one(sim, job, outdir)
        cmp_ = {}
        if recs["ng"]["ran"] and recs["lt"]["ran"]:
            o = Data.load(outdir / f"{job['key']}.lt.npz")
            r = Data.load(outdir / f"{job['key']}.ng.npz")
            names = [(n, n) for n in o.sigs if n in r.sigs and (n.startswith("v(") or n.startswith("i(v"))]
            res = compare_pair(kind, o, r, names, {"tran_tol": 1e-3}) if names else {}
            cmp_ = {"signals": len(res), "pass": sum(1 for v in res.values() if v["pass"]), "analysis_pass": bool(res) and all(v["pass"] for v in res.values()),
                    "worst": sorted(((n, v["err"], v["tol"]) for n, v in res.items() if not v["pass"]), key=lambda t: -(t[1] / max(t[2], 1e-300)))[:3]}
        rows.append({"model": model, "variant": variant, "kind": kind, "runs": recs, "compare": cmp_})
        print(model, variant, kind, {s: recs[s]["ran"] for s in recs}, cmp_.get("analysis_pass"), flush=True)
    Path(a.out).write_text(json.dumps({"rows": rows}, indent=1), encoding="utf-8")


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("decks")
    p.add_argument("sets", nargs="+")
    p.add_argument("--all", action="store_true", help="every .bsc of a folder, automatic spec where there is no sidecar")
    p.add_argument("--out", default="decks.json", help="file name under the work folder")
    p = sub.add_parser("run")
    p.add_argument("--mode", choices=["tight", "default"], default="tight")
    p.add_argument("--workers", type=int, default=1)
    p.add_argument("--only", default="")
    p.add_argument("--limit", type=int, default=0)
    p.add_argument("--fresh", action="store_true")
    p.add_argument("--sims", default="", help="comma list of simulators to (re)run, keeping the other records")
    p.add_argument("--tag", default="")
    p.add_argument("--decks", default="decks.json")
    p = sub.add_parser("refine")
    p.add_argument("--mode", choices=["tight", "default"], default="tight")
    p.add_argument("--only", default="")
    p.add_argument("--tag", default="")
    p.add_argument("--decks", default="decks.json")
    p.add_argument("--max-wall", type=float, default=1e9)
    p = sub.add_parser("vendor")
    p.add_argument("decks")
    p.add_argument("--out", default=str(WORK / "results_vendor.json"))
    p = sub.add_parser("report")
    p.add_argument("--mode", choices=["tight", "default"], default="tight")
    p.add_argument("--only", default="")
    p.add_argument("--out", default=str(WORK / "results_tight.json"))
    p.add_argument("--tag", default="")
    p.add_argument("--decks", default="decks.json")
    p = sub.add_parser("ltreuse")
    p.add_argument("--mode", choices=["tight", "default"], default="tight")
    p.add_argument("--only", default="")
    p.add_argument("--tag", default="")
    p.add_argument("--decks", default="decks.json")
    p.add_argument("--old-work", required=True, help="work folder of the earlier run")
    p.add_argument("--old-dir", required=True, help="mode folder of the earlier run under --old-work (tight, examples_default ...)")
    p.add_argument("--old-decks", required=True, help="decks file of the earlier run under --old-work")
    p.add_argument("--old-results", default="", help="results.json of the earlier run (stored comparisons where waveforms are gone)")
    p.add_argument("--old-set", default="", help="set key in --old-results (verify:tight ...)")
    p.add_argument("--date", default="2026-11-08")
    a = ap.parse_args()
    WORK.mkdir(parents=True, exist_ok=True)
    {"decks": cmd_decks, "run": cmd_run, "report": cmd_report, "refine": cmd_refine, "vendor": cmd_vendor, "ltreuse": cmd_ltreuse}[a.cmd](a)


if __name__ == "__main__":
    main()
