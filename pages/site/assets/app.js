import { explorerLabels, initExplorer } from "./explorer.js";

let renderExplorer;
const STATEMENT_HASH = "6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3";

const I18N = {
  en: {
    ...explorerLabels("en"),
    "nav.why": "Much Why",
    "nav.arch": "How It Works",
    "nav.bench": "Wow Bench",
    "nav.trust": "Trust Model",
    "nav.start": "Quick Start",

    "hero.lead": "Millions of blocks. <mark>One proof.</mark>",
    "hero.sub": "Verify a Dogecoin UTXO commitment against a block height and hash you trust. A CPU can check the proof in milliseconds without replaying the chain.",
    "hero.ctaStart": "Quick start →",
    "hero.ctaArch": "How it works ↓",
    "hero.m1": "Constant proof size",
    "hero.m2": "CPU verify time",
    "hero.m3": "Offline VK (OpenVM)",
    "hero.receiptSpec": "170 appends · 3 spends · 167 live UTXOs · 4 forest roots",

    "why.title": "Skip years of historical chain replay.",
    "why.sub": "Stateless nodes and light clients need an authenticated snapshot of the UTXO set without trusting a centralized database or spending days syncing from block 0.",
    "why.oldBadge": "Traditional Full Sync",
    "why.oldCaption": "\"Still on block 241...\"",
    "why.oldTitle": "Download & replay every block from genesis",
    "why.oldDesc": "To know which coins are unspent at height H, every new node independently downloads 100+ GB of historical blocks, parses every transaction, and maintains a multi-gigabyte UTXO database on disk.",
    "why.oldMeterLabel": "Initial sync progress",
    "why.o1": "100+ GB chain data",
    "why.o2": "Millions of blocks replayed",
    "why.o3": "Multi-GB UTXO DB",
    "why.newBadge": "doge-utreexo",
    "why.newCaption": "\"17 ms. Espresso still hot.\"",
    "why.newTitle": "Prove once, verify anywhere in milliseconds",
    "why.newDesc": "A prover replays the chain inside a zkVM and updates a compact Utreexo forest accumulator. Any verifier checks the resulting ~273 KB proof against its own trusted block hash — and new blocks attach incrementally via <code>extend</code>.",
    "why.newMeterLabel": "Offline CPU verification",
    "why.n1": "~273 KB constant proof",
    "why.n2": "17–76 ms CPU verify",
    "why.n3": "94 KB offline VK",
    "why.n4": "Incremental extend",

    "arch.title": "How do blocks become <mark>one proof?</mark>",
    "arch.detail": "Explore the implementation and code",
    "prove.title": "① Prove in batches",
    "prove.desc": "A zkVM replays each batch of blocks. Utreexo tracks which outputs are created and spent.",
    "prove.note": "Three batches of 100 blocks produce three independent proofs.",
    "join.title": "② Join the proofs",
    "join.desc": "Check that each batch starts where the last one ended, then combine their proofs in order.",
    "join.note": "One proof now covers all 300 blocks. The verifier checks it against a trusted checkpoint at height 299.",
    "extend.title": "③ Extend the proof",
    "extend.desc": "Prove only the new blocks and join that proof to the existing one.",
    "extend.note": "Add ten more blocks without proving the first 300 again.",
    "arch.sub": "The same frozen guest binary works across Dogecoin mainnet, testnet, regtest, or any custom chain. Click any stage below to inspect the wire layout and Rust code.",
    "arch.t0": "AuxPoW-Free Witnesses",
    "arch.s0": "Strip envelopes & batch",
    "arch.t1": "Zero-Copy zkVM Guest",
    "arch.s1": "Precompile SHA-2 & Utreexo",
    "arch.t2": "N-Way Recursive Join",
    "arch.s2": "Constant size & extend",
    "arch.t3": "Pinned Verification",
    "arch.s3": "Independent anchor check",

    "bench.title": "Pre-freeze performance on a single RTX 3090.",
    "bench.sub": "Measured across real Dogecoin mainnet workloads at commit <code>297e437</code> — including peak May 2023 DRC-20 inscription blocks and the heaviest historical 1,024-block window. Every proof was cross-verified by the unmodified release CPU verifier.",
    "bench.k1": "Early 1,024 blocks",
    "bench.k1Sub": "7.1 s proving · 32 ms CPU verify",
    "bench.k2": "Median 1,024 blocks",
    "bench.k2Sub": "37.8k spends · 20.3 MB witness",
    "bench.k3": "Constant proof size",
    "bench.k3Sub": "16–76 ms offline CPU verification",
    "bench.k4": "Peak GPU VRAM",
    "bench.k4Sub": "Fits comfortably on a 24 GB RTX 3090",
    "bench.note": "Production tip: capping each leaf batch witness at ≤ 30 MB keeps OpenVM's fast bump allocator well within guest memory limits on extreme historical windows while preserving optimal GPU proving throughput.",

    "trust.title": "Clear separation between state proving and consensus.",
    "trust.sub": "The zkVM circuit proves exact UTXO state transitions from genesis to your chosen tip hash — nothing more, nothing hidden.",
    "trust.provedBadge": "Inside zkVM",
    "trust.provedTitle": "Strictly enforced inside the zkVM",
    "trust.p1": "Every block header links cleanly to its parent hash from genesis to your chosen tip hash.",
    "trust.p2": "Each block's transaction list matches the header's transaction Merkle root.",
    "trust.p3": "Every spent input exists in the Utreexo forest; deletes and adds (skipping unspendable <code>OP_RETURN</code> and oversize scripts) update the accumulator in exact transaction order.",
    "trust.p4": "From <code>bip34_height</code> onward, coinbase height prefixes are enforced; pre-activation blocks commit the earliest potential BIP30 collision height in <code>bip30_safe_until</code> (<code>1,386,474,927</code> on mainnet).",
    "trust.callerBadge": "Caller Boundary",
    "trust.callerTitle": "Intentionally left to the caller",
    "trust.c1": "<strong>No PoW or fork-choice validation</strong>: the verifier supplies a consensus-accepted checkpoint (<code>height</code> + block hash).",
    "trust.c2": "<strong>No script execution or issuance checks</strong>: assumed valid because the chosen tip block is on the consensus chain.",
    "trust.c3": "<strong>No historical txid non-existence proofs</strong>: addressed via BIP34 enforcement plus the committed <code>bip30_safe_until</code> bound.",
    "trust.c4": "<strong>Verifying key provenance</strong>: reproduce <code>openvm.vk</code> and guest ELFs yourself via Docker and pin their SHA-256 digests locally.",

    "start.title": "Run locally in two minutes.",
    "start.sub": "The repository bundles a real Dogecoin mainnet fixture covering blocks <code>0..=168</code> so you can cross-check Rust and the independent Python reference immediately — no zkVM or full node required.",
    "start.tabNative": "Native (No zkVM)",
    "start.tabDocker": "Docker Build",
    "start.tabProve": "OpenVM Prove",
    "start.tabExtend": "Extend Proof",

    "btn.copy": "Copy",
    "btn.copied": "Copied!",

    "ws.core": "Frozen transition circuit: legacy block parsing, Utreexo updates, BIP34 checks, Receipt & recursive seal.",
    "ws.driver": "Host orchestration: chain profiles, checkpoint verification, N-way recursive reduction & resumable checkpoints.",
    "ws.cli": "<code>doge-utreexo</code> witness producer with AuxPoW stripping, adaptive batching & native snapshot examples.",
    "ws.openvm": "OpenVM 2.1.0 guest & host with native SHA-2 precompiles, 94 KB offline VK export, and 273 KB constant proofs.",
    "ws.docker": "Pinned Linux/amd64 Docker Buildx pipeline producing byte-identical guest ELFs, host binaries, and SHA256SUMS.",
    "ws.scripts": "Independent Python Utreexo verifier (<code>scripts/reference.py</code>), Dogecoin Core exporter, and bundled 0..=168 mainnet fixture.",

    "road.kicker": "NEXT STOP: THE MOON",
    "road.title": "Public Mainnet Proof Portal & In-Browser Verification",
    "road.desc": "Once guest binaries are frozen and full proving from Dogecoin genesis begins, this same GitHub Pages site will host downloadable mainnet checkpoint proofs alongside client-side WebAssembly verification right in your browser.",
    "road.cta": "Follow on GitHub →",
    "footer.sub": "1 DOGE = 1 DOGE · 1 PROOF = 273 KB · Zero-Knowledge UTXO Proofs for Dogecoin",
  },
  zh: {
    ...explorerLabels("zh"),
    "nav.why": "为什么需要",
    "nav.arch": "工作原理",
    "nav.bench": "性能基准",
    "nav.trust": "信任边界",
    "nav.start": "快速上手",

    "hero.lead": "数百万个区块，<mark>一份证明。</mark>",
    "hero.sub": "用你信任的区块高度和哈希，验证 Dogecoin 的 UTXO 集合摘要。普通 CPU 几十毫秒就能验完，无需逐块重放。",
    "hero.ctaStart": "快速上手 →",
    "hero.ctaArch": "看工作原理 ↓",
    "hero.m1": "恒定证明体积",
    "hero.m2": "CPU 验证耗时",
    "hero.m3": "离线验证密钥 (OpenVM)",
    "hero.receiptSpec": "170 次追加 · 3 笔花费 · 167 活跃 UTXO · 4 个森林根",

    "why.title": "告别漫长的历史区块重放。",
    "why.sub": "无状态节点与轻客户端需要可信的 UTXO 状态快照，但既不想信任中心化数据库，也不想花费数小时甚至数天从创世块重头同步。",
    "why.oldBadge": "传统全节点同步",
    "why.oldCaption": "“才同步到第 241 块……”",
    "why.oldTitle": "从创世块下载并重放全部历史区块",
    "why.oldDesc": "为了获知高度 H 上哪些币尚未花费，每个新节点都必须独立下载 100+ GB 全链历史、逐笔解析交易，并在本地磁盘维护数 GB 的 UTXO 数据库。",
    "why.oldMeterLabel": "初始同步进度",
    "why.o1": "100+ GB 历史区块数据",
    "why.o2": "重放数百万个区块",
    "why.o3": "数 GB 本地 UTXO 库",
    "why.newBadge": "doge-utreexo",
    "why.newCaption": "“17 ms 验完，咖啡还是热的。”",
    "why.newTitle": "一次证明，随处毫秒级独立验证",
    "why.newDesc": "证明者在 zkVM 内重放链历史并维护紧凑的 Utreexo 森林累加器。任何验证者只需对照自己信任的区块哈希，校验约 273 KB 的证明；随着新区块不断产生，只需为新增区块生成证明并通过 <code>extend</code> 续接。",
    "why.newMeterLabel": "离线 CPU 校验",
    "why.n1": "约 273 KB 恒定证明",
    "why.n2": "17–76 ms CPU 验证",
    "why.n3": "94 KB 离线验证密钥",
    "why.n4": "支持 extend 增量续接",

    "arch.title": "这么多区块，怎么合成<mark>一份证明？</mark>",
    "arch.detail": "查看实现细节和代码",
    "prove.title": "① 分批证明 · Prove",
    "prove.desc": "zkVM 逐批重放区块，用 Utreexo 记录哪些输出被创建、哪些被花掉。",
    "prove.note": "把 300 个区块分成三批，每批 100 个区块，分别生成一份证明。",
    "join.title": "② 递归合并 · N-way Join",
    "join.desc": "检查相邻批次的状态是否衔接，再按顺序把多份证明合成一份。",
    "join.note": "合并后，一份证明就覆盖了全部 300 个区块。验证者用自己信任的高度 299 的区块哈希核对这份证明。",
    "extend.title": "③ 增量更新 · Extend",
    "extend.desc": "只为新增区块生成证明，再把它和已有证明合并。",
    "extend.note": "新增 10 个区块后，前 300 个区块的证明仍可复用。",
    "arch.sub": "同一份冻结后的 guest 二进制可用于 Dogecoin 主网、测试网、regtest 或任意自定义链。点击下方各阶段查看线格式与核心 Rust 实现。",
    "arch.t0": "剥离 AuxPoW 的 Witness",
    "arch.s0": "剔除合并挖矿外壳并分批",
    "arch.t1": "零拷贝 zkVM 电路",
    "arch.s1": "SHA-2 硬件加速与 Utreexo",
    "arch.t2": "N 路递归合并与续接",
    "arch.s2": "体积恒定 · 增量 extend",
    "arch.t3": "离线锚定校验",
    "arch.s3": "独立核对区块哈希与密钥",

    "bench.title": "单张 RTX 3090 冻结前实测性能。",
    "bench.sub": "基于 commit <code>297e437</code> 在真实 Dogecoin 主网区间实测——覆盖 2023 年 5 月 DRC-20 铭文高峰与历史最重的 1,024 区块窗口。所有证明均通过未修改的 release CPU 验证器交叉校验。",
    "bench.k1": "早期 1,024 区块",
    "bench.k1Sub": "证明仅 7.1 s · CPU 验证 32 ms",
    "bench.k2": "中位 1,024 区块",
    "bench.k2Sub": "3.78 万笔花费 · 20.3 MB witness",
    "bench.k3": "恒定证明体积",
    "bench.k3Sub": "16–76 ms 离线 CPU 验证",
    "bench.k4": "GPU 峰值显存",
    "bench.k4Sub": "单张 24 GB RTX 3090 充裕运行",
    "bench.note": "生产建议：将单个叶子批次的 witness 控制在 ≤ 30 MB 以内，可在极端历史窗口下保持 OpenVM bump 分配器内存充裕，同时维持最佳 GPU 证明吞吐。",

    "trust.title": "状态证明与共识选择的清晰边界。",
    "trust.sub": "zkVM 电路只证明从创世块到目标区块哈希之间的 UTXO 状态转换完全正确——克制、透明、无隐藏假设。",
    "trust.provedBadge": "zkVM 内部证明",
    "trust.provedTitle": "zkVM 内部严格保证的内容",
    "trust.p1": "从创世块到目标高度的每个区块头严格首尾相连，终点等于你指定的区块哈希。",
    "trust.p2": "每个区块的交易列表严格匹配区块头中的交易 Merkle 根。",
    "trust.p3": "每笔花费的输入均存在于当前 Utreexo 森林中，按交易精确顺序执行删除与新增（自动跳过不可花费的 <code>OP_RETURN</code> 与超长脚本）。",
    "trust.p4": "自 <code>bip34_height</code> 起强制校验 coinbase 高度前缀；激活前的区块将最早潜在 BIP30 冲突高度写入 <code>bip30_safe_until</code>（主网为 <code>1,386,474,927</code>）。",
    "trust.callerBadge": "调用方边界",
    "trust.callerTitle": "刻意留给调用方负责的内容",
    "trust.c1": "<strong>不验证 PoW 或共识分叉</strong>：验证方须自行提供共识认可的检查点（<code>height</code> + 区块哈希）。",
    "trust.c2": "<strong>不执行脚本或增发规则校验</strong>：假定所选检查点位于有效的共识主链上。",
    "trust.c3": "<strong>不做全历史 txid 不存在性证明</strong>：由 BIP34 规则与回执提交的 <code>bip30_safe_until</code> 安全上界覆盖。",
    "trust.c4": "<strong>验证密钥来源可信</strong>：建议自行通过 Docker 可重复构建生成 <code>openvm.vk</code> 与 guest ELF，并在本地固定其 SHA-256 指纹。",

    "start.title": "两分钟本地跑通。",
    "start.sub": "仓库内置了真实的 Dogecoin 主网 <code>0..=168</code> 区块测试集，仅需 Rust 与 Python 3 即可直接运行完整状态重放与交叉校验，无需配置 zkVM 或同步全节点。",
    "start.tabNative": "原生校验（无 zkVM）",
    "start.tabDocker": "Docker 构建",
    "start.tabProve": "OpenVM 证明",
    "start.tabExtend": "增量续接",

    "btn.copy": "复制",
    "btn.copied": "已复制!",

    "ws.core": "冻结的核心状态转移电路：传统交易解析、Utreexo 更新、BIP34 校验、回执与递归 seal。",
    "ws.driver": "宿主机编排层：链配置、检查点校验、N 路递归归约与断点续跑。",
    "ws.cli": "<code>doge-utreexo</code> witness 生成器，负责剥离 AuxPoW、自适应分批与原生快照示例。",
    "ws.openvm": "OpenVM 2.1.0 guest 与 host，接入原生 SHA-2 预编译、94 KB 离线 VK 与 ~273 KB 恒定证明。",
    "ws.docker": "固定工具链的 Linux/amd64 Docker Buildx 构建流水线，产出字节级一致的 guest ELF、宿主机程序与 SHA256SUMS。",
    "ws.scripts": "独立 Python Utreexo 验证器（<code>scripts/reference.py</code>）、Dogecoin Core 导出工具与内置 0..=168 主网测试集。",

    "road.kicker": "下一站：月球",
    "road.title": "主网公开证明站与浏览器本地验证",
    "road.desc": "待 guest 二进制正式冻结并从 Dogecoin 创世块启动全量证明后，当前 GitHub Pages 站点将直接开放主网检查点证明下载，并提供基于 WebAssembly 的浏览器端独立验证。",
    "road.cta": "在 GitHub 关注进展 →",
    "footer.sub": "1 DOGE = 1 DOGE · 1 PROOF = 273 KB · Dogecoin 零知识 UTXO 状态证明",
  },
};

