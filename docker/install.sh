#!/usr/bin/env bash
set -euo pipefail
cd /work
source docker/env.sh
test "$(uname -m)" = x86_64
rustc --version | grep '^rustc 1\.96\.1 '
mkdir -p /downloads /opt/risc0/bin /out
function fetch_archive() {
    local file="/downloads/$1" sha="$2" url="$3"
    if ! echo "$sha  $file" | sha256sum --check --status 2>/dev/null ; then
        curl --fail --silent --show-error --location --retry 5 --retry-all-errors --connect-timeout 25 --max-time 360 -o "$file.part" "$url"
        echo "$sha  $file.part" | sha256sum --check
        mv "$file.part" "$file"
    fi
    echo "$sha  $file" | sha256sum --check
}
fetch_archive sp1.tgz 12c94435d41bfe4e20131bbcce40b35abd32270ad792befc653af4e3fabc192f https://github.com/succinctlabs/rust/releases/download/succinct-1.94.0-64bit/rust-toolchain-x86_64-unknown-linux-gnu.tar.gz
fetch_archive risc0.tgz 100b597d605b706bec94e1d32bfaaf5851df8d75173f986d4b56a3e90916be53 https://github.com/risc0/rust/releases/download/r0.1.97.0/rust-toolchain-x86_64-unknown-linux-gnu.tar.gz
fetch_archive r0vm.tgz 415ca205d4408f5d768b9e4d623f2aac6b869329a6cf965f0c57a88a6dbb5871 https://github.com/risc0/risc0/releases/download/v3.1.0/cargo-risczero-x86_64-unknown-linux-gnu.tgz
fetch_archive protoc.tgz 873cdcc097593432086661aa432b8078f1cd87bfb02847c332e98ae2c119e966 https://static.crates.io/crates/protoc-bin-vendored-linux-x86_64/protoc-bin-vendored-linux-x86_64-3.3.0.crate
mkdir -p /opt/protoc
tar -xzf /downloads/protoc.tgz --strip-components=1 -C /opt/protoc
install -m755 /opt/protoc/bin/protoc /usr/local/bin/protoc
protoc --version
mkdir -p /opt/succinct /root/.risc0/toolchains/v1.97.0-rust-x86_64-unknown-linux-gnu
tar -xzf /downloads/sp1.tgz -C /opt/succinct
tar -xzf /downloads/risc0.tgz -C /root/.risc0/toolchains/v1.97.0-rust-x86_64-unknown-linux-gnu
tar -xzf /downloads/r0vm.tgz -C /opt/risc0/bin
printf '[default_versions]\nrust = "1.97.0"\n' >/root/.risc0/settings.toml
if ! rustup toolchain list | grep -q '^succinct'; then
    rustup toolchain link succinct /opt/succinct
fi
rustup toolchain install nightly-2026-03-17 --profile minimal --component rust-src --no-self-update
rustc +succinct --version
rustc +nightly-2026-03-17 --version
/root/.risc0/toolchains/v1.97.0-rust-x86_64-unknown-linux-gnu/bin/rustc --version
r0vm --version
