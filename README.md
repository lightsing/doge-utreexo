# doge-utreexo

English | [简体中文](README.zh-CN.md)

Prove the [Utreexo](https://eprint.iacr.org/2019/611) accumulator stump obtained by replaying a Dogecoin chain from genesis through a verifier-selected, consensus-accepted block.

Every leaf proof attests one or more complete blocks. A recursive `Join` combines two or more consecutive intervals and verifies every child proof inside the guest. Proofs can be extended incrementally as the chain tip advances.

The same Rust transition circuit runs on **OpenVM 2.1.0** and **SP1 6.10.0**.
RISC Zero support was dropped due to poor proving performance; the previous implementation is preserved on branch [`archive/risc0`](../../tree/archive/risc0).

## What the circuit proves (and assumes)

- **Authenticated block bodies**: verifies 80-byte child header parent links (`prev_blockhash`), block hashes (`SHA256d(header)`), and transaction Merkle roots (rejecting mutated Merkle trees).
- **Network-independent guest**: commits to `Chain { genesis, bip34_height }` in both `Witness` and `Receipt`; cross-chain joins are rejected, and the same frozen guest ELF works on mainnet, testnet, regtest, or custom Dogecoin chains.
- **AuxPoW-stripped witnesses**: `BlockWitness.raw` carries `[80B child header][CompactSize tx_count][legacy transactions]` with no AuxPoW envelope; the host strips AuxPoW before witness generation (`crates/cli/src/lib.rs`).
- **Utreexo membership & bounds**: enforces canonical 63-row Utreexo target bounds, duplicate-target rejection, exact spend/create ordering (excluding `OP_RETURN` and `> 10,000`-byte scripts), and `rustreexo` stump updates (SHA-512/256 internal nodes accelerated with OpenVM's SHA-512 precompile on OpenVM).
- **BIP34 & BIP30 accounting**:
  - For `height >= chain.bip34_height`, enforces minimal positive `CScriptNum` coinbase height prefixes matching `height`.
  - For connected blocks `1 <= height < chain.bip34_height`, records the minimum candidate height strictly above `bip34_height` into `Receipt::bip30_safe_until` (`1,386,474,927` on mainnet; `NO_BIP30_MATCH = 2^31` when none). Joins propagate the minimum without rejecting intervals past it so callers decide whether `after.height < bip30_safe_until` suffices.
- **Caller trust boundary**: this circuit does **not** verify PoW, script execution, monetary policy, or txid non-existence. The verifier supplies its own trusted checkpoint (`Chain` + `(height, tip)`) from a consensus-validated chain.

## Workspace layout

```text
crates/
  core/     # Frozen circuit: state transition, zero-copy borrowed decoding, wire format, Receipt/Program/Request
  driver/   # Host-side chain profiles, checkpoint verification, recursive proving orchestration & resume progress
  cli/      # `doge-utreexo` witness producer (with host AuxPoW stripping) and native examples (`snapshot`, `bip30_scan`)
backends/
  openvm/   # OpenVM 2.1.0 guest & host (default_system_params: MAX_APP_LOG_STACKED_HEIGHT = 24)
  sp1/      # SP1 6.10.0 guest & host
docker/     # Pinned Linux/amd64 reproducible build environment and scripts
fixtures/   # Bundled mainnet genesis..168 archive and activation-boundary hex fixtures
scripts/    # Independent Python reference verifier, Dogecoin Core block exporter, backend & Docker wrappers
```

Each guest and host under `backends/` has its own `Cargo.lock` outside the workspace so OpenVM and SP1 keep independent Plonky3 dependency graphs and the SP1 SHA-256 patch stays scoped to its guest.

## Quick native check

Rust and Python 3 can run the bundled `0..=168` mainnet fixture without installing any zkVM toolchain. Native checks build and validate witnesses/receipts without generating cryptographic proofs.

```sh
cargo test --locked --workspace --all-targets
python3 -m unittest discover -s scripts
cargo run --locked --release -- spend target/spend-input --blocks-per-proof 84
cargo run --locked --release --example snapshot -- fixtures/mainnet-0-168.bin spend
python3 scripts/reference.py
```

The bundled fixture covers mainnet genesis through height 168 (170 cumulative appends, 167 live UTXOs after 3 spends, 4 peaks covering 128, 32, 8, and 2 slots). Both Rust and `scripts/reference.py` reconstruct the same v1 statement digest:

```text
6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3
```

## Reproducible Linux builds

Use a Linux/amd64 Docker builder with Buildx. `Dockerfile` pins the base image by digest (`docker/image.txt`), and `docker/install.sh` verifies pinned `sp1.tgz` (`succinct-1.94.0-64bit`) and `protoc.tgz` (`3.3.0`) archives by SHA-256 alongside Rust `1.96.1` (host) and `nightly-2026-03-17` + `rust-src` (OpenVM guest).

Every build runs under `/work` with `SOURCE_DATE_EPOCH=1767225600` and exports the CLI, both hosts, both guest ELFs, the OpenVM verification key, tool versions, source hashes, and `SHA256SUMS`:

```sh
scripts/docker-build.sh artifacts/build-a
scripts/docker-build.sh artifacts/build-b
diff -u artifacts/build-a/SHA256SUMS artifacts/build-b/SHA256SUMS
(cd artifacts/build-a && shasum -a 256 -c SHA256SUMS)
shasum -a 256 -c artifacts/build-a/manifests/source.sha256
```

On a Linux/amd64 host or container without Docker-in-Docker, start from the exact `docker/image.txt` image, copy the repository inputs into `/work`, and run `bash docker/install.sh` followed by `bash docker/build.sh /out/release`.

## Prove, verify, and extend

Using binaries from a trusted Linux build (export `DOGE_OPENVM_ELF` for OpenVM; the SP1 host embeds its guest):

```sh
export RELEASE="$PWD/artifacts/build-a"
export PATH="$RELEASE/bin:$PATH"
export DOGE_OPENVM_ELF="$RELEASE/guest/openvm.elf"

mkdir -p target
doge-utreexo spend target/batches --blocks-per-proof 84
doge-openvm --progress target/checkpoints prove spend target/batches target/proof
doge-openvm --json target/verified.json verify spend target/proof
python3 scripts/reference.py --check target/verified.json target/proof/final.receipt
```

A verifier only needs `final.proof`, `final.receipt`, the trusted program, and its own checkpoint selector. The sole public value is the 32-byte recursive seal:

- `statement = SHA256(postcard(("dogecoin/utreexo/v1", receipt)))`
- `seal = SHA256(postcard(("dogecoin/recursive-utreexo/v1", program, statement)))`

For fast offline OpenVM verification, pin `keys/openvm.vk` from your independently built release (never take both the key and its pin from an untrusted proof package):

```sh
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' "$RELEASE/SHA256SUMS")
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" check spend target/proof
```

Interrupted proving runs resume by rerunning the same `--progress` command. To extend a completed proof with new blocks using the same backend and program:

```sh
doge-utreexo demo target/first
doge-sp1 prove demo target/first target/prefix
doge-utreexo pair target/second --after 1
doge-sp1 extend pair target/prefix target/second target/two-blocks
doge-sp1 verify pair target/two-blocks
```

## Checkpoint and chain selectors

| Selector | Height and chain |
| --- | --- |
| `demo`, `pair`, `nested`, `spend` | Heights `1`, `2`, `4`, `168` from the bundled mainnet fixture |
| `mainnet` | Mainnet height `1,034,383` inclusive (requires external block archive) |
| `HEIGHT@HASH` | Mainnet height and 32-byte display-order hex tip hash |
| `GENESIS:BIP34_HEIGHT/HEIGHT@HASH` | Custom chain (`genesis`, `bip34_height < 2^31`) and checkpoint |

The witness producer cuts batches after 128 blocks or 65,536 raw block bytes by default; pass `--blocks-per-proof N` to override. Because OpenVM uses a bump allocator in the guest, keep individual leaf batch witnesses comfortably below the guest heap ceiling (e.g., `<= 30 MB` per batch on heavy blocks).

To export a contiguous block archive from a synced, unpruned Dogecoin Core data directory:

```sh
mkdir -p target
python3 scripts/core_blocks.py "$HOME/Library/Application Support/Dogecoin/blocks" > target/mainnet.bin
doge-utreexo prepare target/mainnet.bin mainnet target/mainnet-input
```

Pass `--height H --tip HASH` to `scripts/core_blocks.py` and `H@HASH` to `doge-utreexo` / the prover / verifier for other checkpoints.

## Local backend development

Use `scripts/backend.sh` to build or invoke hosts locally without changing global shell defaults:

```sh
scripts/backend.sh openvm build
scripts/backend.sh openvm export-vk target/openvm.vk
scripts/backend.sh sp1 build
```

- **OpenVM**: OpenVM 2.1.0 SDK (`default_system_params()`, `MAX_APP_LOG_STACKED_HEIGHT = 24`) with `nightly-2026-03-17` + `rust-src`. Compiles the guest on first use when `DOGE_OPENVM_ELF` is unset.
- **SP1**: SP1 6.10.0 SDK with the Succinct `1.94.0-dev` (`+succinct`) toolchain and `protoc`.
