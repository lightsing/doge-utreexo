import { WIDTH, BIP34, intervals, isCheckpoint, latestHeight } from "./archive.js";
import { initReceipt, receiptLabels } from "./receipt.js";

const labels = {
  en: {
    previous: "Previous checkpoint", next: "Next checkpoint",
    nav: "Proofs", cta: "Verify proof →", title: "Verify a Dogecoin checkpoint.",
    intro: "Pick an archived height. Your browser checks the proofs from genesis against guest v1 and a pinned mainnet block hash.",
    archive: "Archive ↗", height: "Block height", latest: "Latest", reload: "Refresh latest ↻",
    hint: "Checkpoints are published every 1,024 blocks and at BIP34.",
    hash: "Your block hash (optional)", hex: "64 hexadecimal characters",
    run: "Verify proof →", checking: "Verifying…", tip: "Block hash", utxos: "Live UTXOs",
    roots: "Forest roots", time: "Verify time", genesis: "Genesis", nearest: "Use height",
    idle: "Unchecked", busy: "Checking", success: "Verified", error: "Not verified",
    loading: "Loading published heights…",
    empty: "No checkpoints published yet.",
    ready: "These intervals cover the checkpoint. Verify them here or open the files below.",
    progress: "Intervals verified", valid: "All intervals connect to genesis and match the pinned block hash.",
    unavailable: "Could not load the latest height. Retry or enter a known checkpoint.",
    badHeight: "Enter a positive whole block height.",
    gap: "No exact proof at this height. Choose a published checkpoint.",
    future: "This archive ends at BIP34 (1,034,383).",
    unlisted: "Newer than the listed tip. Refresh or try verifying this checkpoint directly.",
    badHash: "Enter exactly 64 hexadecimal characters or leave the hash blank.",
    mismatch: "The verified block hash does not match the one you entered.",
    network: "Could not download a proof or receipt. Check the archive and retry.",
    engine: "Could not start WebAssembly verification. Reload the page and retry.",
    invalid: "The proof, receipt or checkpoint failed verification.",
  },
  zh: {
    previous: "上一个归档高度", next: "下一个归档高度",
    nav: "查证明", cta: "验证证明 →", title: "查询并验证狗狗币历史证明",
    intro: "选择已归档高度。浏览器会从创世块开始，使用 guest v1 验证密钥和预置的主网区块哈希逐段验证。",
    archive: "归档 ↗", height: "区块高度", latest: "最新", reload: "刷新最新高度 ↻",
    hint: "每 1,024 块归档一次，BIP34 激活高度也会单独归档。",
    hash: "你信任的区块哈希（可选）", hex: "64 位十六进制字符",
    run: "查询并验证 →", checking: "验证中…", tip: "区块哈希", utxos: "未花费输出",
    roots: "森林根数", time: "验证用时", genesis: "创世块", nearest: "使用高度",
    idle: "待验证", busy: "验证中", success: "验证通过", error: "未通过验证",
    loading: "正在读取已发布高度…",
    empty: "暂时还没有已发布的证明。",
    ready: "以下区间覆盖所选高度。可在本机验证，也可打开下方的证明和收据。",
    progress: "已验证区间", valid: "全部区间从创世块连续衔接，区块哈希与预置值一致。",
    unavailable: "无法获取最新高度，请重试或手动输入已知的归档高度。",
    badHeight: "请输入正整数区块高度。",
    gap: "该高度没有精确的历史证明，请选择已归档的高度。",
    future: "本次归档止于 BIP34 激活高度 1,034,383。",
    unlisted: "该高度超过了索引中的最新高度。可刷新索引或直接尝试验证。",
    badHash: "请输入 64 位十六进制哈希，或留空。",
    mismatch: "验证得到的区块哈希与你输入的哈希不一致。",
    network: "无法下载证明或收据，请检查归档后重试。",
    engine: "无法启动 WebAssembly 验证器，请刷新页面重试。",
    invalid: "证明、收据或检查点未通过验证。",
  },
};

export function explorerLabels(lang) {
  return Object.fromEntries(Object.entries({ ...labels[lang], ...receiptLabels[lang] }).map(([k,v]) => ["explore." + k, v]));
}

