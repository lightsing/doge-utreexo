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

### 5. Stream witnesses from RPC into a prover

Build the CLI and proving host from this checkout and set `DOGE_OPENVM_ELF` as above. For GPU proving, point `--prove` at a CUDA host with the new streaming commands. Replace the example URL with a Dogecoin Core endpoint serving historical raw blocks and JSON-RPC batches. Use HTTPS for remote nodes. HTTP is allowed on loopback. Omit the credential prompts and exports for anonymous endpoints. The CLI removes all three RPC variables from the child environment.

```bash
export DOGE_RPC_URL="https://example.org/"
read -r -p 'RPC user > ' DOGE_RPC_USER
read -r -s -p 'RPC password > ' DOGE_RPC_PASSWORD
echo
export DOGE_RPC_USER DOGE_RPC_PASSWORD
mkdir -p target
doge-utreexo prepare-rpc mainnet target/rpc-input \
  --rpc-batch 32 --rpc-workers 3 \
  --archive-every 1024 --max-witness-mb 30 \
  --prove doge-openvm --archive target/rpc-tree --output target/rpc-bip34
unset DOGE_RPC_USER DOGE_RPC_PASSWORD
```

- Omit `--prove`, `--archive` and `--output` to prepare inputs only. The four numbers shown are defaults. Workers fetch groups via `getblockhash` followed by `getblock(hash, 0)`. Use 1–128 blocks per RPC batch and 1–8 workers. Reduce the batch size for responses exceeding 64 MiB. HTTP 429, 5xx, timeout and network I/O failures get up to three retries.
- The CLI checks the genesis and target hashes, prefetches concurrently and updates the forest in height order. Each completed logical leaf is signaled over a pipe to one persistent prover. Proving can start while the next leaf is being prepared. The last notification follows the final tip check and the `count` file. Budget disk for all witnesses, which are retained.
- After an interruption, if `target/rpc-input/count` exists, run `doge-openvm --archive target/rpc-tree prove mainnet target/rpc-input target/rpc-bip34`. Otherwise repeat the RPC command with a fresh input directory and the same archive. This replays RPC from genesis and reuses verified archive nodes. The final output path must be new.
- To extend, add `--after H --prefix PREFIX_DIR` and reuse an archive covering the prefix. The default in-memory producer still reads earlier blocks to rebuild the forest but only writes witnesses above H. For a two-block smoke test use `pair`, `--archive-every 1` and separate directories.

### 6. Archive the forest and query historical membership proofs

Build the CLI with `history` (requires a C compiler and libclang). Pass `--forest-db DIR` to `prepare`, `prepare-rpc` or a fixture command. Start with a fresh directory. Each block commits the forest changes, current UTXOs and chain head in one MDBX transaction. Omitting the flag keeps the in-memory producer.

```sh
cargo build --locked -p doge-utreexo --features history
target/debug/doge-utreexo demo target/first-db --forest-db target/forest
target/debug/doge-utreexo spend target/rest-db --forest-db target/forest --after 1
target/debug/doge-utreexo forest-proof target/forest 1
target/debug/doge-utreexo forest-proof target/forest 2 \
  a993a2f7dda490d37a9628b2e76dab385e54071ea08dad7050c12425c48067c0
```

`forest-proof DIR H [LEAF_HASH ...]` reads the state after block H. Without leaves it returns the block hash, cumulative leaf count and roots. Supply one or more hex-encoded 32-byte leaf hashes to generate and check a Utreexo membership proof. The JSON includes `targets` and `siblings`. The example proves the only leaf of block 1 at height 2. For independent verification, compare the roots and leaf count with a trusted checkpoint or verified receipt.

To extend a database, set `--after H` to its exact head. The chain parameters and block hash at H must match. RPC checks the genesis, checkpoint and target with `getblockhash` and requests raw blocks starting at H + 1. File input skips earlier records and checks the block at H. The database can advance ahead of witness files and ZK proofs. Joining still requires a prefix proof through H. Each database tracks one append-only chain. Use a new directory for a fork.

### Resume from a compact snapshot

With `--features history`, export the current database head in one read transaction. Keep a verified receipt for that same height. For example, after proving through BIP34, verify the proof with the pinned guest key and use its receipt to restore a new database on another host.

```sh
doge-utreexo snapshot export target/forest target/bip34.snapshot.zst
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" verify mainnet target/bip34
doge-utreexo snapshot verify target/bip34.snapshot.zst target/bip34/final.receipt.json
doge-utreexo snapshot import target/bip34.snapshot.zst target/bip34/final.receipt.json target/restored
doge-utreexo prepare-rpc "$height@$hash" target/next-input \
  --forest-db target/restored --after 1034383
```

Set `height` and `hash` to a later checkpoint and configure RPC as in step 5. To continue the proof, keep the prefix proof and its archive. The snapshot holds the live UTXOs and forest shape. Historical membership queries on the restored database start at the snapshot height.

`snapshot verify` recomputes the forest roots from the coins without creating a database. Import performs the same checks against the supplied receipt and publishes the new directory only on success. Both commands trust the receipt as input. Verify its proof separately or use an independently trusted checkpoint. Export and import require unused destination paths.

The v1 format is a single Zstandard frame. The 104-byte header contains `DOGESNP1`, the genesis hash, BIP34 height, checkpoint height, tip hash, cumulative leaf count, empty-root bitmap and live UTXO count. Hashes use display order. Heights are little-endian u32 values and the three remaining integers are little-endian u64 values. Bit 0 of the bitmap denotes the largest peak. Nonempty trees follow in descending size, preorder and left child first. The topology uses one bit per node (0 branch, 1 leaf), least significant bit first, with zero padding in the final byte. Each live leaf then contributes its Postcard-encoded `Key` and `Coin` in traversal order. All hashes are recomputed on restore.