const ARCH_STAGES = [
  {
    en: {
      title: "Strip AuxPoW envelopes & build compact witnesses",
      desc: "Merged-mining (AuxPoW) data lives between the 80-byte Dogecoin header and the transaction vector, and does not affect either the block hash or the transaction Merkle root. The host strips AuxPoW once before encoding witnesses.",
      bullets: [
        "Cuts witness payload size and eliminates wasted guest parsing cycles",
        "Records exact Utreexo inclusion proofs for every spent input in the batch",
        "Supports adaptive splitting so heavy historical intervals stay comfortably inside guest memory",
      ],
      codeLabel: "BlockWitness.raw wire layout",
      code: `[ 80 B  Child Block Header (version, prev_hash, merkle_root, ...) ]
[ 1–9 B CompactSize tx_count                                      ]
[ ...   Legacy Dogecoin transactions (zero AuxPoW payload)        ]

// Host helper: doge_utreexo::strip_auxpow(&raw_block)
// Witness commits to Chain { genesis, bip34_height }`,
    },
    zh: {
      title: "剥离 AuxPoW 外壳并生成紧凑 Witness",
      desc: "Dogecoin 合并挖矿（AuxPoW）数据夹在 80 字节区块头与交易列表之间，既不影响区块哈希也不影响交易 Merkle 根。宿主机在打包 witness 前先剥离 AuxPoW，显著缩减输入体积与电路周期。",
      bullets: [
        "大幅减少传入 zkVM 的字节数与无效解析开销",
        "为批次中每笔花费的输入精确附带 Utreexo 包含证明",
        "支持按区块边界灵活切分批次，轻松应对极端大块与铭文高峰",
      ],
      codeLabel: "BlockWitness.raw 线格式",
      code: `[ 80 B  Dogecoin 子链区块头（version, prev_hash, merkle_root...） ]
[ 1–9 B CompactSize 交易计数                                       ]
[ ...   传统格式交易列表（已彻底剥离 AuxPoW 外壳）                   ]

// 宿主机辅助函数：doge_utreexo::strip_auxpow(&raw_block)
// Witness 显式提交 Chain { genesis, bip34_height }`,
    },
  },
  {
    en: {
      title: "Zero-copy execution with hardware-accelerated SHA-2",
      desc: "The zkVM guest deserializes Request<&[u8]> directly from stdin without copying raw block buffers, streaming hashes through stack-allocated SHA-256 and OpenVM's native SHA-512 precompile for Utreexo internal nodes.",
      bullets: [
        "Borrowed &[u8] Postcard decoding avoids doubling guest heap usage on busy blocks",
        "OpenVM native SHA-512/256 precompile accelerates every Utreexo parent node hash",
        "Single-pass legacy transaction decoding validates Merkle roots, spends, creates, and BIP34 coinbase heights",
      ],
      codeLabel: "crates/core/src/protocol.rs",
      code: `// Zero-copy borrowed request decoding inside guest
let request: Request<&[u8]> = decode(&input)?;

// Streaming SHA-256 directly from Postcard serializer
pub fn statement(&self) -> Hash {
    hash_encoded(&("dogecoin/utreexo/v1", self))
}
pub fn seal(&self, program: Program) -> Hash {
    hash_encoded(&("dogecoin/recursive-utreexo/v1", program, self.statement()))
}`,
    },
    zh: {
      title: "零拷贝解码与硬件预编译 SHA-2 加速",
      desc: "zkVM guest 直接从 stdin 借用切片反序列化 Request<&[u8]>，避免拷贝整块交易数据；同时通过栈上流式 SHA-256 与 OpenVM 原生 SHA-512 预编译指令加速 Utreexo 内部节点计算。",
      bullets: [
        "基于借用 &[u8] 的 Postcard 解码，避免繁忙区块下 guest 堆内存翻倍",
        "接入 OpenVM 原生 SHA-512/256 预编译，大幅降低 Utreexo 树更新开销",
        "单遍流式解析交易并同步完成 Merkle 根、花费/创建顺序与 BIP34 高度校验",
      ],
      codeLabel: "crates/core/src/protocol.rs",
      code: `// Guest 内直接零拷贝借用输入缓冲区
let request: Request<&[u8]> = decode(&input)?;

// Postcard 序列化流直接喂入增量 SHA-256
pub fn statement(&self) -> Hash {
    hash_encoded(&("dogecoin/utreexo/v1", self))
}
pub fn seal(&self, program: Program) -> Hash {
    hash_encoded(&("dogecoin/recursive-utreexo/v1", program, self.statement()))
}`,
    },
  },
  {
    en: {
      title: "N-way recursive Join & incremental chain extension",
      desc: "Each leaf proof attests a contiguous block interval independent of batch boundaries. Job::Join merges any N ≥ 2 consecutive child proofs in chronological order, collapsing the entire chain into one constant-size proof.",
      bullets: [
        "Cross-chain joins are cryptographically rejected because Chain is committed in every Receipt",
        "Final proof size stays ~273–321 KB on OpenVM regardless of how many million blocks were proved",
        "As new Dogecoin blocks arrive, prove only the suffix and attach it to the prior proof via extend",
      ],
      codeLabel: "Recursive reduction & extend",
      code: `// Merge N >= 2 consecutive verified intervals
Receipt::join(&[r0, r1, ..., rN]) -> Receipt {
    chain:  r0.chain,           // must match across all children
    before: r0.before,          // contiguous: ri.after == r(i+1).before
    after:  rN.after,
    bip30_safe_until: min(r0..rN),
}

// Extend an existing genesis proof with new blocks
doge-openvm extend NEW_TIP ./prev-proof ./new-batches ./next-proof`,
    },
    zh: {
      title: "N 路递归合并（Join）与增量续接（extend）",
      desc: "每个叶子证明都独立承诺一段连续区块区间，不依赖切分边界。Job::Join 可将任意 N ≥ 2 个连续子证明按时间顺序递归合并，把整条链压缩为单个恒定体积的最终证明。",
      bullets: [
        "每份 Receipt 均绑定链参数 Chain，跨链拼接会被电路直接拒绝",
        "无论累计证明多少百万个区块，OpenVM 最终证明体积始终维持在 ~273–321 KB",
        "主网出新块时无需重算历史，只需证明新增区间并用 extend 续接到旧证明上",
      ],
      codeLabel: "递归合并与增量续接",
      code: `// 将任意 N >= 2 个首尾相连的子回执合并为父回执
Receipt::join(&[r0, r1, ..., rN]) -> Receipt {
    chain:  r0.chain,           // 所有子回执必须属于同一条链
    before: r0.before,          // 严格连续：ri.after == r(i+1).before
    after:  rN.after,
    bip30_safe_until: min(r0..rN),
}

// 在既有创世证明上增量续接新区块
doge-openvm extend NEW_TIP ./prev-proof ./new-batches ./next-proof`,
    },
  },
  {
    en: {
      title: "Offline verification anchored to your own trusted tip",
      desc: "Verifiers never trust a prover's binary or verifying key. Reproduce openvm.vk byte-for-byte with Docker, pin its SHA-256 digest, and verify any proof against your own consensus block hash in ~16–76 ms.",
      bullets: [
        "Pin keys/openvm.vk (94 KB) from your own reproducible Docker build",
        "Checkpoints accept named fixtures, HEIGHT@HASH, or GENESIS:BIP34_HEIGHT/HEIGHT@HASH",
        "Independent Python verifier (scripts/reference.py) cross-checks exact receipt bytes and statement hashes",
      ],
      codeLabel: "Pinned offline verification",
      code: `# Pin openvm.vk from your own trusted Docker build
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' artifacts/release/SHA256SUMS)

# Verify proof + negative tamper checks against your trusted tip
doge-openvm --trusted-vk artifacts/release/keys/openvm.vk "$pin" \\
  --json verified.json check HEIGHT@BLOCK_HASH ./proof-dir

# Cross-check receipt & statement with independent Python reference
python3 scripts/reference.py --check verified.json ./proof-dir/final.receipt.json`,
    },
    zh: {
      title: "基于自有可信区块哈希的离线快速验证",
      desc: "验证方不需要信任证明者提供的二进制或验证密钥。通过 Docker 自行复现字节级一致的 openvm.vk 并固定其 SHA-256 指纹，即可在 16–76 ms 内对照你自己的可信区块哈希完成校验。",
      bullets: [
        "通过本地 Docker 构建固定 94 KB 的离线验证密钥 keys/openvm.vk",
        "支持内置测试集、主网 HEIGHT@HASH 或自定义链 GENESIS:BIP34_HEIGHT/HEIGHT@HASH",
        "配套独立 Python 参考实现 scripts/reference.py，可交叉核对回执与 statement 摘要",
      ],
      codeLabel: "离线固定密钥验证",
      code: `# 从你自己可重复构建的产物中读取 openvm.vk 的 SHA-256 指纹
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' artifacts/release/SHA256SUMS)

# 对照你信任的区块哈希执行完整密码学校验与负面篡改测试
doge-openvm --trusted-vk artifacts/release/keys/openvm.vk "$pin" \\
  --json verified.json check HEIGHT@BLOCK_HASH ./proof-dir

# 使用独立 Python 参考实现交叉核对回执与 statement 哈希
python3 scripts/reference.py --check verified.json ./proof-dir/final.receipt.json`,
    },
  },
];

