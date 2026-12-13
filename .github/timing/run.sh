#!/usr/bin/env bash
# Scratch (fork only): per-test wall times for the slowest test binaries, run as the CI shards run them
# (same build as `cargo xtask ci`, 2 test threads, one process per binary, from the package directory).
set -euo pipefail
root=$PWD
out=$root/timing
mkdir -p "$out"
start=$(date +%s)
cargo test --workspace --no-run --locked --lib --bins --tests --message-format=json-render-diagnostics > "$out/build.jsonl"
echo "build took $(( $(date +%s) - start )) s" | tee "$out/build-time.txt"
for target in lightcraft_ui_egui lightcraft_engine; do
  line=$(jq -c 'select(.reason=="compiler-artifact" and .profile.test==true and .target.name=="'"$target"'" and .target.kind[0]=="lib")' "$out/build.jsonl" | head -1)
  exe=$(jq -r .executable <<<"$line")
  dir=$(dirname "$(jq -r .manifest_path <<<"$line")")
  pkg=${target//_/-}
  echo "== $target: $exe"
  t0=$(date +%s)
  (cd "$dir" && CARGO_MANIFEST_DIR=$dir CARGO_PKG_NAME=$pkg RUST_MIN_STACK=16777216 RUST_TEST_THREADS=2 RUSTC_BOOTSTRAP=1 \
     "$exe" -Z unstable-options --report-time) > "$out/$target.txt" 2>&1 || echo "$target: some tests failed (times still recorded)" | tee -a "$out/failures.txt"
  echo "$target took $(( $(date +%s) - t0 )) s" | tee -a "$out/run-time.txt"
  grep -E '^test .* <[0-9.]+s>$' "$out/$target.txt" | sed -E 's/^test (.*) \.\.\. [a-z]+ <([0-9.]+)s>$/\2\t\1/' | sort -rn > "$out/$target.sorted.tsv" || true
  head -40 "$out/$target.sorted.tsv"
done
rm -f "$out/build.jsonl"
