export const receiptLabels = {
  en: {
    slip: "PROOF RECEIPT", inspect: "Inspect receipts & forest", total: "LIVE UTXOs",
    proofRange: "BLOCK RANGE", duration: "TIME",
    sound: "Printer sound", checkpoint: "Checkpoint", receipt: "Interval receipt", opening: "Live at start", added: "Outputs added", spent: "Outputs spent",
    forest: "Utreexo forest", before: "Before", after: "After", leaves: "leaf positions", root: "Root",
    empty: "Empty root", genesisForest: "No leaves at genesis", details: "Receipt details",
    prevReceipt: "Previous receipt", nextReceipt: "Next receipt", readyPrint: "Ready", print: "Verify & print",
    reprint: "Verify again", retry: "Retry", copyRoot: "Copy hash", copiedRoot: "Copied", copyError: "Select hash",
    stopped: "Stopped", printed: "Verified", selectRoot: "Choose a tree to inspect its root hash",
  },
  zh: {
    slip: "区块验证凭条", inspect: "查看区间收据与森林", total: "未花费输出",
    proofRange: "区块区间", duration: "耗时",
    sound: "打印机音效", checkpoint: "检查点", receipt: "区间收据", opening: "期初未花费输出", added: "新增输出", spent: "花费输出",
    forest: "Utreexo 森林", before: "区间前", after: "区间后", leaves: "个叶子位置", root: "根",
    empty: "空根", genesisForest: "创世时森林为空", details: "收据详情",
    prevReceipt: "上一张收据", nextReceipt: "下一张收据", readyPrint: "就绪", print: "验证并打印",
    reprint: "重新验证", retry: "重试", copyRoot: "复制哈希", copiedRoot: "已复制", copyError: "请手动复制",
    stopped: "已停止", printed: "验证通过", selectRoot: "选择一棵树查看根哈希",
  },
};

const num = n => n.toLocaleString("en-US");
const signed = n => (n > 0 ? "+" : n < 0 ? "−" : "") + num(Math.abs(n));
const el = id => document.getElementById(id);

// The stump stores peaks largest first, including empty peaks after deletions.
// A tree's width counts allocated positions, not necessarily live outputs.
export function peaks(state) {
  const bits = state.num_leaves.toString(2);
  const levels = [];
  for (let i = 0; i < bits.length; i++) {
    if (bits[i] === "1") levels.push(bits.length - i - 1);
  }
  return levels.map((level, i) => ({ level, hash: state.roots[i] }));
}

// Schematic of the top two levels. Only the peak itself is in the receipt.
function treeGlyph(level, empty) {
  const y = level === 0 ? 76 : Math.max(10, 58 - level * 2.55);
  const mid = (y + 76) / 2;
  const node = (x, y) => `<circle cx="${x}" cy="${y}" r="3"/>`;
  const fork = (x, y, dx, bottom) =>
    `<path d="M${x-dx} ${bottom} L${x} ${y} L${x+dx} ${bottom}"/>` +
    node(x-dx, bottom) + node(x+dx, bottom);
  const branches = level > 1 ? fork(28, y, 13, mid) + fork(15, mid, 8, 76) + fork(41, mid, 8, 76)
    : level === 1 ? fork(28, y, 15, 76) : "";
  return `<svg viewBox="0 0 56 86" aria-hidden="true" stroke="currentColor" stroke-width="2.4" fill="var(--bg-paper)">
    ${empty ? "" : branches}
    <circle cx="28" cy="${y}" r="6.5" fill="${empty ? "none" : "var(--peak)"}"/>
  </svg>2<sup>${level}</sup>`;
}

// Code 39 digit patterns, bracketed by start/stop characters. Each character
// is nine alternating bars/spaces plus a one-module inter-character gap.
function printBarcode(height) {
  const digits = ["000110100", "100100001", "001100001", "101100000", "000110001",
    "100110000", "001110000", "000100101", "100100100", "001100100"];
  const stop = "010010100";
  const number = String(height).padStart(10, "0");
  let x = 0, path = "";
  for (const pattern of [stop, ...[...number].map(d => digits[d]), stop]) {
    for (let i = 0; i < pattern.length; i++) {
      const width = pattern[i] === "1" ? 2 : 1;
      if (i % 2 === 0) path += `M${x} 0h${width}v28h-${width}Z`;
      x += width;
    }
    x++;
  }
  el("statement-bars").firstElementChild.setAttribute("d", path);
  el("slip-number").textContent = "*" + number + "*";
}