const BENCH_OPENVM_ROWS = [
  {
    en: "Early chain",
    zh: "早期区块",
    range: "1–1,024 · 3 spends",
    blocks: "1,024",
    witness: "0.20 MB",
    time: "10.8 s (7.1 s prove)",
    size: "273 KB",
    verify: "32 ms",
  },
  {
    en: "Median post-AuxPoW",
    zh: "AuxPoW 后中位区间",
    range: "447,489–448,512 · 37.8k spends",
    blocks: "1,024",
    witness: "20.3 MB",
    time: "416 s (6.9 min)",
    size: "321 KB",
    verify: "36 ms",
  },
  {
    en: "BIP34 activation tail",
    zh: "BIP34 激活前尾部",
    range: "1,033,360–1,034,383 · 29.1k spends",
    blocks: "1,024",
    witness: "13.6 MB",
    time: "272 s (4.5 min)",
    size: "321 KB",
    verify: "36 ms",
  },
  {
    en: "Extreme single blocks",
    zh: "极端单块（大块 / 高输入）",
    range: "#4734712 (~1 MB) · #5195629 · #5858228 (6,717 inputs)",
    blocks: "1",
    witness: "1.5–2.1 MB",
    time: "32.3–49.3 s",
    size: "273–321 KB",
    verify: "34–36 ms",
  },
  {
    en: "Peak DRC-20 window",
    zh: "DRC-20 铭文高峰窗口",
    range: "4,734,688–4,734,751 · 86.6k spends",
    blocks: "64",
    witness: "40.3 MB",
    time: "586 s (9.8 min)",
    size: "321 KB",
    verify: "36 ms",
  },
  {
    en: "Heaviest historical window",
    zh: "历史最重窗口",
    range: "107,521–108,544 · 167.5k spends",
    blocks: "1,024",
    witness: "90.1 MB",
    time: "1,130 + 1,060 s (split 586+438)",
    size: "321 KB",
    verify: "36 ms",
  },
  {
    en: "6-way recursive Join",
    zh: "6 路递归合并（Join）",
    range: "1–168 · 6 leaves → 6-way Join → extend",
    blocks: "168",
    witness: "34 KB",
    time: "5.65 s (2-way: 4.00 s)",
    size: "273 KB",
    verify: "51 ms",
  },
];