export function initExplorer(t, copyText) {
  const el = id => document.getElementById(id);
  const str = key => t("explore." + key);
  const num = n => n.toLocaleString("en-US");
  const input = el("height");
  const hash = el("trusted-hash");
  const ticket = initReceipt(str, copyText);
  el("printer-feed").onclick = () => el("lookup").requestSubmit();
  let latest = null, loading = false, worker, timer, result, failure, timings = [];
  const height = () => {
    const text = input.value.trim();
    return /^(?:\d+|\d{1,3}(?:,\d{3})+)$/.test(text) ? Number(text.replaceAll(",", "")) : 0;
  };
  const expected = () => hash.value.trim().toLowerCase();
  function problem(h) {
    if (latest === 0) return "empty";
    if (!h) return "badHeight";
    if (h > BIP34) return "future";
    if (!isCheckpoint(h)) return "gap";
    if (expected() && !/^[a-f0-9]{64}$/.test(expected())) return "badHash";
    return null;
  }
  function render() {
    const done = timings.length;
    const h = height();
    const issue = problem(h);
    const parts = !issue ? intervals(h) : [];
    const error = failure || issue;
    const phase = worker ? "busy" : result ? "success" : error && error !== "empty" && !loading ? "error" : "idle";
    el("latest").textContent = loading ? "…" : latest ? str("latest") + " " + num(latest) + " ↻" : str("reload");
    el("latest").disabled = loading;
    el("prev-height").setAttribute("aria-label", str("previous"));
    el("next-height").setAttribute("aria-label", str("next"));
    el("prev-height").disabled = latest === 0 || h <= WIDTH;
    el("next-height").disabled = latest === 0 || h >= (latest || BIP34);
    hash.placeholder = str("hex");
    el("run-check").disabled = Boolean(worker) || loading || latest === 0;
    el("run-check").textContent = str(worker ? "checking" : "run");
    el("coverage").textContent = h ? str("genesis") + " → " + num(h) : "MAINNET";
    const badge = el("check-badge");
    badge.dataset.phase = phase;
    badge.textContent = str(phase);
    el("check-message").textContent = loading ? str("loading") : worker ?
      str("progress") + " · " + done + " / " + parts.length :
      str(result ? "valid" : error || (latest && h > latest ? "unlisted" : "ready"));
    const nearest = Math.min(latest || BIP34, Math.max(WIDTH, h - h % WIDTH));
    el("nearest").hidden = !["gap", "future"].includes(issue) || loading;
    el("nearest").textContent = str("nearest") + " " + num(nearest);
    el("nearest").onclick = () => select(nearest);
    if (result) {
      el("verified-tip").textContent = result.after.block_hash;
      el("copy-tip").textContent = t("btn.copy");
      el("utxo-count").textContent = num(result.after.live_utxos);
      el("root-count").textContent = result.after.roots.length;
      el("check-time").textContent = result.elapsed + " ms";
    }
    el("proof-parts").replaceChildren(...parts.map((part, i) => {
      const row = document.createElement("li");
      const range = document.createElement(result ? "button" : "span");
      if (result) {
        range.type = "button";
        range.setAttribute("aria-controls", "verified-data");
        range.setAttribute("aria-label", str("receipt") + " " + num(part.start + 1) + "–" + num(part.end));
        range.onclick = () => ticket.select(i);
      }
      range.className = "proof-range";
      range.classList.toggle("checked", i < done);
      range.textContent = num(part.start + 1) + "–" + num(part.end);
      row.append(range);
      for (const kind of ["proof", "receipt"]) {
        const link = document.createElement("a");
        link.href = part[kind];
        link.textContent = kind + " ↗";
        link.target = "_blank";
        link.rel = "noopener";
        link.setAttribute("aria-label", kind + " " + range.textContent);
        row.append(link);
      }
      return row;
    }));
    ticket.update(loading ? [] : parts, { phase, result, failure, timings });
  }
  function stop() {
    worker?.terminate();
    worker = null;
    clearTimeout(timer);
  }
  function reset() {
    stop();
    result = failure = null;
    timings = [];
    render();
  }
  function select(h) {
    input.value = h;
    reset();
  }
  async function refresh(force = false) {
    const previous = input.value;
    loading = true;
    reset();
    try {
      const published = await latestHeight(force);
      latest = published ? Math.max(latest, published) : 0;
      if (input.value === previous) input.value = latest || "";
    } catch {
      if (latest === 0) latest = null;
      failure = "unavailable";
    } finally {
      loading = false;
      render();
    }
  }
  function fail(reason) {
    stop();
    failure = reason;
    render();
  }
  input.oninput = hash.oninput = reset;
  el("latest").onclick = () => refresh(true);
  el("prev-height").onclick = () => select(Math.min(latest || BIP34, Math.floor((height() - 1) / WIDTH) * WIDTH));
  el("next-height").onclick = () => select(Math.min(latest || BIP34, height() + WIDTH - height() % WIDTH));
  el("copy-tip").onclick = async () => {
    await copyText(result.after.block_hash);
    el("copy-tip").textContent = t("btn.copied");
    setTimeout(() => el("copy-tip").textContent = t("btn.copy"), 1400);
  };
  el("lookup").onsubmit = event => {
    event.preventDefault();
    if (loading || worker) return;
    if (problem(height())) return reset();
    result = failure = null;
    timings = [];
    try {
      const job = new Worker(new URL("./verify-worker.js", import.meta.url), { type: "module" });
      worker = job;
      job.onerror = () => { if (job === worker) fail("engine"); };
      job.onmessage = ({ data }) => {
        if (job !== worker) return;
        if (data.type === "error") return fail(data.reason);
        if (data.type === "progress") timings.push(data.ms);
        if (data.type === "verified") {
          stop();
          result = data;
          latest = Math.max(latest, height());
        }
        render();
      };
      timer = setTimeout(() => fail("network"), 120000);
      render();
      ticket.start();
      job.postMessage({ height: height(), expected: expected() });
    } catch { fail("engine"); }
  };
  refresh();
  return render;
}
