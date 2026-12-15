#!/usr/bin/env bash
# Two invocations with separate output folders can be compared using diff.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-artifacts/utreexo/release}
if [[ -e $out || $# -gt 1 ]]; then
    echo 'usage: scripts/docker-build.sh [NEW_OUTPUT_DIR]' >&2
    exit 2
fi
grep -Fqx "FROM $(cat docker/image.txt) AS compiler" Dockerfile
docker buildx build --no-cache --platform linux/amd64 --provenance=false \
    --target artifacts --output "type=local,dest=$out" .
(cd "$out" && shasum -a 256 -c SHA256SUMS)