const COMMANDS = {
  native: `# 1. Run Rust workspace and Python reference tests
cargo test --locked --workspace --all-targets
python3 -m unittest discover -s scripts

# 2. Build AuxPoW-free witnesses for bundled mainnet blocks 1..=168
cargo run --locked --release -- spend target/spend-input --blocks-per-proof 84

# 3. Cross-check the exact UTXO root with Rust and independent Python
cargo run --locked --release --example snapshot -- fixtures/mainnet-0-168.bin spend
python3 scripts/reference.py
# => statement: 6268161f218fd15479414af407153d29158a41ea3beaec026d9f104469ed70b3`,

  docker: `# Build byte-identical guest ELFs, host binaries, and openvm.vk (Linux/amd64)
git clone https://github.com/lightsing/doge-utreexo.git
cd doge-utreexo
scripts/docker-build.sh artifacts/release

# Two clean builds into different folders produce identical SHA256SUMS
cat artifacts/release/SHA256SUMS`,

  prove: `export RELEASE="$PWD/artifacts/release"
export PATH="$RELEASE/bin:$PATH"
export DOGE_OPENVM_ELF="$RELEASE/guest/openvm.elf"

# 1. Prepare witnesses and prove blocks 1..=168 (resumable via --progress)
doge-utreexo spend target/batches --blocks-per-proof 84
doge-openvm --progress target/checkpoints prove spend target/batches target/proof

# 2. Verify with your pinned offline verifying key (~17 ms)
pin=$(awk '$2 == "keys/openvm.vk" {print $1}' "$RELEASE/SHA256SUMS")
doge-openvm --trusted-vk "$RELEASE/keys/openvm.vk" "$pin" check spend target/proof`,

  extend: `# Prove block 1 from genesis
doge-utreexo demo target/first
doge-openvm prove demo target/first target/prefix

# Prepare ONLY block 2, then join it onto the existing proof
doge-utreexo pair target/second --after 1
doge-openvm extend pair target/prefix target/second target/two-blocks
doge-openvm verify pair target/two-blocks`,
};

