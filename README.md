# doge-utreexo

English | [简体中文](README.zh-CN.md)

Use zero-knowledge proofs to skip Dogecoin's historical sync: **given a block hash you trust, verify the exact UTXO set at that height in milliseconds** instead of downloading and replaying millions of blocks from genesis.

## Why this exists

Normally, knowing the current Dogecoin UTXO set requires downloading every block from genesis and replaying the full chain.

`doge-utreexo` moves that replay into a zkVM:
1. A prover replays the chain from genesis, maintains a compact [Utreexo](https://eprint.iacr.org/2019/611) accumulator of live UTXOs, and produces a small proof (a few hundred KB).
2. A verifier only needs the proof and its own trusted checkpoint (`height` + block hash) to verify the resulting UTXO root on a regular CPU.
3. As the chain grows, you do not re-prove from genesis — prove only the new blocks and join them with the previous proof (`extend`).

Supported backends: **OpenVM 2.1.0** and **SP1 6.10.0** (RISC Zero was removed due to poor proving speed; prior code is archived on [`archive/risc0`](../../tree/archive/risc0)).

## How it works

```text
Dogecoin block archive
      │
      ▼  doge-utreexo (strip AuxPoW, split batches, build witnesses)
[batch 0]  [batch 1]  ...  [batch N]
      │          │               │
      ▼          ▼               ▼   prove each batch in zkVM (OpenVM / SP1)
 [proof 0]  [proof 1] ...   [proof N]
      └──────────┴───────┬───────┘
                         ▼   recursive join (N-way Join)
              final.proof + final.receipt.json
```

- **Network-independent**: the same frozen guest binary works on mainnet, testnet, regtest, or any custom Dogecoin chain (chain parameters are committed in the receipt; cross-chain joins are rejected).
- **AuxPoW-free witnesses**: merged-mining (AuxPoW) envelopes do not affect block hashes or transaction Merkle roots, so the host strips them before building witnesses to save both witness size and guest cycles.

## Quick start (no zkVM needed)

The repo bundles a real mainnet fixture covering blocks `0..=168`. With just Rust and Python 3, you can run the full native check (witness generation + UTXO root verification, without generating a ZK proof):

```sh
# 1. Run Rust and Python tests
cargo test --locked --workspace --all-targets
python3 -m unittest discover -s scripts

# 2. Build witnesses for blocks 1..=168 (84 blocks per batch)
cargo run --locked --release -- spend target/spend-input --blocks-per-proof 84

# 3. Cross-check the result with both Rust and the independent Python reference
cargo run --locked --release --example snapshot -- fixtures/mainnet-0-168.bin spend
python3 scripts/reference.py
```

Both Rust and `scripts/reference.py` reconstruct the same statement hash for blocks `0..=168` (170 cumulative appends, 3 spends, 167 live UTXOs):

```text
6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3
```

## Generating and verifying ZK proofs

### 1. Reproducible build (Linux / Docker)

To reproduce the OpenVM guest alone, run the following with Linux/amd64 Docker Buildx.

```sh
scripts/docker-build.sh --guest artifacts/openvm
```

This exports `guest/openvm.elf`, `guest/source.tar.gz` and `SHA256SUMS` without compiling a host.
See the [guest build instructions](backends/openvm/guest/README.md) to rebuild from the source archive or derive the VK.
Existing Guest v1 proofs require the v1 identity. Keep the original key when verifying that archive.

For the full release including the hosts and verification key, run

```sh
scripts/docker-build.sh artifacts/release
```

Outputs under `artifacts/release/`:
- `bin/`: `doge-utreexo`, `doge-openvm`, `doge-sp1`
- `guest/`: `openvm.elf`, `source.tar.gz` (OpenVM), `sp1.elf`
- `keys/openvm.vk`: OpenVM offline verification key
- `SHA256SUMS`: digests for every output (two clean builds into separate folders should produce identical `SHA256SUMS`)

> Without Docker-in-Docker, start from the exact base image in `docker/image.txt`, place the repository files under `/work`, and run `bash docker/install.sh` followed by `bash docker/build.sh /out/release`.

### 2. End-to-end prove and verify (OpenVM example)

```sh
export RELEASE="$PWD/artifacts/release"
export PATH="$RELEASE/bin:$PATH"
export DOGE_OPENVM_ELF="$RELEASE/guest/openvm.elf"

# 1. Prepare witnesses (blocks 1..=168, 84 blocks per batch)
doge-utreexo spend target/batches --blocks-per-proof 84

# 2. Prove (--progress lets you resume if interrupted)
doge-openvm --progress target/checkpoints prove spend target/batches target/proof

# 3. Verify the proof and cross-check the receipt with Python
doge-openvm --json target/verified.json verify spend target/proof
python3 scripts/reference.py --check target/verified.json target/proof/final.receipt.json
```

For fast offline OpenVM verification, pin `openvm.vk` from your own trusted build (never take both the key and its pin from an untrusted proof package):

```sh
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' "$RELEASE/SHA256SUMS")
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" check spend target/proof
```

### 3. Extend an existing proof (`extend`)

```sh
# Prove block 1
doge-utreexo demo target/first
doge-sp1 prove demo target/first target/prefix

# Prepare only block 2, then join it onto the existing proof
doge-utreexo pair target/second --after 1
doge-sp1 extend pair target/prefix target/second target/two-blocks
doge-sp1 verify pair target/two-blocks
```

### 4. Export blocks from your own Dogecoin Core node

From a synced, unpruned Dogecoin Core `blocks` directory:

```sh
mkdir -p target
python3 scripts/core_blocks.py "$HOME/Library/Application Support/Dogecoin/blocks" > target/mainnet.bin
doge-utreexo prepare target/mainnet.bin mainnet target/mainnet-input
```

For any other checkpoint, pass `--height H --tip HASH` to `scripts/core_blocks.py` and use `H@HASH` in the CLI, prover, and verifier.

## Checkpoint selectors

Use the same selector across witness preparation, proving, and verification:

| Selector | Meaning |
| --- | --- |
| `demo` / `pair` / `nested` / `spend` | Heights `1` / `2` / `4` / `168` from the bundled mainnet fixture |
| `mainnet` | Mainnet BIP34 height `1,034,383` (requires external block archive) |
| `HEIGHT@HASH` | Any mainnet height and display-order 64-hex block hash |
| `GENESIS:BIP34_HEIGHT/HEIGHT@HASH` | Custom chain (genesis hash, BIP34 height, target height and hash) |

By default, batches cut after 128 blocks or 64 KB of raw block data (`--blocks-per-proof N` overrides this). On heavy blocks with OpenVM, keep each leaf batch witness below ~30 MB to stay safely under the guest bump allocator limit.

## Project layout

| Path | Role |
| --- | --- |
| `crates/core` | Frozen transition circuit (block parsing, Utreexo updates, receipt & recursive seal) |
| `crates/driver` | Host orchestration (chain profiles, checkpoint checks, recursive tree & resume) |
| `crates/cli` | `doge-utreexo` witness producer (with AuxPoW stripping) and native examples |
| `backends/openvm` | OpenVM 2.1.0 guest & host (`default_system_params`: `MAX_APP_LOG_STACKED_HEIGHT = 24`) |
| `backends/sp1` | SP1 6.10.0 guest & host |
| `docker` / `scripts` / `fixtures` | Reproducible build scripts, Python reference verifier, bundled test fixtures |

> Each guest and host under `backends/` keeps its own `Cargo.lock` so OpenVM and SP1 maintain separate Plonky3 dependency graphs. For local development, use `scripts/backend.sh openvm|sp1 build`.

## Trust boundary: what is and isn't proved

**Proved inside the zkVM:**
- Every block links to its parent hash and ends at your chosen tip hash;
- The transaction list matches each block header's Merkle root;
- Every spent input exists in the Utreexo forest, and all deletes/adds (skipping unspendable `OP_RETURN` and oversize scripts) update the forest in exact transaction order;
- From `bip34_height` onward, coinbase height prefixes are valid; for pre-activation blocks, the earliest conflicting candidate height is recorded in `Receipt::bip30_safe_until` (`1,386,474,927` on mainnet), leaving the caller to decide whether `after.height < bip30_safe_until` suffices.

**Intentionally left to the caller:**
- **No PoW or consensus validation**: the verifier supplies a consensus-accepted tip hash;
- **No script execution or issuance checks**: assumed valid because the chosen block is on the consensus chain;
- **No historical txid non-existence proofs**: handled via BIP34 plus the recorded `bip30_safe_until` bound.

## License

You may use doge-utreexo under either the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in doge-utreexo, as defined in the Apache License, Version 2.0, is dual-licensed as above, without additional terms or conditions.
