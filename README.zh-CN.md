# doge-utreexo

[English](README.md) | 简体中文

用零知识证明（ZK）压缩 Dogecoin 的历史同步过程：**只要你信任某个区块哈希，就能在几十毫秒内验证到该高度为止的完整 UTXO 集合**，不用从创世块下载、重放几百万个区块。

## 它解决什么问题？

传统全节点要知道“现在链上有哪些未花费输出（UTXO）”，必须从第 0 块开始下载并逐块重放整条链。

`doge-utreexo` 把这件事搬进了 zkVM：
1. Prover 负责从创世块一路重放区块，维护一份压缩后的 UTXO 承诺（[Utreexo](https://eprint.iacr.org/2019/611) 森林根），并生成一份几百 KB 的 ZK 证明。
2. Verifier 只需要这份证明和自己认可的区块高度/哈希，就能在普通 CPU 上直接确认该高度对应的 UTXO 根是真实重放出来的。
3. 以后链继续长高时，不需要从头再证——只证明新增区块，再和旧证明拼成一个新证明即可（`extend`）。

目前支持 **OpenVM 2.1.0** 和 **SP1 6.10.0** 两个后端（RISC Zero 因性能较差已移除，旧代码保留在 [`archive/risc0`](../../tree/archive/risc0) 分支）。

## 工作流程

```text
Dogecoin 区块归档
      │
      ▼  doge-utreexo（剥离 AuxPoW、切分 batch、生成 witness）
[batch 0]  [batch 1]  ...  [batch N]
      │          │               │
      ▼          ▼               ▼   zkVM 分别证明每一批（OpenVM / SP1）
 [proof 0]  [proof 1] ...   [proof N]
      └──────────┴───────┬───────┘
                         ▼   递归合并（N-way Join）
              final.proof + final.receipt.json
```

- **多链通用**：同一套冻结的 guest 程序支持主网、测试网、regtest 或任意自定义 Dogecoin 链（参数由调用方传入并写入收据，不允许跨链拼接）。
- **剥离 AuxPoW**：合并挖矿（AuxPoW）数据不影响区块哈希和交易 Merkle 根，host 侧会在生成 witness 前把 AuxPoW 剥掉，省体积也省 guest 算力。

## 快速上手（无需安装 zkVM）

仓库自带了一段主网 `0..=168` 高度的真实区块样例，只要装了 Rust 和 Python 3 就能跑通全套本地校验（生成 witness、核对 UTXO 根，不跑 ZK 证明）：

```sh
# 1. 跑 Rust 和 Python 测试
cargo test --locked --workspace --all-targets
python3 -m unittest discover -s scripts

# 2. 用内置样例生成 witness（每 84 块一个 batch）
cargo run --locked --release -- spend target/spend-input --blocks-per-proof 84

# 3. 分别用 Rust 和独立 Python 实现核对结果（两者会算出完全一样的 statement 哈希）
cargo run --locked --release --example snapshot -- fixtures/mainnet-0-168.bin spend
python3 scripts/reference.py
```

主网 0..=168 样例（共追加 170 笔输出、花掉 3 笔、剩余 167 个活跃 UTXO）对应的 statement 摘要为：

```text
6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3
```

## 生成与验证 ZK 证明

### 1. 可重复构建（Linux / Docker）

只构建 OpenVM guest 时，使用 Linux/amd64 Docker Buildx 运行以下命令。

```sh
scripts/docker-build.sh --guest artifacts/openvm
```

这条命令只生成 `guest/openvm.elf`、`guest/source.tar.gz` 和 `SHA256SUMS`，无需编译 Host。
从源码包复现 ELF 或从完整仓库导出 VK 的步骤见 [guest 构建说明](backends/openvm/guest/README.md)。
历史 Guest v1 证明仍需使用 v1 的程序标识和原验证密钥。

需要 Host 和验证密钥时，运行完整构建。

```sh
scripts/docker-build.sh artifacts/release
```

产物在 `artifacts/release/` 下，包含：
- `bin/`：`doge-utreexo`、`doge-openvm`、`doge-sp1`
- `guest/`：`openvm.elf`、`source.tar.gz`（OpenVM）、`sp1.elf`
- `keys/openvm.vk`：OpenVM 离线验证密钥
- `SHA256SUMS`：所有产物的校验和（运行两次构建输出到不同目录，两份 `SHA256SUMS` 应完全一致）

> 如果你所在机器不支持 Docker-in-Docker，可以直接使用 `docker/image.txt` 里的基础镜像，把代码放到 `/work` 下后依次运行 `bash docker/install.sh` 和 `bash docker/build.sh /out/release`。

### 2. 跑通一个完整证明与验证（以 OpenVM 为例）

```sh
export RELEASE="$PWD/artifacts/release"
export PATH="$RELEASE/bin:$PATH"
export DOGE_OPENVM_ELF="$RELEASE/guest/openvm.elf"

# 1. 准备 witness（把 1..=168 切成每批 84 块）
doge-utreexo spend target/batches --blocks-per-proof 84

# 2. 生成证明（带 --progress 支持中断后续跑）
doge-openvm --progress target/checkpoints prove spend target/batches target/proof

# 3. 验证证明，并用独立 Python 脚本交叉核对 receipt
doge-openvm --json target/verified.json verify spend target/proof
python3 scripts/reference.py --check target/verified.json target/proof/final.receipt.json
```

如果你有独立可信构建导出的 `openvm.vk`，可以固定密钥指纹做更快的离线验证（切勿把不可信证明包里的密钥和指纹一起拿来用）：

```sh
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' "$RELEASE/SHA256SUMS")
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" check spend target/proof
```

### 3. 在已有证明基础上继续往后扩展（`extend`）

```sh
# 先证明第 1 块
doge-utreexo demo target/first
doge-sp1 prove demo target/first target/prefix

# 只准备第 2 块的 witness，与旧证明拼成 1..=2 的新证明
doge-utreexo pair target/second --after 1
doge-sp1 extend pair target/prefix target/second target/two-blocks
doge-sp1 verify pair target/two-blocks
```

### 4. 使用你自己的 Dogecoin Core 节点数据

从已完全同步且未裁剪（unpruned）的 Dogecoin Core `blocks` 目录导出连续区块文件：

```sh
mkdir -p target
python3 scripts/core_blocks.py "$HOME/Library/Application Support/Dogecoin/blocks" > target/mainnet.bin
doge-utreexo prepare target/mainnet.bin mainnet target/mainnet-input
```

如需其他高度，给 `scripts/core_blocks.py` 传 `--height H --tip HASH`，后续命令用 `H@HASH` 即可。

## 常用检查点参数

所有命令（准备、证明、验证）必须使用同一个检查点选择器：

| 参数 | 含义 |
| --- | --- |
| `demo` / `pair` / `nested` / `spend` | 内置样例里的高度 `1` / `2` / `4` / `168` |
| `mainnet` | 主网 BIP34 激活高度 `1,034,383`（需配合外部区块归档） |
| `HEIGHT@HASH` | 主网任意高度与块哈希（展示序 64 位十六进制） |
| `GENESIS:BIP34_HEIGHT/HEIGHT@HASH` | 自定义链（创世块哈希、BIP34 高度、目标高度与块哈希） |

默认每批最多 128 块或 64 KB 原始区块数据，可用 `--blocks-per-proof N` 覆盖。大块时期在 OpenVM 上建议控制单批 witness 不超过 ~30 MB，避免撞上 guest 的 bump 内存上限。

## 目录结构

| 目录 | 作用 |
| --- | --- |
| `crates/core` | 冻结的核心状态转移电路（区块解析、Utreexo 更新、收据与递归 seal） |
| `crates/driver` | Host 侧编排（链配置、检查点校验、递归任务调度、断点续跑） |
| `crates/cli` | `doge-utreexo` 命令行工具（剥离 AuxPoW、生成 witness）与原生示例 |
| `backends/openvm` | OpenVM 2.1.0 guest 与 host（默认 `MAX_APP_LOG_STACKED_HEIGHT = 24`） |
| `backends/sp1` | SP1 6.10.0 guest 与 host |
| `docker` / `scripts` / `fixtures` | 可重复构建脚本、独立 Python 参考实现、内置测试样例 |

> `backends/` 下每个 guest 和 host 维护独立 `Cargo.lock`，用于隔离 OpenVM 与 SP1 各自的 Plonky3 依赖。本地开发可用 `scripts/backend.sh openvm|sp1 build` 单独编译后端。

## 信任边界：电路证明了什么，没证明什么？

**电路严格保证了：**
- 区块头之间父哈希首尾相连，且最终停在你指定的区块哈希上；
- 区块内交易列表与区块头的 Merkle 根一致；
- 每一笔花费的 UTXO 确实存在于当前 Utreexo 森林中，且删除/新增（跳过不可花费的 `OP_RETURN` 与超长脚本）全部按交易顺序正确更新；
- 达到 `bip34_height` 后，coinbase 高度前缀合法；激活前所有区块的 BIP30 安全高度上界记录在 `Receipt::bip30_safe_until` 中（主网为 `1,386,474,927`，由调用方自行判断是否满足需求）。

**电路刻意不做（交给调用方）：**
- **不做 PoW / 共识规则验证**：调用方必须自己提供一个共识接受的区块哈希作为终点；
- **不做脚本验签与通胀检查**：依赖共识链本身已经验证过区块合法性；
- **不做历史 txid 查重**：通过记录 `bip30_safe_until` 配合 BIP34 处理。

## 许可证

你可以选择按 [MIT 许可证](LICENSE-MIT) 或 [Apache 许可证 2.0 版](LICENSE-APACHE) 使用 doge-utreexo。

除非你明确另有声明，你有意提交给 doge-utreexo 的贡献（定义见 Apache 许可证 2.0 版）也采用上述双许可证，不附加其他条款或条件。
