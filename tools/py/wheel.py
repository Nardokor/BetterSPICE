#!/usr/bin/env python3
"""Assemble, inspect and verify the `betterspice` wheel without maturin.

A wheel is a zip: the extension module, the type stub, `METADATA`, `WHEEL`, `top_level.txt` and `RECORD` (a sha256 and
a size per file). The extension module itself is built by cargo first:

    cargo build -p bs-py --release --features extension-module
    python tools/py/wheel.py build --module target/release/betterspice.dll --out dist
    python tools/py/wheel.py check dist/betterspice-1.3.0-cp39-abi3-win_amd64.whl
    python tools/py/wheel.py info  dist/betterspice-1.3.0-cp39-abi3-win_amd64.whl

The version comes from the root `Cargo.toml` `[workspace.package] version` (one source of truth: the module's
`__version__` is `CARGO_PKG_VERSION`, the same value). The script imports only the standard library, writes nothing
outside `--out`, uses no network, and is deterministic: sorted entries and the fixed 1980-01-01 zip timestamp, so the
same module and stub give the same wheel bytes.

The local target is Windows x64 (`win_amd64`). The same script packs the Linux and macOS wheels with `--platform`
(see `docs/PYTHON_API.md` for the tags and the CI notes).
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import sys
import tomllib
import zipfile
from pathlib import Path
from typing import NoReturn

ROOT = Path(__file__).resolve().parents[2]
PACKAGE = "betterspice"
PY_TAG = "cp39"
ABI_TAG = "abi3"
METADATA_VERSION = "2.1"
LICENSE = "AGPL-3.0-or-later with the Commons Clause License Condition v1.0"
EPOCH = (1980, 1, 1, 0, 0, 0)

# platform tag -> (file name inside the wheel, accepted leading magic bytes of the module)
PLATFORMS = {
    "win_amd64": ("betterspice.pyd", (b"MZ",)),
    "win_arm64": ("betterspice.pyd", (b"MZ",)),
    "linux_x86_64": ("betterspice.abi3.so", (b"\x7fELF",)),
    "linux_aarch64": ("betterspice.abi3.so", (b"\x7fELF",)),
    "manylinux_2_28_x86_64": ("betterspice.abi3.so", (b"\x7fELF",)),
    "manylinux_2_28_aarch64": ("betterspice.abi3.so", (b"\x7fELF",)),
    # 64-bit little-endian Mach-O, and the universal (fat) header
    "macosx_10_12_x86_64": ("betterspice.abi3.so", (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe")),
    "macosx_11_0_arm64": ("betterspice.abi3.so", (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe")),
}


def fail(message: str) -> NoReturn:
    print(f"FAIL: {message}", file=sys.stderr)
    raise SystemExit(1)


def b64_sha256(data: bytes) -> str:
    return base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode("ascii")


def workspace_version(root: Path) -> str:
    manifest = root / "Cargo.toml"
    if not manifest.is_file():
        fail(f"no Cargo.toml in {root}: pass --version")
    with manifest.open("rb") as f:
        data = tomllib.load(f)
    try:
        return str(data["workspace"]["package"]["version"])
    except KeyError:
        fail(f"{manifest} has no [workspace.package] version: pass --version")


def platform_info(platform: str) -> tuple[str, tuple[bytes, ...]]:
    if platform not in PLATFORMS:
        fail(f"unknown --platform {platform!r}: use one of {', '.join(sorted(PLATFORMS))}")
    return PLATFORMS[platform]


def check_module(data: bytes, magics: tuple[bytes, ...], what: str) -> None:
    if not data:
        fail(f"{what} is empty")
    if not any(data.startswith(magic) for magic in magics):
        fail(f"{what} does not start with the expected binary magic for this platform")


def metadata_text(version: str) -> str:
    return (
        f"Metadata-Version: {METADATA_VERSION}\n"
        f"Name: {PACKAGE}\n"
        f"Version: {version}\n"
        "Summary: Python API for the BetterSPICE circuit simulator\n"
        f"License: {LICENSE}\n"
        "Requires-Python: >=3.9\n"
        "Requires-Dist: numpy>=1.21\n"
        "Classifier: Programming Language :: Python :: 3\n"
        "Classifier: Programming Language :: Python :: Implementation :: CPython\n"
        "Classifier: License :: OSI Approved :: GNU Affero General Public License v3\n"
        "Description-Content-Type: text/markdown\n"
        "\n"
        "Python API for BetterSPICE: load or build a .bsc circuit, run op/tran/ac/dc on the native engine, read the\n"
        "results as numpy arrays, measure, export SPICE.\n"
        "\n"
        "The API runs the native engine only. A circuit with a vendor model (a subckt, or a part with a vendor file\n"
        "through lib / modelId) is refused with E_MODEL; run it with bspice or the app's Simulate, which run vendor\n"
        "models in ngspice.\n"
        "\n"
        "The result arrays are read-only: an in-place edit raises ValueError instead of changing the run.\n"
        "\n"
        "Based on BetterSPICE, https://github.com/arwidcool/BetterSPICE\n"
    )


def wheel_metadata_text(platform: str) -> str:
    return (
        "Wheel-Version: 1.0\n"
        "Generator: tools/py/wheel.py (hand-built, no maturin)\n"
        "Root-Is-Purelib: false\n"
        f"Tag: {PY_TAG}-{ABI_TAG}-{platform}\n"
    )


def record_line(path: str, data: bytes) -> str:
    return f"{path},sha256={b64_sha256(data)},{len(data)}"


def write_zip(wheel: Path, files: list[tuple[str, bytes]]) -> None:
    """A deterministic zip: sorted names, the fixed 1980-01-01 timestamp, deflate, 0644 entries."""
    with zipfile.ZipFile(wheel, "w", compression=zipfile.ZIP_DEFLATED) as z:
        for name, data in sorted(files, key=lambda item: item[0]):
            info = zipfile.ZipInfo(name, date_time=EPOCH)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 0
            info.external_attr = 0o644 << 16
            z.writestr(info, data)


def cmd_build(args: argparse.Namespace) -> None:
    root = Path(args.root).resolve() if args.root else ROOT
    version = args.version or workspace_version(root)
    file_name, magics = platform_info(args.platform)
    module = Path(args.module)
    if not module.is_file():
        fail(f"the module {module} does not exist (build it first: cargo build -p bs-py --release --features extension-module)")
    module_bytes = module.read_bytes()
    check_module(module_bytes, magics, str(module))
    stub_path = Path(args.stub) if args.stub else root / "crates" / "bs-py" / "betterspice.pyi"
    if not stub_path.is_file():
        fail(f"the stub {stub_path} does not exist")
    stub_bytes = stub_path.read_bytes()
    try:
        stub_text = stub_bytes.decode("utf-8")
    except UnicodeDecodeError as e:
        fail(f"the stub {stub_path} is not UTF-8: {e}")
    if not stub_text.strip():
        fail(f"the stub {stub_path} is empty")
    if "class Circuit" not in stub_text:
        fail(f"the stub {stub_path} does not declare Circuit")

    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)
    dist_info = f"{PACKAGE}-{version}.dist-info"
    wheel = out_dir / f"{PACKAGE}-{version}-{PY_TAG}-{ABI_TAG}-{args.platform}.whl"
    if wheel.exists() and not args.force:
        fail(f"{wheel} exists; pass --force to replace it")

    files: list[tuple[str, bytes]] = [
        (file_name, module_bytes),
        (f"{PACKAGE}.pyi", stub_bytes),
        (f"{dist_info}/METADATA", metadata_text(version).encode("utf-8")),
        (f"{dist_info}/WHEEL", wheel_metadata_text(args.platform).encode("utf-8")),
        (f"{dist_info}/top_level.txt", f"{PACKAGE}\n".encode("utf-8")),
    ]
    record = "\n".join([record_line(name, data) for name, data in sorted(files)] + [f"{dist_info}/RECORD,,"]) + "\n"
    files.append((f"{dist_info}/RECORD", record.encode("utf-8")))
    write_zip(wheel, files)
    data = wheel.read_bytes()
    print(f"built {wheel} {len(data)} bytes sha256={hashlib.sha256(data).hexdigest()}")


def parse_wheel_name(path: Path) -> tuple[str, str, str, str, str]:
    stem = path.name[:-4] if path.name.endswith(".whl") else path.name
    parts = stem.split("-")
    if len(parts) != 5:
        fail(f"{path.name} is not a wheel name (name-version-py-abi-platform.whl)")
    return parts[0], parts[1], parts[2], parts[3], parts[4]


def read_record(data: bytes, record_name: str) -> dict[str, tuple[str, int]]:
    rows: dict[str, tuple[str, int]] = {}
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as e:
        fail(f"{record_name} is not UTF-8: {e}")
    for line in text.splitlines():
        if not line.strip():
            continue
        fields = line.rsplit(",", 2)
        if len(fields) != 3:
            fail(f"{record_name} line {line!r} is not path,hash,size")
        path, digest, size = fields
        if path == record_name:
            if digest or size:
                fail(f"{record_name} must not carry its own hash and size")
            continue
        if path in rows:
            fail(f"{record_name} lists {path} twice")
        if not digest.startswith("sha256=") or not size.isdigit():
            fail(f"{record_name} line {line!r} is not sha256=<base64>,<size>")
        rows[path] = (digest, int(size))
    return rows


def cmd_check(args: argparse.Namespace) -> None:
    wheel = Path(args.wheel)
    if not wheel.is_file():
        fail(f"{wheel} does not exist")
    name, version, py_tag, abi_tag, platform = parse_wheel_name(wheel)
    if name != PACKAGE:
        fail(f"the wheel name says {name!r}, expected {PACKAGE!r}")
    if (py_tag, abi_tag) != (PY_TAG, ABI_TAG):
        fail(f"the wheel tags are {py_tag}-{abi_tag}, expected {PY_TAG}-{ABI_TAG}")
    if platform not in PLATFORMS:
        fail(f"unknown platform tag {platform!r}")
    file_name, magics = platform_info(platform)
    dist_info = f"{PACKAGE}-{version}.dist-info"
    record_name = f"{dist_info}/RECORD"

    try:
        with zipfile.ZipFile(wheel) as z:
            names = z.namelist()
            if not names:
                fail("the wheel is empty")
            if len(names) != len(set(names)):
                fail("the wheel lists a file twice")
            for entry in names:
                if entry.startswith("/") or "\\" in entry or ".." in entry.split("/"):
                    fail(f"the wheel entry {entry!r} is not a safe relative path")
            if record_name not in names:
                fail(f"the wheel has no {record_name}")
            rows = read_record(z.read(record_name), record_name)
            present = set(names) - {record_name}
            missing = sorted(present - set(rows))
            extra = sorted(set(rows) - present)
            if missing:
                fail(f"RECORD does not list {', '.join(missing)}")
            if extra:
                fail(f"RECORD lists files the wheel does not have: {', '.join(extra)}")
            for path, (digest, size) in sorted(rows.items()):
                data = z.read(path)
                if len(data) != size:
                    fail(f"{path} is {len(data)} bytes, RECORD says {size}")
                if b64_sha256(data) != digest[len("sha256="):]:
                    fail(f"{path} does not match its RECORD hash")
            for required in (file_name, f"{PACKAGE}.pyi", f"{dist_info}/METADATA", f"{dist_info}/WHEEL", f"{dist_info}/top_level.txt"):
                if required not in present:
                    fail(f"the wheel has no {required}")
            check_module(z.read(file_name), magics, file_name)
            stub = z.read(f"{PACKAGE}.pyi")
            if not stub.strip():
                fail(f"{PACKAGE}.pyi is empty")
            meta = z.read(f"{dist_info}/METADATA").decode("utf-8")
            lines = meta.splitlines()
            if f"Metadata-Version: {METADATA_VERSION}" not in lines:
                fail(f"METADATA is not version {METADATA_VERSION}")
            if f"Name: {PACKAGE}" not in lines:
                fail(f"METADATA does not name {PACKAGE}")
            if f"Version: {version}" not in lines:
                fail(f"METADATA does not have Version: {version}")
            if "Requires-Python: >=3.9" not in lines:
                fail("METADATA has no Requires-Python: >=3.9")
            if not any(line.startswith("Requires-Dist: numpy") for line in lines):
                fail("METADATA does not require numpy")
            meta_wheel = z.read(f"{dist_info}/WHEEL").decode("utf-8").splitlines()
            if "Wheel-Version: 1.0" not in meta_wheel:
                fail("WHEEL is not version 1.0")
            if "Root-Is-Purelib: false" not in meta_wheel:
                fail("WHEEL must say Root-Is-Purelib: false")
            if f"Tag: {py_tag}-{abi_tag}-{platform}" not in meta_wheel:
                fail(f"WHEEL does not have the filename's tag {py_tag}-{abi_tag}-{platform}")
            if z.read(f"{dist_info}/top_level.txt").decode("utf-8").strip() != PACKAGE:
                fail(f"top_level.txt is not {PACKAGE}")
    except zipfile.BadZipFile as e:
        fail(f"{wheel} is not a zip: {e}")
    print(f"OK {len(names)} files {wheel.stat().st_size} bytes")


def cmd_info(args: argparse.Namespace) -> None:
    wheel = Path(args.wheel)
    if not wheel.is_file():
        fail(f"{wheel} does not exist")
    name, version, py_tag, abi_tag, platform = parse_wheel_name(wheel)
    data = wheel.read_bytes()
    try:
        with zipfile.ZipFile(wheel) as z:
            names = z.namelist()
    except zipfile.BadZipFile as e:
        fail(f"{wheel} is not a zip: {e}")
    print(f"name: {name}")
    print(f"version: {version}")
    print(f"tag: {py_tag}-{abi_tag}-{platform}")
    print(f"entries: {len(names)}")
    for entry in sorted(names):
        print(f"  {entry}")
    print(f"sha256: {hashlib.sha256(data).hexdigest()}")
    print(f"bytes: {len(data)}")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Assemble, check and inspect the betterspice wheel (no maturin).")
    sub = parser.add_subparsers(dest="command", required=True)

    build = sub.add_parser("build", help="pack a built extension module and the stub into a wheel")
    build.add_argument("--module", required=True, help="the .pyd / .so cargo built (betterspice.dll on Windows)")
    build.add_argument("--out", required=True, help="the folder to write the wheel into")
    build.add_argument("--version", help="the wheel version (default: the root Cargo.toml workspace version)")
    build.add_argument("--platform", default="win_amd64", help="the platform tag (default: win_amd64)")
    build.add_argument("--stub", help="the .pyi file (default: crates/bs-py/betterspice.pyi)")
    build.add_argument("--root", help="the repository root (default: the script's repository)")
    build.add_argument("--force", action="store_true", help="replace an existing wheel")
    build.set_defaults(func=cmd_build)

    check = sub.add_parser("check", help="verify a wheel's RECORD, metadata, tags and module")
    check.add_argument("wheel")
    check.set_defaults(func=cmd_check)

    info = sub.add_parser("info", help="print a wheel's name, version, tag, entries, sha256 and size")
    info.add_argument("wheel")
    info.set_defaults(func=cmd_info)

    args = parser.parse_args(argv)
    args.func(args)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