## Checkpoint selectors

Use the same selector across witness preparation, proving, and verification:

| Selector | Meaning |
| --- | --- |
| `demo` / `pair` / `nested` / `spend` | Heights `1` / `2` / `4` / `168` from the bundled mainnet fixture |
| `mainnet` | Mainnet BIP34 height `1,034,383` (requires a block archive or RPC) |
| `HEIGHT@HASH` | Any mainnet height and display-order 64-hex block hash |
| `GENESIS:BIP34_HEIGHT/HEIGHT@HASH` | Custom chain (genesis hash, BIP34 height, target height and hash) |

## Dynamic batches and binary proof archives

Build the CLI and host from this checkout. OpenVM can reuse the frozen Guest v1 ELF and trusted VK. This example uses the mainnet block file and the `RELEASE`, `DOGE_OPENVM_ELF` and `pin` values from above.

```sh
doge-utreexo prepare target/mainnet.bin mainnet target/tree-input \
  --archive-every 1024 --max-witness-mb 30
doge-openvm --archive target/tree prove mainnet target/tree-input target/bip34
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" \
  --json target/bip34.json verify-archive mainnet target/tree
```

- `--archive-every N` aligns logical leaves to multiples of N from genesis. N must be a positive power of two. One leaf may contain several proving batches. No batch crosses a leaf boundary. Pass `--archive DIR` at proving time to retain the tree. Older inputs without a recorded width must respect 1,024-block boundaries or be prepared again.
- With `--archive-every`, the encoded `.witness` budget defaults to 30,000,000 bytes. Either `--max-witness-mb` or `--max-witness-bytes` also enables dynamic batching on its own. Add `--blocks-per-proof` to cap block count. A single block over budget fails with its height. Without dynamic batching the default remains 128 blocks or 64 KiB of raw block data.
- The byte budget cannot guarantee that a batch fits in guest memory. On OpenVM guest exit code 1 for a multi-block job, the host replays both halves, checks the combined receipt commitment and retries recursively. Single blocks, joins and verification failures are never split.

The archive pins the chain, program and leaf width in `index.json`. Each logical leaf, complete binary subtree and final partial leaf has a `final.proof` and `final.receipt.json`. For example, `0000001024-0000002048` covers blocks 1,025 through 2,048. Witnesses and internal batch proofs are excluded.

Supply your own trusted `height` and `hash`. Every completed leaf boundary and every saved partial tip is queryable. Other heights need a new proof for the last interval. At height 7,168 the verifier reads three proofs covering 4,096, 2,048 and 1,024 blocks in order, checking state continuity and the selected checkpoint. Use `verify-archive` without a prover, or `join-archive` to produce a single proof. A single matching node is reused directly.

```sh
doge-openvm verify-archive "$height@$hash" target/tree
doge-openvm join-archive "$height@$hash" target/tree target/history
doge-openvm verify "$height@$hash" target/history
```

After interruption, rerun with the same archive and a fresh output path. Completed nodes are verified and reused. An unfinished leaf is recomputed. Use only one of `--progress` and `--archive`. For extension, prepare the suffix with the same N and `--after H`, then run `doge-openvm --archive DIR extend TARGET PREFIX INPUT NEW_OUT`. The archive must cover the existing prefix. Earlier partial tips are retained. Conflicting entries fail, so use a separate archive for each fork.

### Prove locally and dispatch work over SSH

Leave the streaming prover in step 5 running. Once it creates `target/rpc-tree/index.json`, start one dispatcher on the same machine. It needs Python 3.10+, OpenSSH, the current OpenVM host and the pinned VK. An empty worker list leaves all proving on the local GPU.

```sh
touch target/workers
python3 scripts/dispatch.py master \
  --inputs target/rpc-input --archive target/rpc-tree \
  --host "$(command -v doge-openvm)" --workers target/workers \
  --vk "$RELEASE/keys/openvm.vk" --pin "$pin"
```

On each worker install Python 3.10+ and place `scripts/dispatch.py`, the CUDA build of `doge-openvm` and the same frozen `openvm.elf` under `/work/`. The dispatcher invokes `python3 /work/dispatch.py worker` over SSH. Configure a dedicated SSH identity for each alias on the master and verify host keys in advance. Use `--ssh-config FILE` to select a separate OpenSSH configuration.

Add one alias per GPU to `target/workers`, one per line. The dispatcher reloads it every three seconds. Removing an alias lets its assigned jobs finish. Each job sends just the witnesses and receipts for one complete, aligned leaf. Workers need neither RPC access nor a forest database. The master reconstructs the receipt locally, verifies the returned proof using the pinned key and installs the pair atomically.

After upgrading the worker scripts, add `--prefetch 1` to the master to transfer one extra leaf while each GPU proves the current one. Allow temporary storage and SSH sessions for two jobs per worker. A worker runs one prover at a time. With prefetch enabled, `transfer` and `prefetch` mark uploads and `dispatch` marks GPU acquisition. The previous job can report `accepted` after the next job starts. Match events by worker and leaf. The default `--prefetch 0` keeps a single job in flight per worker.

The first worker starts halfway through the prepared, unfinished leaves. Each additional worker splits the remaining tail in half. With 64 pending leaves, the first three workers start at offsets 32, 48 and 56. Each advances in order within its range, one leaf at a time. A worker that finishes its range can split the largest remaining backlog. The local GPU always has priority over the first `--lead 4` missing leaves.

Failed jobs can be reassigned after a disconnect or timeout (`--timeout 3600` in seconds). The local prover keeps moving, proves any gaps, handles partial leaves and joins the tree in order. For publishing, use the contiguous prefix with all required parents and run `verify-archive` at that checkpoint. Workers can finish later intervals first.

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
