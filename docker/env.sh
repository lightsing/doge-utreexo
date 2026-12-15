# Fixed Linux/amd64 build and runtime environment.
export CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/usr/local/rustup
export PATH="/usr/local/cargo/bin:/opt/risc0/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
export HOME=/root LANG=C.UTF-8 LC_ALL=C.UTF-8 TZ=UTC
export SOURCE_DATE_EPOCH=1767225600 CARGO_INCREMENTAL=0
export HOST_TOOLCHAIN=1.96.1
export CARGO_NET_RETRY=5 CARGO_NET_GIT_FETCH_WITH_CLI=true
export PROTOC=/usr/local/bin/protoc PROTOC_INCLUDE=/opt/protoc/include
export CARGO_HTTP_TIMEOUT=90
export OPENVM_RUST_TOOLCHAIN=nightly-2026-03-17 OPENVM_BUILD_LOCKED=1
export RISC0_PROVER=ipc RISC0_BUILD_LOCKED=1
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-12}
export RAYON_NUM_THREADS=${RAYON_NUM_THREADS:-16}
unset RISC0_DEV_MODE RISC0_SKIP_BUILD SP1_SKIP_PROGRAM_BUILD OPENVM_SKIP_BUILD DOGE_OPENVM_ELF
