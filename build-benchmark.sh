set -euo pipefail
cp benchmark.rs crates/ui-egui/examples/lc6319_bench.rs
cargo +stable build --release --locked -p lightcraft-ui-egui --example lc6319_bench
cp target/release/examples/lc6319_bench "$RUNNER_TEMP/$1"
if [[ "$1" == before ]]; then
  "$RUNNER_TEMP/before" generate "$RUNNER_TEMP/photos"
fi
