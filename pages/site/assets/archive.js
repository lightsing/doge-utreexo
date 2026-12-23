// Intervals are (start, end]. Match the native archive's largest-first cover.
const BASE = "https://raw.githubusercontent.com/lightsing/doge-utreexo-proofs/guest-v1/mainnet";
export const WIDTH = 1024;
export const BIP34 = 1034383;

export function isCheckpoint(height) {
  return Number.isSafeInteger(height) && height > 0 && height <= BIP34 &&
    (height % WIDTH === 0 || height === BIP34);
}

export function intervals(height) {
  if (!isCheckpoint(height)) throw new RangeError("Not an archived checkpoint");
  const pad = n => String(n).padStart(10, "0");
  const parts = [];
  for (let start = 0; start < height;) {
    const left = height - start;
    const end = left < WIDTH ? height : start + 2 ** Math.floor(Math.log2(left));
    const path = BASE + "/tree/" + pad(start) + "-" + pad(end);
    parts.push({ start, end, proof: path + "/final.proof", receipt: path + "/final.receipt.json" });
    start = end;
  }
  return parts;
}

export async function readBytes(url, limit, headers, allowMissing = false) {
  const response = await fetch(url, { headers, credentials: "omit", cache: "no-cache", signal: AbortSignal.timeout(30000) });
  if (allowMissing && response.status === 404) return null;
  if (!response.ok) throw new Error("Unavailable");
  const reader = response.body.getReader();
  const buffer = new Uint8Array(limit);
  let used = 0;
  while (true) {
    const { value, done } = await reader.read();
    if (done) return buffer.subarray(0, used);
    if (value.length > limit - used) {
      await reader.cancel();
      throw new Error("Oversize response");
    }
    buffer.set(value, used);
    used += value.length;
  }
}

export async function latestHeight(force = false) {
  // Manual refresh uses the contents API when the raw CDN still serves an
  // older tip. Fall back to the public file if the API is rate limited.
  const raw = () => readBytes(BASE + "/latest.json", 4096, undefined, true);
  const bytes = force ? await readBytes(
    "https://api.github.com/repos/lightsing/doge-utreexo-proofs/contents/mainnet/latest.json?ref=guest-v1",
    4096, { Accept: "application/vnd.github.raw+json" },
  ).catch(raw) : await raw();
  if (bytes === null) return 0;
  const tip = JSON.parse(new TextDecoder().decode(bytes));
  if (tip.guest !== "guest-v1" || tip.network !== "mainnet" || tip.leaf_blocks !== WIDTH ||
      !isCheckpoint(tip.height)) throw new Error("Unexpected archive");
  // Discovery only. The module holds independently sourced checkpoint hashes.
  return tip.height;
}
