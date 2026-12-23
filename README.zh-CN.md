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

### 5. 从 RPC 边生成 witness 边证明

使用当前源码构建 CLI 和证明端，沿用上面的 `DOGE_OPENVM_ELF`。使用 GPU 时，请为 `--prove` 指定支持新流式命令的 CUDA 版 Host。把示例地址换成能提供历史原始区块和批量请求的 Dogecoin Core RPC。远程连接需要 HTTPS，回环地址可用 HTTP。需要 Basic Auth 时通过环境变量传入凭据，匿名节点可省略凭据。CLI 不会把这三个 RPC 变量传给证明子进程。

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

- 只准备输入时省略最后一行的 `--prove`、`--archive` 和 `--output`。示例中的四个数字均为默认值。每组先批量调用 `getblockhash`，再调用 `getblock(hash, 0)`。`--rpc-batch` 支持 1 到 128，`--rpc-workers` 支持 1 到 8。单次响应上限为 64 MiB，超限时调小批量。遇到 HTTP 429、5xx、超时或网络 I/O 错误，最多重试三次。
- CLI 先核对创世和目标哈希，再并发预取并按高度更新森林。每完成一个逻辑叶子，就通过管道通知同一个证明进程。它可以在下一段输入还没准备好时开始证明。最后一段还要核对目标哈希并写好 `count`。输入文件保留在磁盘上，需留足全量 witness 空间。
- 中断后，若已有 `target/rpc-input/count`，直接执行 `doge-openvm --archive target/rpc-tree prove mainnet target/rpc-input target/rpc-bip34`。若没有 `count`，用新的输入目录和相同归档重新运行，RPC 会从创世重新读取，已验证的归档节点可复用。最终输出路径须不存在。
- 扩展时加 `--after H --prefix PREFIX_DIR`，使用覆盖该前缀的原归档。默认内存模式仍需读取早期区块重建森林，但只输出 H 之后的 witness。用 `pair` 和 `--archive-every 1` 可以先做两块的小规模测试，请为测试使用独立目录。

### 6. 按区块保存森林并查询历史成员证明

编译 CLI 时启用 `history`（需要 C 编译器和 libclang），再给 `prepare`、`prepare-rpc` 或内置样本命令加 `--forest-db DIR`。首次使用请指定新目录。每个区块的森林变更、当前 UTXO 和链头在同一个 MDBX 事务中提交。省略这个参数时仍使用内存模式。

```sh
cargo build --locked -p doge-utreexo --features history
target/debug/doge-utreexo demo target/first-db --forest-db target/forest
target/debug/doge-utreexo spend target/rest-db --forest-db target/forest --after 1
target/debug/doge-utreexo forest-proof target/forest 1
target/debug/doge-utreexo forest-proof target/forest 2 \
  a993a2f7dda490d37a9628b2e76dab385e54071ea08dad7050c12425c48067c0
```

`forest-proof DIR H [LEAF_HASH ...]` 查询第 H 块处理完的状态。不传叶子时返回区块哈希、累计叶子数和各棵树的根。传入一个或多个 32 字节十六进制叶子哈希时，还会生成并校验 Utreexo 成员证明，输出 JSON 中的 `targets` 和 `siblings`。示例使用第 1 块唯一的叶子查询第 2 块的证明。独立验证时请用可信检查点或已验证 receipt 核对根和累计叶子数。

继续写入已有数据库时，`--after H` 必须等于数据库最新高度，链参数和该高度的区块哈希也必须匹配。RPC 会从 H 开始核对，文件模式会跳读前面的区块。数据库进度可能领先于落盘的 witness 和 ZK 证明，拼接仍需覆盖 H 的前缀证明。数据库只追加一条链，分叉请使用新目录。

## 常用检查点参数

所有命令（准备、证明、验证）必须使用同一个检查点选择器：

| 参数 | 含义 |
| --- | --- |
| `demo` / `pair` / `nested` / `spend` | 内置样例里的高度 `1` / `2` / `4` / `168` |
| `mainnet` | 主网 BIP34 激活高度 `1,034,383`（需配合区块归档或 RPC） |
| `HEIGHT@HASH` | 主网任意高度与块哈希（展示序 64 位十六进制） |
| `GENESIS:BIP34_HEIGHT/HEIGHT@HASH` | 自定义链（创世块哈希、BIP34 高度、目标高度与块哈希） |

## 动态分批与二叉树归档

用当前源码构建 CLI 和 Host，OpenVM 可沿用已发布的 Guest v1 ELF 和可信 VK。下面沿用上文的 `RELEASE`、`DOGE_OPENVM_ELF`、`pin` 和主网区块文件。

