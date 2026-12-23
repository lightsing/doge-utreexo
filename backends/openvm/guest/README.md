# Rebuilding the OpenVM guest

Run from the root of the extracted source archive or the matching Git tag.
The archive includes the guest, the shared core used by the guest, the guest
lockfile, licenses and the Linux build recipe. The first build needs network
access to fetch the toolchain and locked dependencies.

```sh
docker buildx build --platform linux/amd64 --no-cache --provenance=false \
  -f docker/guest.Dockerfile --output type=local,dest=out .
(cd out && sha256sum -c SHA256SUMS)
```

In an existing Linux x86-64 container with rustup, Git, a C toolchain and
GNU tar, the equivalent build is

```sh
rustup toolchain install "$(cat backends/openvm/guest/toolchain.txt)" --profile minimal --component rust-src --no-self-update
bash docker/guest.sh "$PWD/out"
```

Compare `out/guest/openvm.elf` with the ELF digest in the signed release tag.
The script also repacks the source inputs into `out/guest/source.tar.gz`.
Each invocation requires a new output directory. Use Linux/amd64 even on
Apple Silicon. A native build for a different host can change code layout.

The guest uses OpenVM 2.1.0. Both the standalone recipe and the SDK use
`rustflags.txt` to omit panic locations, symbols, the linker build ID and
compiler comments. Keep the target, memory layout and build-std options
in sync with `openvm-build` when upgrading the SDK.

## Verification key

Deriving the VK also requires the VM configuration and host SDK. In a full
checkout of the signed tag, with the host toolchain and protoc installed,
run the following with the rebuilt ELF in `out/guest/`.

```sh
HOST_TOOLCHAIN=1.96.1 scripts/backend.sh openvm build
DOGE_OPENVM_ELF="$PWD/out/guest/openvm.elf" scripts/backend.sh openvm export-vk "$PWD/out/openvm.vk"
sha256sum out/openvm.vk
```

Compare this digest with the trusted tag before verification. Only join or
extend proofs with matching executable and VM commitments.
