// Use the public archive or a local clone supplied in PROOF_ARCHIVE.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { BIP34, isCheckpoint, intervals, latestHeight } from "../site/assets/archive.js";
import { peaks } from "../site/assets/receipt.js";

test("receipt forest keeps largest peaks first, including empty and single-leaf peaks", () => {
  assert.deepEqual(peaks({ num_leaves: 0, roots: [] }), []);
  assert.deepEqual(peaks({ num_leaves: 13, roots: ["a", null, "b"] }), [
    { level: 3, hash: "a" }, { level: 2, hash: null }, { level: 0, hash: "b" },
  ]);
});

test("archive prefixes have no overlaps or gaps, including the final tail", () => {
  assert.deepEqual(intervals(7168).map(p => p.end), [4096, 6144, 7168]);
  assert.equal(intervals(BIP34).at(-1).start, 1034240);
  for (const h of [0, -1024, 1023, 1025, 1034384, 1.25, Infinity]) {
    assert.equal(isCheckpoint(h), false);
    assert.throws(() => intervals(h), RangeError);
  }
  for (let h = 1024; h < BIP34; h += 1024) {
    let last = 0;
    for (const { start, end } of intervals(h)) {
      assert.equal(start, last);
      assert.equal(start % (end - start), 0);
      assert.ok(Number.isInteger(Math.log2(end - start)));
      last = end;
    }
    assert.equal(last, h);
  }
});

test("manual refresh bypasses cached tips and rejects incompatible archives", async () => {
  const requests = [];
  const original = globalThis.fetch;
  const metadata = { guest: "guest-v1", network: "mainnet", leaf_blocks: 1024, height: 10240 };
  globalThis.fetch = async url => {
    requests.push(url);
    if (requests.length === 3) return new Response(null, { status: 403 });
    return Response.json(metadata);
  };
  try {
    assert.equal(await latestHeight(), 10240);
    metadata.height = 11264;
    assert.equal(await latestHeight(true), 11264);
    assert.notEqual(requests[0], requests[1]);
    assert.equal(await latestHeight(true), 11264);
    assert.equal(requests[3], requests[0]);
    metadata.network = "testnet";
    await assert.rejects(latestHeight(), /Unexpected archive/);
    metadata.network = "mainnet";
    metadata.height = 10241;
    await assert.rejects(latestHeight(), /Unexpected archive/);
  } finally {
    globalThis.fetch = original;
  }
});

test("only a missing index means no checkpoints have been published", async () => {
  const original = globalThis.fetch;
  try {
    globalThis.fetch = async () => new Response(null, { status: 404 });
    assert.equal(await latestHeight(), 0);
    assert.equal(await latestHeight(true), 0);
    globalThis.fetch = async () => new Response(null, { status: 503 });
    await assert.rejects(latestHeight(), /Unavailable/);
  } finally {
    globalThis.fetch = original;
  }
});

test("the shipped verifier embeds the guest v1 key", async () => {
  const module = await readFile(new URL("../site/assets/verify-v1.wasm", import.meta.url));
  const key = await readFile(new URL("./guest-v1.vk", import.meta.url));
  assert.ok(WebAssembly.validate(module));
  assert.ok(module.includes(key));
});

test("the shipped worker accepts a real prefix and rejects altered data", async t => {
  if (!process.env.PROOF_ARCHIVE && await latestHeight() < 10240) {
    return t.skip("Requires a published prefix through 10,240");
  }
  const replies = [];
  const original = globalThis.fetch;
  const fixtures = new Map();
  globalThis.self = { postMessage: m => replies.push(m) };
  const tip = "e9fd0dbd343a1343ed053791fbd6965a7dd5a05a404ac55383897484d79f79e7";
  const parts = intervals(10240);
  for (const { proof, receipt } of parts) {
    for (const url of [proof, receipt]) {
      if (process.env.PROOF_ARCHIVE) {
        fixtures.set(url, await readFile(join(process.env.PROOF_ARCHIVE, url.split("/guest-v1/")[1])));
      } else {
        const res = await original(url);
        assert.ok(res.ok, url);
        fixtures.set(url, Buffer.from(await res.arrayBuffer()));
      }
    }
  }
  let change;
  globalThis.fetch = async url => {
    if (url.protocol === "file:") return new Response(await readFile(url));
    const data = Buffer.from(fixtures.get(url));
    if (change === "proof" && url === parts[1].proof) data[820] ^= 1;
    if (change === "receipt" && url === parts[0].receipt) {
      const receipt = JSON.parse(data);
      receipt.after.live_utxos--;
      return Response.json(receipt);
    }
    if (change === "trailing" && url === parts[0].proof) return new Response(Buffer.concat([data, Buffer.of(0)]));
    if (change === "missing" && url === parts[1].proof) return new Response(null, { status: 404 });
    if (change === "wrongRange" && url === parts[1].proof) return new Response(fixtures.get(parts[0].proof));
    return new Response(data);
  };
  try {
    await import("../site/assets/verify-worker.js");
    async function run(mode, expected = "") {
      change = mode;
      replies.length = 0;
      await self.onmessage({ data: { height: 10240, expected } });
      return replies.at(-1);
    }
    const verified = await run("valid", tip);
    assert.equal(verified.after.block_hash, tip);
    assert.deepEqual(verified.receipts, parts.map(p => JSON.parse(fixtures.get(p.receipt))));
    assert.deepEqual(verified.receipts.at(-1).after, verified.after);
    assert.ok(replies.slice(0, -1).every(r => Number.isFinite(r.ms) && r.ms >= 0 && !r.receipts));
    assert.equal(replies.slice(0, -1).reduce((sum, r) => sum + r.ms, 0), verified.elapsed);
    assert.deepEqual(replies.map(r => r.type), ["progress", "progress", "verified"]);
    for (const mode of ["proof", "receipt", "trailing", "wrongRange"]) {
      assert.equal((await run(mode)).reason, "invalid", mode);
      assert.ok(replies.every(r => !r.receipts), mode);
    }
    assert.equal((await run("valid", "0".repeat(64))).reason, "mismatch");
    assert.ok(replies.every(r => !r.receipts));
    assert.equal((await run("missing")).reason, "network");
    assert.ok(replies.every(r => !r.receipts));
  } finally {
    globalThis.fetch = original;
    delete globalThis.self;
  }
});