const DOGE_TIPS = {
  native: {
    en: "No GPU? No zkVM? No problem. Rust + Python 3 replay the bundled mainnet 0..=168 fixture in seconds and output the exact same 64-hex statement hash.",
    zh: "没 GPU、没装 zkVM 也能立刻试跑：只要有 Rust 和 Python 3，几秒内就能跑完内置的 0..=168 主网样例，两边算出字节级一致的 64 位 statement 哈希。",
  },
  docker: {
    en: "Don't trust a prover's verifying key. Build openvm.vk and the guest ELF yourself in pinned Linux/amd64 Docker — two clean runs match byte for byte.",
    zh: "永远别直接信任证明者给的验证密钥！用固定版本的 Linux/amd64 Docker 自己编一份 openvm.vk 和 guest ELF，两次全新构建的 SHA256SUMS 字节级完全一致。",
  },
  prove: {
    en: "Pass --progress so long proving runs resume cleanly after interrupts. Once finished, pin openvm.vk from your own SHA256SUMS for fast offline CPU checks.",
    zh: "长区间证明记得加 --progress 支持断点续跑；完成后对照你自己构建出的 SHA256SUMS 固定 openvm.vk，即可离线毫秒级验证。",
  },
  extend: {
    en: "New blocks arrived? Never re-prove from genesis. Generate witnesses with --after HEIGHT and glue only the new suffix onto your existing proof via extend.",
    zh: "主网出新块了？绝不从创世块重算！用 --after 高度 只打包新增区块，再用 extend 直接拼到旧证明上即可。",
  },
};

