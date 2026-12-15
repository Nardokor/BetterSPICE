#!/usr/bin/env bash
# Coverage-guided fuzzing night run (audit item 2.2): the ten cargo-fuzz targets of fuzz/, one after the other, one job.
#   bash tools/test/fuzz_night.sh               30 minutes per target (5 hours)
#   FUZZ_MINUTES=2 bash tools/test/fuzz_night.sh     a smoke run
#   FUZZ_TARGETS="zip_archive kicad_sch" ...     only these targets
# Runs inside a WSL distro whose disk is NOT on C: (default wp5lin, set FUZZ_DISTRO for another). The cargo target, corpus and
# crash folders live under FUZZ_ROOT (default D:/BetterSPICE-temp/fuzz); the corpus is kept between nights. Needs rustup nightly
# and cargo-fuzz in the distro; both are installed on first use. Exit 0 = no crash, 1 = crash files found (listed), 2 = setup failed.
# Old crashes that are fixed live in FUZZ_ROOT/fixed/<target>/: the crash file itself plus <file>.fixed, one line "<commit> <what>".
# They are not new crashes: crash/<target>/ holds only what this night found. Each night every fixed file is replayed once first
# (libFuzzer -runs=0 over the folder); a fixed file that crashes again is a regression and fails the run (exit 1, "REGRESSION").
# To retire a crash file after its fix: mv crash/<t>/crash-X fixed/<t>/ and write fixed/<t>/crash-X.fixed.
set -u
MIN=${FUZZ_MINUTES:-30}
DISTRO=${FUZZ_DISTRO:-wp5lin}
ROOT=${FUZZ_ROOT:-D:/BetterSPICE-temp/fuzz}
TARGETS=${FUZZ_TARGETS:-"model_parse spice_netlist bsc_native ltspice_asc zip_archive kicad_sch easyeda_pro easyeda_v3 altium_cfb multisim"}
HERE=$(cd "$(dirname "$0")/../.." && pwd); REPO=$(cd "$HERE" && { pwd -W 2>/dev/null || pwd; })
case "$ROOT" in [Dd]:/*) ;; *) echo "FUZZ_ROOT must be on D: (got $ROOT)"; exit 2;; esac
tolx() { printf '/mnt/%s' "$(printf '%s' "$1" | sed -E 's#^([A-Za-z]):#\L\1#')"; }
RW=$(MSYS_NO_PATHCONV=1 tolx "$ROOT"); RR=$(MSYS_NO_PATHCONV=1 tolx "$REPO")
# the distro disk must not be on C:
base=$(MSYS_NO_PATHCONV=1 powershell.exe -NoProfile -Command "Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss | ForEach-Object { \$p = Get-ItemProperty \$_.PSPath; if (\$p.DistributionName -eq '$DISTRO') { \$p.BasePath } }" </dev/null | tr -d '\r')
case "$base" in "") echo "distro $DISTRO not found"; exit 2;; [Cc]:*|*\Users\*) echo "distro $DISTRO lives on C: ($base); refusing"; exit 2;; esac
mkdir -p "$ROOT/corpus" "$ROOT/crash" "$ROOT/target" "$ROOT/fixed"
inner=$(cat <<IN
export PATH=\$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin
export CARGO_TARGET_DIR=$RW/target CARGO_BUILD_JOBS=3
set -u
command -v rustup >/dev/null || { echo "no rustup in $DISTRO"; exit 2; }
rustup toolchain list | grep -q nightly || rustup toolchain install nightly --profile minimal || exit 2
command -v cargo-fuzz >/dev/null || cargo +nightly install cargo-fuzz --locked || exit 2
cd $RR/fuzz || exit 2
bad=0
for t in $TARGETS; do
  mkdir -p $RW/corpus/\$t $RW/crash/\$t
  if ls $RW/fixed/\$t/crash-* >/dev/null 2>&1; then
    echo "== \$t: replaying \$(ls $RW/fixed/\$t/crash-* | wc -l) fixed crash file(s)"
    cargo +nightly fuzz run \$t $RW/fixed/\$t -- -runs=0 -rss_limit_mb=6144 -timeout=30 -artifact_prefix=$RW/crash/\$t/regression- </dev/null || { echo "== \$t: REGRESSION: a fixed crash file crashes again"; bad=1; }
  fi
  echo "== \$t: $MIN min"
  cargo +nightly fuzz run \$t $RW/corpus/\$t seeds/\$t -- -max_total_time=$((MIN * 60)) -max_len=65536 -rss_limit_mb=6144 -timeout=30 -artifact_prefix=$RW/crash/\$t/ -print_final_stats=1 </dev/null
  rc=\$?
  n=\$(ls $RW/crash/\$t | wc -l)
  echo "== \$t: exit \$rc, crash files \$n"
  [ \$n -gt 0 ] && bad=1
done
exit \$bad
IN
)
MSYS_NO_PATHCONV=1 wsl.exe -d "$DISTRO" -e bash -c "$inner" </dev/null
