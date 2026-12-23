#!/usr/bin/env bash
# Build only the OpenVM program. The SDK fallback reads the same rustflags.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -sm) == "Linux x86_64" ]] || { echo "use the linux/amd64 guest Dockerfile" >&2; exit 2; }
out=${1:?provide a new absolute output directory}
[[ $# == 1 && $out = /* && ! -e $out && ! -L $out ]] || { echo "expected a new absolute output directory" >&2; exit 2; }

# The guest is its own Cargo project. Keep host manifests, tests, local Cargo
# configuration and previous target directories outside the build tree.
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'rm -rf "$work"' EXIT
guest=backends/openvm/guest
src="$work/doge-utreexo-guest"
mkdir -p "$src/crates/core/src" "$src/$guest/src" "$src/docker"
cp LICENSE-APACHE LICENSE-MIT "$src/"
cp docker/{guest.sh,guest.Dockerfile} "$src/docker/"
cp crates/core/Cargo.toml "$src/crates/core/"
cp crates/core/src/{lib,node,protocol}.rs "$src/crates/core/src/"
cp "$guest"/{Cargo.toml,Cargo.lock,rustflags.txt,guest.ld,toolchain.txt,README.md} "$src/$guest/"
cp "$guest/src/main.rs" "$src/$guest/src/"

# Archive the actual inputs before Cargo can generate any files.
LC_ALL=C tar --format=ustar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
    --mode='u=rwX,go=rX' -C "$work" -cf - doge-utreexo-guest | gzip -n > "$work/source.tar.gz"
cd "$src/$guest"

# Match openvm-build v2.1.0's cargo_command and encode_rust_flags without
# pulling in the host SDK or running prover setup.
toolchain=$(cat toolchain.txt)
target=riscv32im-risc0-zkvm-elf
flags=()
while IFS= read -r flag; do flags+=("$flag"); done < rustflags.txt
flags+=(-C passes=lower-atomic -C link-arg=-Ttext=0x00200800 -C link-arg=--fatal-warnings
        -C panic=abort --cfg 'getrandom_backend="custom"')
encoded=$(IFS=$'\x1f'; printf '%s' "${flags[*]}")
env -i PATH="$PATH" HOME="$HOME" LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH=1767225600 \
    CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
    CARGO_NET_GIT_FETCH_WITH_CLI=true CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-false}" \
    CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-12}" \
    RUSTC="$(rustup +"$toolchain" which rustc)" CARGO_ENCODED_RUSTFLAGS="$encoded" \
    cargo +"$toolchain" build --locked --release --target "$target" \
    -Z build-std=alloc,core,proc_macro,panic_abort,std -Z build-std-features=compiler-builtins-mem

mkdir -p "$(dirname "$out")"
mkdir "$out" "$out/guest"
install -m644 "target/$target/release/doge-openvm-guest" "$out/guest/openvm.elf"
install -m644 "$work/source.tar.gz" "$out/guest/source.tar.gz"
cd "$out"
sha256sum guest/openvm.elf guest/source.tar.gz > SHA256SUMS
