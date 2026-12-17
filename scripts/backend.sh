#!/usr/bin/env bash
# Select this project's SDKs without changing any login-shell defaults.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
case "${1:-}" in
  openvm)
    unset OPENVM_SKIP_BUILD
    export OPENVM_BUILD_LOCKED=1
    export OPENVM_RUST_TOOLCHAIN=nightly-2026-03-17
    export PATH="$HOME/.openvm/2.1.0/bin:$PATH"
    ;;
  sp1)
    unset SP1_SKIP_PROGRAM_BUILD
    ;;
  *) echo 'usage: scripts/backend.sh openvm|sp1 build|prove|extend|verify|check ...
       scripts/backend.sh openvm|sp1 --progress DIR prove PROFILE INPUT NEW_DIR
       scripts/backend.sh openvm|sp1 --json FILE verify|check PROFILE DIR
       scripts/backend.sh openvm export-vk NEW_FILE
       scripts/backend.sh openvm --trusted-vk FILE SHA256 verify|check ...' >&2
     exit 2;;
esac
backend=$1
shift
export RAYON_NUM_THREADS=${RAYON_NUM_THREADS:-6}
host="backends/$backend/host"
if [[ "${1:-}" == build ]]; then
    cargo +"${HOST_TOOLCHAIN:-stable}" build --locked --release --manifest-path "$host/Cargo.toml"
    exit
fi
exec "$host/target/release/doge-$backend" "$@"
