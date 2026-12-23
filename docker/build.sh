#!/usr/bin/env bash
# Run from a clean /work tree inside the pinned compiler image.
set -euo pipefail
cd /work
source docker/env.sh
out=${1:-/out/release}
[[ $out = /* && ! -e $out ]] || { echo "provide a new absolute output directory" >&2; exit 2; }
bash docker/guest.sh "$out"
mkdir -p "$out"/{bin,keys,manifests}
mv "$out/SHA256SUMS" "$out/manifests/openvm.sha256"
cargo +"$HOST_TOOLCHAIN" build --locked --release -p doge-utreexo
install -m755 target/release/doge-utreexo "$out/bin/"
for backend in openvm sp1; do
    bash scripts/backend.sh "$backend" build
    install -m755 "backends/$backend/host/target/release/doge-$backend" "$out/bin/"
done
# OpenVM's LLVM-generated local symbol suffixes vary across clean builds.
# Discard the host symbol table and its derived linker ID at export only.
objcopy --strip-all --remove-section .note.gnu.build-id "$out/bin/doge-openvm"
# Derive the trusted VK from exactly the ELF that ships in this release.
DOGE_OPENVM_ELF="$out/guest/openvm.elf" "$out/bin/doge-openvm" export-vk "$out/keys/openvm.vk"
install -m644 backends/sp1/guest/target/elf-compilation/riscv64im-succinct-zkvm-elf/release/doge-sp1-guest "$out/guest/sp1.elf"
{
    cat docker/image.txt
    rustc +"$HOST_TOOLCHAIN" --version
    rustc +"$OPENVM_RUST_TOOLCHAIN" --version
    rustc +succinct --version
    protoc --version
    printf 'SOURCE_DATE_EPOCH=%s\n' "$SOURCE_DATE_EPOCH"
} >"$out/manifests/tools.txt"
sha256sum Cargo.lock backends/*/*/Cargo.lock >"$out/manifests/locks.sha256"
find Cargo.toml Cargo.lock crates fixtures backends docker scripts -name target -prune -o \
  -type f \( -name '*.rs' -o -name '*.ld' -o -name '*.lock' -o -name '*.toml' -o -name '*.bin' -o -name '*.hex' \
  -o -name 'guest.Dockerfile' -o -path 'backends/openvm/guest/README.md' \
  -o -name '*.txt' -o -name '*.sh' -o -name '*.py' \) -print0 \
  | LC_ALL=C sort -z | xargs -0 sha256sum >"$out/manifests/source.sha256"
(
    cd "$out"
    sha256sum bin/* guest/* keys/* manifests/* > SHA256SUMS
    sha256sum --check SHA256SUMS
)