const state = {
  lang: "en",
  stage: 0,
  cmd: "native",
};

function t(key) {
  return I18N[state.lang]?.[key] ?? I18N.en[key] ?? key;
}

function escapeHtml(s) {
  return String(s)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
}

function copyText(text) {
  if (navigator.clipboard && window.isSecureContext) {
    return navigator.clipboard.writeText(text);
  }
  return new Promise((resolve) => {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
    } catch {
      // ignore fallback errors
    }
    document.body.removeChild(ta);
    resolve();
  });
}

function renderArchStage() {
  const panel = document.getElementById("arch-stage-panel");
  const item = ARCH_STAGES[state.stage][state.lang] || ARCH_STAGES[state.stage].en;
  panel.innerHTML = `
    <div>
      <h3>${escapeHtml(item.title)}</h3>
      <p>${escapeHtml(item.desc)}</p>
      <ul class="arch-bullets">
        ${item.bullets.map((b) => `<li><span>${escapeHtml(b)}</span></li>`).join("")}
      </ul>
    </div>
    <div class="arch-code-box">
      <div class="arch-code-head">
        <span>${escapeHtml(item.codeLabel)}</span>
        <span>v1</span>
      </div>
      <pre><code>${escapeHtml(item.code)}</code></pre>
    </div>
  `;
}