```sh
doge-utreexo prepare target/mainnet.bin mainnet target/tree-input \
  --archive-every 1024 --max-witness-mb 30
doge-openvm --archive target/tree prove mainnet target/tree-input target/bip34
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" \
  --json target/bip34.json verify-archive mainnet target/tree
```

- `--archive-every N` 按从创世块开始的高度对齐，N 必须是正的二次幂。每个逻辑叶子最多覆盖 N 块，内部可以有多个实际证明批次。批次不会跨过叶子边界。只有证明时加上 `--archive DIR` 才保存归档。未记录 N 的旧输入按 1,024 块检查，跨界时需重新准备输入。
- 启用 `--archive-every` 后，默认每批编码后的 `.witness` 最多 30,000,000 字节。可以单独指定 `--max-witness-mb` 或 `--max-witness-bytes` 开启动态分批，再用 `--blocks-per-proof` 限制块数。单块超限会报出高度。未启用动态分批时，保留默认的 128 块或 64 KiB 原始区块数据切批规则。
- 字节上限不能保证 Guest 一定有足够内存。OpenVM 多块任务以代码 1 退出时，Host 会重放两半，核对合并后的收据承诺，再二分重试。单块、Join 和验证失败不会触发重试。

归档用 `index.json` 固定链、程序和叶子宽度。每个叶子、完整的二叉子树以及末尾不足 N 块的区间各保存一份 `final.proof` 和 `final.receipt.json`。例如 `0000001024-0000002048` 覆盖第 1,025 至 2,048 块。归档不保存 witness 和叶子内部的批次证明。

查询时自行提供可信的 `height` 和 `hash`。所有完整叶子边界和曾作为目标保存的尾部高度都可查询。其他高度需要补证最后一段。例如查询高度 7,168 时，验证器依次读取覆盖 4,096、2,048、1,024 块的三份证明，核对所有相邻状态和最终锚点。`verify-archive` 无需生成证明。下游要求单份 proof 时用 `join-archive`，已有单一节点时直接复用。

```sh
doge-openvm verify-archive "$height@$hash" target/tree
doge-openvm join-archive "$height@$hash" target/tree target/history
doge-openvm verify "$height@$hash" target/history
```

中断后用同一归档和新输出目录重新运行，Host 会验证并复用已落盘的节点。未完成的叶子需要重算。不要同时使用 `--progress`。扩展时用相同的 N 和 `--after H` 准备后续输入，执行 `doge-openvm --archive DIR extend TARGET PREFIX INPUT NEW_OUT`。归档须能还原原前缀。旧尾部会保留，在同一高度遇到冲突时会报错，请为不同分叉使用独立归档。

### 主机一边证明，一边通过 SSH 派发任务

保持第 5 步的流式证明运行。生成 `target/rpc-tree/index.json` 后，在同一台主机上启动一个调度进程。主机需要 Python 3.10 以上版本、OpenSSH、当前版本的 OpenVM Host 和已固定指纹的 VK。worker 列表为空时，主机 GPU 独自完成全部证明。

```sh
touch target/workers
python3 scripts/dispatch.py master \
  --inputs target/rpc-input --archive target/rpc-tree \
  --host "$(command -v doge-openvm)" --workers target/workers \
  --vk "$RELEASE/keys/openvm.vk" --pin "$pin"
```

每台 worker 需要 Python 3.10 以上版本，在 `/work/` 下放置 `scripts/dispatch.py`、CUDA 版 `doge-openvm` 和同一份冻结的 `openvm.elf`。主机通过 SSH 执行 `python3 /work/dispatch.py worker`。在主机上为各别名配置专用 SSH 密钥并预先核对主机指纹，可通过 `--ssh-config FILE` 指定独立的 OpenSSH 配置。

在 `target/workers` 中每行填一个 SSH 别名，每块 GPU 对应一个别名。调度器每三秒重读一次，移除别名后允许在途任务完成。每次只发送一个对齐的完整叶子所需的 witness 和 receipt，worker 无需访问 RPC 或森林数据库。主机根据本地输入重建 receipt，用固定 VK 验证返回的 proof，验收通过后将两者一起原子写入归档。

第一台 worker 从已备好输入的待证叶子中点开始，每增加一台，就平分当前最后一段。若有 64 个待证叶子，前三台分别从偏移 32、48、56 开始。每台按顺序一次领取一个完整叶子，做完自己的区间后可接手剩余任务最多的区间的后半段。默认 `--lead 4` 会给主机预留最前面的四个待证叶子。

断线或超时后任务可重新分配，默认 `--timeout 3600` 秒。主机始终继续证明，自动补缺，处理不满一个叶子的区间，并按顺序合并二叉树。worker 可能先完成后面的区间，对外发布时只取叶子和对应父节点都已齐备的连续前缀，在该检查点运行 `verify-archive`。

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
