set -euo pipefail
for mode in develop library; do
  VARIANT="$1" "$RUNNER_TEMP/$1" "$mode" "$RUNNER_TEMP/photos"
done
