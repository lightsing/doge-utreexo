# doge-utreexo

[English](README.md) | 简体中文

证明从创世块（genesis）重放 Dogecoin 链至验证者选定的、已通过共识接受的区块后得到的 [Utreexo](https://eprint.iacr.org/2019/611) 累加器 stump。

每个叶子证明（leaf proof）覆盖一个或多个完整区块；递归聚合（`Join`）可将两个或更多连续区间拼接起来，并在 guest 内验证每个子证明；随着链头推进，已有证明可以增量向后扩展（`extend`）。

同一套 Rust 状态转移电路运行在 **OpenVM 2.1.0** 与 **SP1 6.10.0** 上。
RISC Zero 支持因证明性能较差已移除，先前代码保留在分支 [`archive/risc0`](../../tree/archive/risc0)。

## 电路证明的内容（与信任边界）

- **区块体认证**：校验 80 字节子区块头的父哈希链接（`prev_blockhash`）、区块哈希（`SHA256d(header)`）与交易 Merkle 根（拒绝 mutated Merkle tree）。
- **网络无关的 guest**：在 `Witness` 与 `Receipt` 中承诺 `Chain { genesis, bip34_height }`，拒绝跨链 `Join`；同一份冻结的 guest ELF 可直接用于主网、测试网、regtest 或自定义 Dogecoin 网络。
- **剥离 AuxPoW 的 witness**：`BlockWitness.raw` 固定采用 `[80B 子区块头][CompactSize tx_count][legacy 交易...]` 布局，不含 AuxPoW 数据；由 host 侧在生成 witness 前剥离 AuxPoW（见 `crates/cli/src/lib.rs`）。
- **Utreexo 成员证明与边界检查**：强制校验规范的 63-row Utreexo target 边界、拒绝重复 target、严格按顺序执行花费/创建（跳过 `OP_RETURN` 与长度超过 `10,000` 字节的脚本），并通过 `rustreexo` 更新 stump（OpenVM 下使用 SHA-512 precompile 加速 Utreexo 内部节点的 SHA-512/256 计算）。
- **BIP34 与 BIP30 记录**：
  - 当 `height >= chain.bip34_height` 时，强制校验 coinbase `scriptSig` 以最小正 `CScriptNum` 编码的区块高度 `height` 开头。
  - 对 `1 <= height < chain.bip34_height` 范围内的已连接区块，提取严格大于 `bip34_height` 的最小候选高度并记录到 `Receipt::bip30_safe_until`（主网为 `1,386,474,927`；无候选时为 `NO_BIP30_MATCH = 2^31`）。`Join` 取各子区间的最小值但不拒绝跨越该上界的区间，由调用方自行决定 `after.height < bip30_safe_until` 是否满足需求。
- **调用方信任假设**：本电路**不**验证 PoW、脚本执行、货币发行规则或 txid 不存在性；验证者需自行提供来自已共识验证链的可信检查点（`Chain` + `(height, tip)`）。

## Workspace 结构

```text
crates/
  core/     # 冻结电路：状态转移、零拷贝借用反序列化、线格式、Receipt/Program/Request
  driver/   # Host 侧链配置、检查点校验、递归证明调度与断点续跑
  cli/      # `doge-utreexo` witness 生成器（含 AuxPoW 剥离）与原生示例（`snapshot`、`bip30_scan`）
backends/
  openvm/   # OpenVM 2.1.0 guest 与 host（default_system_params：MAX_APP_LOG_STACKED_HEIGHT = 24）
  sp1/      # SP1 6.10.0 guest 与 host
docker/     # 锁定的 Linux/amd64 可重复构建环境与脚本
fixtures/   # 内置主网 0..=168 区块归档与激活边界十六进制样例
scripts/    # 独立 Python 参考验证器、Dogecoin Core 区块导出器、后端与 Docker 封装脚本
```

`backends/` 下每个 guest 和 host 均在 workspace 外维护独立的 `Cargo.lock`，以隔离 OpenVM 与 SP1 各自的 Plonky3 依赖，并将 SP1 的 SHA-256 patch 限定在 SP1 guest 内。

## 快速原生检查

无需安装任何 zkVM 工具链，使用 Rust 与 Python 3 即可运行内置的 `0..=168` 主网样例。原生检查会生成并核对 witness 与 receipt，但不生成密码学证明。

```sh
cargo test --locked --workspace --all-targets
python3 -m unittest discover -s scripts
cargo run --locked --release -- spend target/spend-input --blocks-per-proof 84
cargo run --locked --release --example snapshot -- fixtures/mainnet-0-168.bin spend
python3 scripts/reference.py
```

内置样例覆盖主网创世块至高度 168（累计追加 170 笔输出，经历 3 笔真实花费后剩余 167 个活跃 UTXO，4 个 peak 分别覆盖 128、32、8、2 个槽位）。Rust 与 `scripts/reference.py` 会重建出一致的 v1 statement 摘要：

```text
6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3
```

## 可重复 Linux 构建

需使用支持 Buildx 的 Linux/amd64 Docker 构建器。`Dockerfile` 按 digest 锁定基础镜像（`docker/image.txt`），`docker/install.sh` 按 SHA-256 校验锁定的 `sp1.tgz`（`succinct-1.94.0-64bit`）与 `protoc.tgz`（`3.3.0`）压缩包，并固定使用 Rust `1.96.1`（host）和 `nightly-2026-03-17` + `rust-src`（OpenVM guest）。

每次构建均在 `/work` 目录、固定 `SOURCE_DATE_EPOCH=1767225600` 下执行，导出 CLI、两个后端 host、两个 guest ELF、OpenVM 验证密钥、工具版本、源码哈希与 `SHA256SUMS`：

```sh
scripts/docker-build.sh artifacts/build-a
scripts/docker-build.sh artifacts/build-b
diff -u artifacts/build-a/SHA256SUMS artifacts/build-b/SHA256SUMS
(cd artifacts/build-a && shasum -a 256 -c SHA256SUMS)
shasum -a 256 -c artifacts/build-a/manifests/source.sha256
```

若在不支持 Docker-in-Docker 的 Linux/amd64 主机或容器上运行，可直接使用 `docker/image.txt` 指定的基础镜像，将仓库构建输入放入 `/work` 后依次执行 `bash docker/install.sh` 与 `bash docker/build.sh /out/release`。

## 证明、验证与增量扩展

以下示例使用可信 Linux 构建导出的二进制文件（OpenVM 需通过 `DOGE_OPENVM_ELF` 指定 guest ELF；SP1 host 已内嵌其 guest）：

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

验证者只需要 `final.proof`、`final.receipt`、可信程序标识以及自行选定的检查点。唯一的公开输出（public value）是 32 字节递归 seal：

- `statement = SHA256(postcard(("dogecoin/utreexo/v1", receipt)))`
- `seal = SHA256(postcard(("dogecoin/recursive-utreexo/v1", program, statement)))`

如需更快的离线 OpenVM 验证，可固定使用独立可信构建导出的 `keys/openvm.vk` 与其 SHA-256 指纹（切勿从不可信的证明包中同时获取密钥与指纹）：

```sh
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' "$RELEASE/SHA256SUMS")
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" check spend target/proof
```

证明过程若中断，重新运行相同的 `--progress` 命令即可断点续跑。若要在已有证明基础上追加新区块，需使用同一后端和同一程序：

```sh
doge-utreexo demo target/first
doge-sp1 prove demo target/first target/prefix
doge-utreexo pair target/second --after 1
doge-sp1 extend pair target/prefix target/second target/two-blocks
doge-sp1 verify pair target/two-blocks
```

## 检查点与链选择器

| 选择器 | 高度与链 |
| --- | --- |
| `demo`、`pair`、`nested`、`spend` | 内置主网样例中的高度 `1`、`2`、`4`、`168` |
| `mainnet` | 主网高度 `1,034,383`（含），需提供外部区块归档 |
| `HEIGHT@HASH` | 主网高度与 32 字节展示序（display-order）十六进制块哈希 |
| `GENESIS:BIP34_HEIGHT/HEIGHT@HASH` | 自定义链（`genesis`、`bip34_height < 2^31`）与检查点 |

witness 生成器默认按 128 个区块或 65,536 字节原始区块大小切分 batch，可通过 `--blocks-per-proof N` 覆盖。由于 OpenVM guest 使用 bump allocator，在大块场景下建议将单个 leaf batch 的 witness 体积控制在 guest 堆上限安全范围内（例如 `<= 30 MB`）。

从已完全同步且未裁剪（unpruned）的 Dogecoin Core 数据目录导出连续区块归档：

```sh
mkdir -p target
python3 scripts/core_blocks.py "$HOME/Library/Application Support/Dogecoin/blocks" > target/mainnet.bin
doge-utreexo prepare target/mainnet.bin mainnet target/mainnet-input
```

如需其他检查点，可向 `scripts/core_blocks.py` 传入 `--height H --tip HASH`，并在 `doge-utreexo` / prover / verifier 中使用 `H@HASH`。

## 本地后端开发构建

使用 `scripts/backend.sh` 可在不修改全局 shell 工具链默认设置的前提下构建或运行本地后端：

```sh
scripts/backend.sh openvm build
scripts/backend.sh openvm export-vk target/openvm.vk
scripts/backend.sh sp1 build
```

- **OpenVM**：OpenVM 2.1.0 SDK（`default_system_params()`，`MAX_APP_LOG_STACKED_HEIGHT = 24`）搭配 `nightly-2026-03-17` + `rust-src`；未设置 `DOGE_OPENVM_ELF` 时会在首次运行时自动编译 guest。
- **SP1**：SP1 6.10.0 SDK 搭配 Succinct `1.94.0-dev`（`+succinct`）工具链与 `protoc`。
