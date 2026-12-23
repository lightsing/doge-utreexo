# GitHub Pages (`pages/site`)

Static project landing page for `doge-utreexo`, deployed automatically via [`.github/workflows/pages.yml`](../.github/workflows/pages.yml).

## Local preview

```sh
python3 -m http.server --bind 127.0.0.1 -d pages/site 8080
```

Open `http://127.0.0.1:8080/` in your browser.

## Mainnet proof explorer

The public Guest v1 proofs have been withdrawn. The explorer is pinned to v1
and has no public checkpoints while that archive is empty. When an archive
is available, the page reads the highest published height from
`guest-v1/mainnet/latest.json` in the proof repository.
It derives the paths for the largest aligned intervals covering the prefix.
A fresh Web Worker verifies each proof locally using the embedded OpenVM 2.1
verification key, checks the receipt seal, and enforces continuity from genesis.
The user may also supply a trusted block hash. The archive only supplies the
published height and proof data. Its metadata cannot select the key or trusted
block hashes.

The supported heights are multiples of 1,024 through 1,034,240 and the final
BIP34 tail at 1,034,383, as they become available. A published interval is
always addressed by its exclusive start and inclusive end.

### Reading the printed receipt

The printer feeds one line per verified interval, with the local verification
time in milliseconds. A failed check stops printing and leaves the completed
lines visible. Only a complete, matching prefix earns the stamp. Printer sound
is opt-in and the paper animation follows the reduced-motion preference.

The totals on the slip cover the full prefix from genesis. The Code 39
barcode encodes the requested height as ten digits. The timestamp is the
local verification time in UTC, independent of the block timestamp.

Select a line to inspect that interval below the slip. Its opening balance plus added outputs
(the increase in cumulative leaf positions) minus spends gives the closing
live UTXO count. Pick **Before** or **After** to inspect the forest. Each tree
is schematic and its power of two counts positions, including spent ones.
Select a peak to copy its root hash.

### Rebuild and test

Run from the project root with Rust 1.96.1, Clang with WebAssembly support,
and Node.js 22.12 or newer. The site serves the prebuilt module directly.
This is a separate, verifier-only Cargo workspace. Its local `wasm-vec`
adapter supplies the vector type imported by the OpenVM memory meter because
the native dynamic loader is unavailable on WASI. No prover or guest is built.

```sh
rustup target add wasm32-wasip1
cargo build --locked --release --target wasm32-wasip1 --manifest-path pages/verifier/Cargo.toml
cp pages/verifier/target/wasm32-wasip1/release/doge_web_verifier.wasm pages/site/assets/verify-v1.wasm
PROOF_ARCHIVE=/path/to/saved-v1-archive node --test pages/verifier/test.mjs
```

Set `PROOF_ARCHIVE` to a saved v1 archive containing `mainnet/tree`.
The test suite checks real proofs through height 10,240, incorrect hashes,
tampered inputs, missing files, and every supported prefix decomposition.

The historical archive still uses the [v1 key](verifier/guest-v1.vk) pinned by the signed [guest-v1 tag](https://github.com/lightsing/doge-utreexo/tree/guest-v1).
Its SHA-256 pin is compiled into the Rust verifier. To reproduce the mainnet
hash table independently, use `python3 pages/verifier/checkpoints.py /path/to/Dogecoin/blocks`.
This walks back from the pinned BIP34 hash to mainnet genesis and records
display-order hashes for genesis, each full leaf boundary, and BIP34.
The SHA-256 of `checkpoints.bin` is `ea5566e1ea0bb33ba1176eb3099da5153a0e0c031b685bb31e433caa0adca62b`.
