#!/usr/bin/env bash
# Run from a clean /work tree inside the pinned compiler image.
set -euo pipefail
cd /work
source docker/env.sh
out=${1:-/out/release}
[[ $out = /* && ! -e $out ]] || { echo "provide a new absolute output directory" >&2; exit 2; }
mkdir -p "$out"/{bin,guest,keys,manifests}
cargo +"$HOST_TOOLCHAIN" build --locked --release
install -m755 target/release/doge-utreexo "$out/bin/"
for backend in openvm risc0 sp1; do
    bash scripts/backend.sh "$backend" build
    install -m755 "backends/$backend/host/target/release/doge-$backend" "$out/bin/"
done
# OpenVM's LLVM-generated local symbol suffixes vary across clean builds.
# Discard the host symbol table and its derived linker ID at export only.
# Keep all guest images byte-for-byte as emitted by the SDKs.
objcopy --strip-all --remove-section .note.gnu.build-id "$out/bin/doge-openvm"
# This SDK builds its guest on first use. Derive the trusted VK from that build.
"$out/bin/doge-openvm" export-vk "$out/keys/openvm.vk"
install -m644 backends/openvm/guest/target/riscv32im-risc0-zkvm-elf/release/doge-openvm-guest "$out/guest/openvm.elf"
install -m644 backends/sp1/guest/target/elf-compilation/riscv64im-succinct-zkvm-elf/release/doge-sp1-guest "$out/guest/sp1.elf"
risc0=backends/risc0/host/target/riscv-guest/doge-risc0/doge-risc0-guest/riscv32im-risc0-zkvm-elf/release/doge-risc0-guest
install -m644 "$risc0" "$out/guest/risc0.elf"
install -m644 "$risc0.bin" "$out/guest/risc0.bin"
install -m755 /opt/risc0/bin/r0vm "$out/bin/"
{
    cat docker/image.txt
    rustc +"$HOST_TOOLCHAIN" --version
    rustc +"$OPENVM_RUST_TOOLCHAIN" --version
    rustc +succinct --version
    /root/.risc0/toolchains/v1.97.0-rust-x86_64-unknown-linux-gnu/bin/rustc --version
    r0vm --version
    protoc --version
    printf 'SOURCE_DATE_EPOCH=%s\n' "$SOURCE_DATE_EPOCH"
} >"$out/manifests/tools.txt"
sha256sum Cargo.lock backends/driver/Cargo.lock backends/*/*/Cargo.lock >"$out/manifests/locks.sha256"
find Cargo.toml Cargo.lock src fixtures examples tests backends docker scripts -name target -prune -o \
  -type f \( -name '*.rs' -o -name '*.lock' -o -name '*.toml' -o -name '*.bin' -o -name '*.hex' \
  -o -name '*.txt' -o -name '*.sh' -o -name '*.py' \) -print0 \
  | LC_ALL=C sort -z | xargs -0 sha256sum >"$out/manifests/source.sha256"
(
    cd "$out"
    sha256sum bin/* guest/* keys/* manifests/* > SHA256SUMS
    sha256sum --check SHA256SUMS
)