function renderBenchTable() {
  const wrap = document.getElementById("bench-table-wrap");
  const isZh = state.lang === "zh";
  const headers = isZh
    ? ["主网实测区间", "区块数", "Witness", "RTX 3090 总耗时", "证明体积", "CPU 验证"]
    : ["Mainnet Workload", "Blocks", "Witness", "RTX 3090 Wall Time", "Proof Size", "CPU Verify"];

  wrap.innerHTML = `
    <table class="bench-table">
      <thead>
        <tr>
          <th>${headers[0]}</th>
          <th class="num">${headers[1]}</th>
          <th class="num">${headers[2]}</th>
          <th class="num">${headers[3]}</th>
          <th class="num">${headers[4]}</th>
          <th class="num">${headers[5]}</th>
        </tr>
      </thead>
      <tbody>
        ${BENCH_OPENVM_ROWS.map((r) => `
          <tr>
            <td>
              <strong>${escapeHtml(isZh ? r.zh : r.en)}</strong>
              <span class="wl-range">${escapeHtml(r.range)}</span>
            </td>
            <td class="num">${escapeHtml(r.blocks)}</td>
            <td class="num">${escapeHtml(r.witness)}</td>
            <td class="num win">${escapeHtml(r.time)}</td>
            <td class="num">${escapeHtml(r.size)}</td>
            <td class="num">${escapeHtml(r.verify)}</td>
          </tr>
        `).join("")}
      </tbody>
    </table>
  `;
}

