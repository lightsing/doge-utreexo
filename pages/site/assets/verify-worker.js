import { intervals, readBytes } from "./archive.js";

// No file system or environment is exposed to the WASI verifier.
async function createVerifier() {
  let wasm;
  const imports = {
    environ_get: () => 0,
    environ_sizes_get(count, size) {
      const view = new DataView(wasm.memory.buffer);
      view.setUint32(count, 0, true);
      view.setUint32(size, 0, true);
      return 0;
    },
    fd_write: () => 8, // EBADF
    proc_exit: () => { throw new Error("Verifier exited"); },
  };
  const response = await fetch(new URL("./verify-v1.wasm", import.meta.url));
  if (!response.ok) throw new Error("Missing verifier");
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), { wasi_snapshot_preview1: imports });
  wasm = instance.exports;
  return wasm;
}

self.onmessage = async ({ data: { height, expected } }) => {
  let failure = "engine";
  try {
    const verifier = await createVerifier();
    const parts = intervals(height);
    const receipts = [];
    let elapsed = 0;
    for (const [index, part] of parts.entries()) {
      failure = "network";
      const [receipt, proof] = await Promise.all([
        readBytes(part.receipt, 65536), readBytes(part.proof, 448 * 1024),
      ]);
      failure = "invalid";
      const start = performance.now();
      const ptr = verifier.input();
      const buffer = new Uint8Array(verifier.memory.buffer, ptr, receipt.length + proof.length);
      buffer.set(receipt);
      buffer.set(proof, receipt.length);
      if (verifier.verify_next(part.start, part.end, receipt.length, buffer.length) !== 1) {
        throw new Error("Verification failed");
      }
      // Difference rounded totals so the printed rows sum to the final time.
      const previous = Math.round(elapsed);
      elapsed += performance.now() - start;
      receipts.push(JSON.parse(new TextDecoder().decode(receipt)));
      self.postMessage({ type: "progress", done: index + 1, ms: Math.round(elapsed) - previous });
    }
    const after = receipts.at(-1).after;
    if (expected && after.block_hash !== expected) {
      self.postMessage({ type: "error", reason: "mismatch" });
      return;
    }
    self.postMessage({ type: "verified", after, receipts, elapsed: Math.round(elapsed) });
  } catch {
    self.postMessage({ type: "error", reason: failure });
  }
};
