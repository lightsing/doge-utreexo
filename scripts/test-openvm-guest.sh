#!/usr/bin/env bash
# Linux x86-64. The second build must need only the source archive and Cargo cache.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
tmp=$(cd "$tmp" && pwd -P)
trap 'rm -rf "$tmp"' EXIT
bash docker/guest.sh "$tmp/first"
(cd "$tmp/first" && sha256sum -c SHA256SUMS)
tar -xzf "$tmp/first/guest/source.tar.gz" -C "$tmp"
cd "$tmp/doge-utreexo-guest"
[[ ! -e backends/openvm/host && ! -e crates/cli && ! -e backends/sp1 ]]

# A broken parent workspace and unrelated build settings must not leak in.
echo 'invalid workspace' > Cargo.toml
mkdir .cargo
echo 'invalid config' > .cargo/config.toml
CARGO_NET_OFFLINE=true RUSTFLAGS=--invalid CARGO_PROFILE_RELEASE_LTO=true \
    bash docker/guest.sh "$tmp/second"
cmp "$tmp/first/guest/openvm.elf" "$tmp/second/guest/openvm.elf"
cmp "$tmp/first/guest/source.tar.gz" "$tmp/second/guest/source.tar.gz"
if LC_ALL=C grep -aEq '/(work|tmp|usr|home|root)/|/git/checkouts/|/registry/src/|\.symtab|\.comment|\.note.gnu.build-id' "$tmp/second/guest/openvm.elf"; then
    echo "unexpected build paths or metadata in guest" >&2
    exit 1
fi