function renderCommand() {
  document.getElementById("terminal-code").textContent = COMMANDS[state.cmd] || COMMANDS.native;
  const tip = DOGE_TIPS[state.cmd]?.[state.lang] || DOGE_TIPS.native.en;
  document.getElementById("doge-cmd-tip").textContent = tip;
}

function applyLang(lang, { persist = false } = {}) {
  state.lang = lang === "zh" ? "zh" : "en";
  if (persist) {
    localStorage.setItem("doge-utreexo-lang-v1", state.lang);
  }
  document.documentElement.lang = state.lang === "zh" ? "zh-CN" : "en";
  document.getElementById("lang-en").classList.toggle("active", state.lang === "en");
  document.getElementById("lang-zh").classList.toggle("active", state.lang === "zh");

  document.querySelectorAll("[data-i18n]").forEach((el) => {
    const html = t(el.getAttribute("data-i18n"));
    if (html.includes("<")) {
      el.innerHTML = html;
    } else {
      el.textContent = html;
    }
  });

  renderExplorer?.();
  renderArchStage();
  renderBenchTable();
  renderCommand();
}

function initTheme() {
  const saved = localStorage.getItem("doge-utreexo-theme-v2");
  const theme = saved === "dark" || saved === "light" ? saved : "light";
  document.documentElement.setAttribute("data-theme", theme);

  document.getElementById("theme-toggle").addEventListener("click", () => {
    const current = document.documentElement.getAttribute("data-theme") || "light";
    const next = current === "light" ? "dark" : "light";
    document.documentElement.setAttribute("data-theme", next);
    localStorage.setItem("doge-utreexo-theme-v2", next);
  });
}

function main() {
  initTheme();

  const art = document.querySelector(".hero-art");
  art.addEventListener("pointerdown", (event) => {
    if (event.pointerType === "mouse") return;
    art.setPointerCapture(event.pointerId);
    art.classList.add("pressed");
  });
  art.addEventListener("lostpointercapture", () => art.classList.remove("pressed"));

  document.getElementById("lang-en").addEventListener("click", () => applyLang("en", { persist: true }));
  document.getElementById("lang-zh").addEventListener("click", () => applyLang("zh", { persist: true }));

  document.getElementById("copy-stmt-btn").addEventListener("click", () => {
    const tag = document.getElementById("copy-stmt-tag");
    copyText(STATEMENT_HASH).then(() => {
      tag.textContent = t("btn.copied");
      setTimeout(() => {
        tag.textContent = t("btn.copy");
      }, 1300);
    });
  });

  const steps = document.querySelectorAll("[data-proof]");
  steps.forEach((step) => {
    step.addEventListener("click", () => {
      steps.forEach((item) => {
        item.setAttribute("aria-pressed", String(item === step));
        document.getElementById(item.dataset.proof).hidden = item !== step;
      });
      document.getElementById("proof-file").textContent = step.dataset.proof + ".svg";
    });
  });

  document.querySelectorAll(".arch-tab").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.stage = Number(btn.getAttribute("data-stage"));
      document.querySelectorAll(".arch-tab").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      renderArchStage();
    });
  });

  document.querySelectorAll(".term-tab").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.cmd = btn.getAttribute("data-cmd");
      document.querySelectorAll(".term-tab").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      renderCommand();
    });
  });

  document.getElementById("copy-cmd-btn").addEventListener("click", (e) => {
    const btn = e.currentTarget;
    copyText(COMMANDS[state.cmd]).then(() => {
      btn.textContent = t("btn.copied");
      setTimeout(() => {
        btn.textContent = t("btn.copy");
      }, 1300);
    });
  });

  const savedLang = localStorage.getItem("doge-utreexo-lang-v1");
  const initialLang = savedLang === "zh" ? "zh" : "en";
  applyLang(initialLang);
  renderExplorer = initExplorer(t, copyText);
}

main();
