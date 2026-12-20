#!/usr/bin/env bash
set -euo pipefail
mkdir -p timing
export LIGHTCRAFT_GPU=1 LIGHTCRAFT_GPU_ALLOW_SOFTWARE=1
cargo test --locked -p lightcraft-ui-egui --lib measure_idle_resume_6318 -- --nocapture 2>&1 | tee timing/resume.txt
grep -q 'test result: ok. 1 passed' timing/resume.txt
