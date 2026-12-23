#!/usr/bin/env bash
# Two invocations with separate output folders can be compared using diff.
set -euo pipefail
cd "$(dirname "$0")/.."
dockerfile=Dockerfile
default=artifacts/utreexo/release
if [[ ${1:-} == --guest ]]; then
    shift
    dockerfile=docker/guest.Dockerfile
    default=artifacts/utreexo/openvm-guest
fi
out=${1:-$default}
if [[ -e $out || -L $out || $out == -* || $# -gt 1 ]]; then
    echo 'usage: scripts/docker-build.sh [--guest] [NEW_OUTPUT_DIR]' >&2
    exit 2
fi
grep -Fqx "FROM $(cat docker/image.txt) AS compiler" "$dockerfile"
docker buildx build --no-cache --platform linux/amd64 --provenance=false \
    --file "$dockerfile" --target artifacts --output "type=local,dest=$out" .
(cd "$out" && shasum -a 256 -c SHA256SUMS)