export function initReceipt(str, copyText) {
  const printer = el("receipt"), paper = el("receipt-paper"), tape = el("tape");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const log = el("print-log"), error = el("print-error"), stamp = el("ticket-stamp");
  let parts = [], result, index = 0, side = "after", selected = 0;
  const track = tape.parentElement;
  let motion, seal, drawer, rewind, pending, copyTimer;
  const inspector = el("verified-data");
  const sound = el("printer-sound");
  let audio, motor;
  sound.hidden = !window.AudioContext;
  sound.onclick = () => {
    if (audio) {
      audio.close();
      audio = motor = null;
    } else {
      audio = new AudioContext();
      audio.resume();
    }
    sound.setAttribute("aria-pressed", Boolean(audio));
  };

  // A quiet stepper pulse train and a short mechanical clack at the cut.
  // Audio is only initialized by the user's sound toggle.
  function whirr(duration, finish) {
    if (!audio) return;
    motor?.stop();
    const seconds = duration / 1000;
    const rate = audio.sampleRate;
    const buffer = audio.createBuffer(1, Math.ceil(rate * (seconds + .08)), rate);
    const wave = buffer.getChannelData(0);
    for (let i = 0; i < wave.length; i++) {
      const t = i / rate, noise = Math.random() - .5;
      if (t < seconds) {
        const pulse = Math.exp(-115 * (t % .024));
        wave[i] = pulse * (.026 * Math.sin(2 * Math.PI * 640 * t) + .048 * noise);
      } else if (finish) {
        wave[i] = Math.exp(-62 * (t - seconds)) * (.09 * Math.sin(2 * Math.PI * 120 * t) + .12 * noise);
      }
    }
    motor = audio.createBufferSource();
    motor.buffer = buffer;
    motor.connect(audio.destination);
    motor.start();
  }

  function showRoot(trees, i) {
    selected = i;
    const tree = trees[i];
    el("root-info").hidden = !tree;
    if (!tree) return;
    const buttons = el("root-trees").querySelectorAll("button");
    buttons.forEach((button, j) => button.setAttribute("aria-pressed", j === i));
    el("root-size").textContent = str("root") + " #" + (i + 1) + " · " + num(2 ** tree.level) + " " + str("leaves");
    el("root-hash").textContent = tree.hash ?? str("empty");
    const copy = el("root-copy");
    clearTimeout(copyTimer);
    copy.hidden = !tree.hash;
    copy.textContent = str("copyRoot");
    copy.onclick = async () => {
      const hash = tree.hash;
      let message;
      try { await copyText(hash); message = "copiedRoot"; }
      catch { message = "copyError"; }
      if (el("root-hash").textContent !== hash) return;
      copy.textContent = str(message);
      copyTimer = setTimeout(() => copy.textContent = str("copyRoot"), 1400);
    };
  }

  function forest(next, i = 0) {
    side = next;
    const state = result.receipts[index][side], trees = peaks(state);
    for (const key of ["before", "after"]) el("forest-" + key).setAttribute("aria-pressed", key === side);
    el("forest-counts").textContent = num(state.num_leaves) + " " + str("leaves") + " · " + str("roots") + " " + trees.length;
    const plot = el("root-trees");
    plot.setAttribute("aria-label", str("selectRoot"));
    plot.replaceChildren(...trees.map(({ level, hash }, j) => {
      const button = document.createElement("button");
      button.type = "button";
      button.title = str("root") + " #" + (j + 1) + " · " + num(2 ** level) + " " + str("leaves");
      button.setAttribute("aria-label", button.title);
      button.innerHTML = treeGlyph(level, hash === null);
      button.onclick = () => showRoot(trees, j);
      return button;
    }));
    if (!trees.length) plot.textContent = str("genesisForest");
    showRoot(trees, i);
  }

  function draw() {
    const r = result.receipts[index], { before, after } = r;
    el("ticket-height").textContent = num(before.height) + " → " + num(after.height);
    el("receipt-index").textContent = (index + 1) + " / " + parts.length;
    el("receipt-prev").disabled = index === 0;
    el("receipt-next").disabled = index === parts.length - 1;
    el("receipt-prev").setAttribute("aria-label", str("prevReceipt"));
    el("receipt-next").setAttribute("aria-label", str("nextReceipt"));
    const added = after.num_leaves - before.num_leaves;
    const net = after.live_utxos - before.live_utxos;
    const spent = added - net;
    el("receipt-open").textContent = num(before.live_utxos);
    el("receipt-balance").textContent = num(after.live_utxos);
    el("receipt-added").textContent = signed(added);
    el("receipt-spent").textContent = signed(-spent);
    forest(side, selected);
    el("receipt-json").href = parts[index].receipt;
    el("statement-id").textContent = r.statement.slice(0, 10) + "…";
    const fields = { "before.block_hash": before.block_hash, "after.block_hash": after.block_hash,
      "chain.genesis": r.chain.genesis, "chain.bip34_height": r.chain.bip34_height,
      bip30_safe_until: r.bip30_safe_until, statement: r.statement };
    el("receipt-fields").querySelector("dl").replaceChildren(...Object.entries(fields).flatMap(([key, value]) => {
      const dt = document.createElement("dt"), dd = document.createElement("dd");
      dt.textContent = key;
      dd.textContent = value;
      return [dt, dd];
    }));
    for (const row of log.children) row.setAttribute("aria-current", Number(row.dataset.index) === index);
    document.querySelectorAll("#proof-parts button").forEach((button, i) => button.setAttribute("aria-pressed", i === index));
  }

  function reveal() {
    printer.scrollIntoView({ block: "start", behavior: reduced.matches ? "instant" : "smooth" });
  }
  function select(i, scroll = true) {
    if (!result || !parts[i]) return;
    index = i;
    side = "after";
    selected = 0;
    draw();
    if (scroll) {
      drawer?.cancel();
      inspector.open = true;
      inspector.scrollIntoView({ block: "nearest", behavior: reduced.matches ? "instant" : "smooth" });
    }
  }
  el("receipt-prev").onclick = () => select(index - 1, false);
  el("receipt-next").onclick = () => select(index + 1, false);
  el("forest-before").onclick = () => forest("before");
  el("forest-after").onclick = () => forest("after");

  // The paper is bottom-aligned inside the slot. Animating just the exposed
  // height moves the ink and the rest of the page together, including when
  // another proof finishes mid-feed. Let normal layout take over at the end.
  function feed(from, finish) {
    const to = tape.getBoundingClientRect().height;
    const travel = to - from;
    if (travel <= 0 || reduced.matches || !track.animate) return;
    motion?.cancel();
    const duration = Math.min(2300, 90 + travel * 2.8);
    whirr(duration, finish);
    motion = track.animate([{ height: from + "px" }, { height: to + "px" }],
      { duration, easing: "cubic-bezier(.28,.29,.67,.97)" });
    if (finish) {
      const gap = parseFloat(getComputedStyle(inspector).marginTop);
      const space = inspector.getBoundingClientRect().height + gap;
      drawer = inspector.animate([
        { marginBottom: -space + "px", opacity: 0 },
        { marginBottom: "0px", opacity: 1 },
      ], { delay: duration, duration: 250, easing: "ease-out", fill: "backwards" });
      seal = stamp.animate([
        { opacity: 0, transform: "rotate(-26deg) scale(1.75)" },
        { opacity: 1, transform: "rotate(-12deg) scale(.93)", offset: .72 },
        { opacity: 1, transform: "rotate(-14deg) scale(1)" },
      ], { delay: duration, duration: 240, fill: "backwards" });
    }
  }

  // Retain the previous roll until it has cleared the slot. Verification
  // continues in parallel, with the next print picking up its latest state.
  function retract() {
    const from = track.getBoundingClientRect().height;
    const duration = Math.min(1050, 150 + from * 1.2);
    motion?.cancel();
    seal?.cancel();
    motor?.stop();
    if (!inspector.hidden) {
      const space = inspector.getBoundingClientRect().height + parseFloat(getComputedStyle(inspector).marginTop);
      drawer = inspector.animate([{ marginBottom: -space + "px", opacity: 0 }],
        { duration: 260, easing: "ease-out", fill: "forwards" });
    }
    tape.inert = inspector.inert = true;
    rewind = track.animate([{ height: from + "px" }, { height: "0px" }],
      { duration, easing: "cubic-bezier(.26,.22,.65,.96)", fill: "forwards" });
    rewind.onfinish = () => {
      const { intervals, state } = pending;
      clearRewind();
      update(intervals, state, true);
    };
  }

  function clearRewind() {
    rewind.onfinish = null;
    rewind.cancel();
    rewind = pending = null;
    tape.inert = inspector.inert = false;
  }

  function update(intervals, state, resumed = false) {
    const { phase, result: verified, failure, timings } = state;
    const prior = printer.dataset.phase;
    const reprint = phase === "busy" && (prior === "success" || prior === "error");
    if (phase === "idle" || !intervals.length || failure === "unavailable") {
      if (rewind) clearRewind();
    } else if (rewind || (reprint && !reduced.matches && track.animate)) {
      pending = { intervals, state };
      if (!rewind) {
        el("printer-feed").disabled = true;
        el("printer-feed").textContent = str("checking");
        el("printer-status").textContent = str("busy");
        printer.dataset.phase = "busy";
        retract();
      }
      return;
    }
    const done = timings.length;
    const starting = resumed || (phase === "busy" && prior !== "busy");
    const previous = resumed ? 0 : track.getBoundingClientRect().height;
    const prevCount = log.childElementCount;
    const failed = failure && error.hidden;
    sound.title = str("sound");
    sound.setAttribute("aria-label", sound.title);
    parts = intervals;
    const fresh = verified && verified !== result;
    result = verified;
    printer.hidden = !parts.length || failure === "unavailable";
    const idle = phase === "idle" || printer.hidden;
    if (idle || starting) {
      drawer?.cancel();
      motion?.cancel();
      seal?.cancel();
      motor?.stop();
      log.replaceChildren();
      error.hidden = true;
      inspector.open = false;
      el("receipt-fields").open = false;
    }
    inspector.hidden = paper.hidden = !result;
    if (printer.hidden) return;
    printer.dataset.phase = phase;
    const feedButton = el("printer-feed");
    feedButton.disabled = phase === "busy";
    feedButton.textContent = str(result ? "reprint" : failure ? "retry" : phase === "busy" ? "checking" : "print");
    const height = parts.at(-1).end;
    if (printer.dataset.height !== String(height)) {
      printBarcode(height);
      printer.dataset.height = height;
    }
    el("print-target").textContent = "#" + num(height);
    el("printer-status").textContent = phase === "busy" ? done + " / " + parts.length :
      str(result ? "printed" : failure ? "stopped" : "readyPrint");
    while (log.childElementCount < done) {
      const i = log.childElementCount, part = parts[i];
      const row = document.createElement("button");
      row.dataset.index = i;
      row.type = "button";
      row.setAttribute("aria-controls", "verified-data");
      const range = document.createElement("span");
      range.textContent = num(part.start + 1) + "–" + num(part.end);
      const time = document.createElement("span");
      time.textContent = timings[i] + " ms";
      row.append(String(i + 1).padStart(2, "0"), range, time);
      row.onclick = () => select(i);
      log.prepend(row);
    }
    for (const row of log.children) row.disabled = !result;
    if (failure) {
      error.hidden = false;
      const part = parts[done];
      error.textContent = (part ? num(part.start + 1) + "–" + num(part.end) + " · " : "") + str(failure);
    }
    if (result) {
      stamp.querySelector("strong").textContent = str("printed");
      el("verified-at").textContent = str("checkpoint") + " #" + num(result.after.height);
      const hash = result.after.block_hash;
      el("short-tip").textContent = hash.slice(0, 6) + "…" + hash.slice(-6);
      el("short-tip").title = hash;
      // All intervals connect back to the empty genesis stump.
      el("print-added").textContent = signed(result.after.num_leaves);
      el("print-spent").textContent = signed(result.after.live_utxos - result.after.num_leaves);
    }
    if (fresh) {
      const now = new Date();
      el("print-time").dateTime = now.toISOString();
      el("print-time").textContent = now.toISOString().slice(0, 19).replace("T", " ") + " UTC";
      select(parts.length - 1, false);
    } else if (result) draw();
    if (starting || fresh || failed || done > prevCount) feed(previous, fresh);
  }
  return { update, select, start: reveal };
}
