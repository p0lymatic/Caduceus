#!/usr/bin/env bash
# Instrument the application only, not GTK or registry dependencies.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd -P)
out=${1:-target/coverage-report}
mkdir -p -- "$out"
out=$(cd "$out" && pwd -P)
run=$(mktemp -d "$out/.run.XXXXXX")
trap 'rm -rf -- "$run"' EXIT

# rustup component add llvm-tools-preview. System LLVM is also supported
# when its major version matches rustc (e.g. distro packages).
host=$(rustc -vV | sed -n 's/^host: //p')
llvm_bin="$(rustc --print sysroot)/lib/rustlib/$host/bin"
find_llvm() {
    if [[ -x "$llvm_bin/$1" ]]; then printf '%s\n' "$llvm_bin/$1"; else command -v "$1"; fi
}
cov=${LLVM_COV:-$(find_llvm llvm-cov)} || { echo 'Missing llvm-cov (install llvm-tools-preview)' >&2; exit 1; }
prof=${LLVM_PROFDATA:-$(find_llvm llvm-profdata)} || { echo 'Missing llvm-profdata (install llvm-tools-preview)' >&2; exit 1; }
mkdir -p "$run/home" "$run/hermes" "$run/raw"
# Force a fresh final crate even when another checkout with the same package name
# has reused Cargo's artifact path. Dependency caches still work normally.
cargo rustc --locked --profile test --tests --message-format=json-render-diagnostics -- \
    -C instrument-coverage -C "metadata=caduceus_coverage_${run##*.}" >"$run/build.jsonl"
exe=$(python3 - "$run/build.jsonl" <<'PYTHON'
import json, sys
bins = [r["executable"] for r in map(json.loads, open(sys.argv[1])) if r.get("reason") == "compiler-artifact" and r["target"]["name"] == "caduceus" and r["profile"]["test"] and r.get("executable")]
if len(bins) != 1:
    raise SystemExit(f"Expected one Caduceus test binary; found {len(bins)}")
print(bins[0])
PYTHON
)
# Another worktree sharing CARGO_TARGET_DIR may replace Cargo's linked test
# binary after the lock is released; always measure the binary we actually ran.
cp --reflink=auto -- "$exe" "$run/test-binary"
exe="$run/test-binary"
# A manual build can supply the same runner to a local, isolated compositor.
# Keep it out of the coverage report and the published release assets.
if [[ -n "${CADUCEUS_TEST_RUNNER:-}" ]]; then
    strip --strip-debug -o "$CADUCEUS_TEST_RUNNER" "$exe"
fi
# Each invocation has distinct counters; never merge a previous run.
HOME="$run/home" HERMES_HOME="$run/hermes" XDG_CONFIG_HOME="$run/home/config" \
    XDG_CACHE_HOME="$run/home/cache" XDG_DATA_HOME="$run/home/data" XDG_STATE_HOME="$run/home/state" \
    LLVM_PROFILE_FILE="$run/raw/unit-%m-%p.profraw" "$exe" --test-threads=1
# The GTK scenarios stay out of hosted CI: headless Mutter there lacks a
# usable input device, so GDK aborts before the scenarios run. They remain
# available locally through scripts/test-desktop.sh.
"$prof" merge -sparse "$run/raw/"*.profraw -o "$run/merged.profdata"
filter=$(python3 -c 'import re,sys; print("^"+re.escape(sys.argv[1])+"/src/")' "$root")
args=("$exe" "-instr-profile=$run/merged.profdata" "-include-filename-regex=$filter")
"$cov" report "${args[@]}" | tee "$out/coverage.txt"
"$cov" export "${args[@]}" -summary-only >"$out/summary.json"
"$cov" export "${args[@]}" -format=lcov >"$out/caduceus.lcov"
python3 - "$out/summary.json" <<'PYTHON'
import json, sys
with open(sys.argv[1]) as f:
    totals = json.load(f)["data"][0]["totals"]
if not totals["lines"]["count"]:
    raise SystemExit("No application source was measured; refusing to publish an empty report")
for name in ("lines","functions","regions"):
    m = totals[name]
    print(f'{name}: {m["covered"]} / {m["count"]} ({m["percent"]:.2f}%)')
PYTHON
