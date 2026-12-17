"""Independent Utreexo replay of the public mainnet fixture or a pinned prefix.

Leaves have stable append ordinals. A spend clears its slot. Rebuilding all
peaks from the slots provides an independent check of incremental updates.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import struct
import sys

from core_blocks import GENESIS, HEIGHT, PREFIXES

TIPS = {
    1: "82bc68038f6034c0596b6e313729793a887fded6e92a31fbdf70863f89d9bea2",
    2: "ea5380659e02a68c073369e502125c634b2fb0aaf351b9360c673368c4f20c96",
    4: "df363f95151d8c38b1cf0ee8375d571c9a869d9e37489ba058982ace19bcdee4",
    168: "7b1768277085d9bfe7e7aacd40f7bc3ecdb03c45114579ef009990d22f332095",
    **PREFIXES,
}
FIXTURE = Path(__file__).resolve().parents[1] / "fixtures/mainnet-0-168.bin"


def sha(data):
    return hashlib.sha256(data).digest()


def sha256d(data):
    return sha(sha(data))


def varint(number):
    """Unsigned LEB128 used by postcard for heights, counts and lengths."""
    buf = bytearray()
    while number >= 128:
        buf.append(128 | (number & 127))
        number >>= 7
    return bytes(buf) + bytes([number])


def blob(data):
    return varint(len(data)) + data


def compact(reader):
    byte = reader.read(1)
    if not byte:
        raise ValueError("missing CompactSize")
    n = byte[0]
    if n < 253:
        return n
    width = {253: 2, 254: 4, 255: 8}[n]
    encoded = reader.read(width)
    value = int.from_bytes(encoded, "little")
    if len(encoded) != width or value < {2: 253, 4: 65536, 8: 1 << 32}[width] or value > 8_000_000:
        raise ValueError("invalid CompactSize")
    return value


def skip_auxpow(reader):
    """Parse only the fields needed to locate the Dogecoin transaction vector."""
    def skip(n):
        if len(reader.read(n)) != n:
            raise ValueError("truncated AuxPoW")

    skip(4)
    count = compact(reader)
    witness = count == 0
    if witness:
        if reader.read(1) != b"\x01":
            raise ValueError("unknown parent coinbase flags")
        count = compact(reader)
    if count != 1 or reader.read(36) != bytes(32) + b"\xff" * 4:
        raise ValueError("missing parent coinbase")
    skip(compact(reader) + 4)
    for _ in range(compact(reader)):
        skip(8)
        skip(compact(reader))
    if witness:
        for _ in range(compact(reader)):
            skip(compact(reader))
    skip(4 + 32)
    for _ in range(2):
        skip(compact(reader) * 32 + 4)
    skip(80)


def transaction(reader):
    begin = reader.tell()
    reader.read(4)
    inputs = []
    first_script = None
    for _ in range(compact(reader)):
        inputs.append(struct.unpack("<32sI", reader.read(36)))
        script = reader.read(compact(reader))
        if first_script is None:
            first_script = script
        reader.read(4)
    outputs = []
    for _ in range(compact(reader)):
        pos = reader.tell()
        reader.read(8)
        script = reader.read(compact(reader))
        output = reader.getvalue()[pos:reader.tell()]
        outputs.append(None if script.startswith(b"\x6a") or len(script) > 10_000 else output)
    reader.read(4)
    return sha256d(reader.getvalue()[begin:reader.tell()]), inputs, outputs, first_script


def merkle(ids):
    if not ids:
        raise ValueError("missing transactions")
    while len(ids) > 1:
        if any(a == b for a, b in zip(ids[::2], ids[1::2])):
            raise ValueError("duplicate siblings")
        if len(ids) % 2:
            ids.append(ids[-1])
        ids = [sha256d(a + b) for a, b in zip(ids[::2], ids[1::2])]
    return ids[0]


def combine(left, right):
    if left is None:
        return right
    if right is None:
        return left
    return hashlib.new("sha512_256", left + right).digest()


def peaks(slots):
    start = 0
    while start < len(slots):
        width = 1 << ((len(slots) - start).bit_length() - 1)
        tree = slots[start:start + width]
        while len(tree) > 1:
            tree = [combine(a, b) for a, b in zip(tree[::2], tree[1::2])]
        yield tree[0].hex() if tree[0] is not None else None
        start += width


def encode_state(state):
    return (varint(state["height"]) + bytes.fromhex(state["block_hash"])
            + varint(state["num_leaves"]) + varint(state["live_utxos"])
            + varint(len(state["roots"])) + b"".join(
                b"\x00" if root is None else b"\x01" + bytes.fromhex(root)
                for root in state["roots"]))


def receipt(data):
    chain = data["chain"]
    return (bytes.fromhex(chain["genesis"]) + varint(chain["bip34_height"])
            + encode_state(data["before"]) + encode_state(data["after"])
            + varint(data["bip30_safe_until"]))


def bip30_bound(script, bip34_height=HEIGHT):
    if script and 0x51 <= script[0] <= 0x60:
        h = script[0] - 0x50
        if h > bip34_height:
            return h
    elif script and 1 <= script[0] <= 4:
        n = script[0]
        h = int.from_bytes(script[1:n + 1], "little", signed=True)
        if len(script) > n and h > max(16, bip34_height) and (h.bit_length() + 8) // 8 == n:
            return h
    return 1 << 31


def coinbase_bound(script, height, bip34_height):
    if height < bip34_height:
        return bip30_bound(script, bip34_height)
    # Construct Core's CScript() << nHeight independently of the guest parser.
    if height <= 16:
        prefix = bytes([0x50 + height])
    else:
        width = (height.bit_length() + 8) // 8
        prefix = bytes([width]) + height.to_bytes(width, "little", signed=True)
    if not script.startswith(prefix):
        raise ValueError("bad coinbase height")
    return 1 << 31


def replay(stream, height, bip34_height=HEIGHT, *, genesis=GENESIS[::-1], tip=None):
    """Check an archive against display-order genesis bytes and a hex tip."""
    if tip is None:
        tip = TIPS[height]
    if not 0 <= bip34_height < 1 << 31:
        raise ValueError("invalid activation height")
    bound = 1 << 31
    slots, live, prev = [], {}, bytes(32)
    for h in range(height + 1):
        number, length = struct.unpack("<II", stream.read(8))
        if not 81 <= length <= 8_000_000:
            raise ValueError("invalid block size")
        block = io.BytesIO(stream.read(length))
        if len(block.getvalue()) != length:
            raise ValueError("truncated block")
        header = block.read(80)
        if number != h or header[4:36] != prev:
            raise ValueError("wrong parent or height")
        prev = sha256d(header)
        if h == 0 and prev[::-1] != genesis:
            raise ValueError("wrong genesis")
        if header[1] & 1:
            skip_auxpow(block)
        transactions = [transaction(block) for _ in range(compact(block))]
        if merkle([tx[0] for tx in transactions]) != header[36:68] or block.read():
            raise ValueError("wrong transaction commitment or unexpected body")
        if h == 0:
            continue
        bound = min(bound, coinbase_bound(transactions[0][3], h, bip34_height))
        created = {}
        for i, (txid, inputs, outputs, _) in enumerate(transactions):
            if i:
                for key in inputs:
                    if key in created:
                        del created[key]
                    else:
                        slots[live.pop(key)] = None
            for vout, output in enumerate(outputs):
                if output is not None:
                    preimage = txid + struct.pack("<IIB", vout, h, i == 0) + output
                    created[txid, vout] = sha(b"doge-coin/v1" + preimage)
        for key, leaf in created.items():
            live[key] = len(slots)
            slots.append(leaf)
    if height >= bound:
        raise ValueError("expired BIP30 bound")
    if prev[::-1].hex() != tip:
        raise ValueError("wrong prefix tip")
    data = {
        "chain": dict(genesis=genesis.hex(), bip34_height=bip34_height),
        "before": dict(height=0, block_hash=genesis.hex(), num_leaves=0, live_utxos=0, roots=[]),
        "after": dict(height=height, block_hash=prev[::-1].hex(), num_leaves=len(slots),
                      live_utxos=len(live), roots=list(peaks(slots))),
        "bip30_safe_until": bound,
    }
    data["statement"] = sha(blob(b"dogecoin/utreexo/v1") + receipt(data)).hex()
    return data


def reference(height=168):
    raw = FIXTURE.read_bytes()
    if sha(raw).hex() != "a7a32f14fd7d47d91ea3b77f49b4839b843ae3523250c36fee7f4a3a820aa0c2":
        raise ValueError("wrong mainnet fixture")
    return replay(io.BytesIO(raw), height)


def check(expected, verified, receipt_doc):
    """Check the state, exact receipt document, statement and public seal."""
    if receipt_doc != expected or any(verified.get(k) != v for k, v in expected.items()):
        raise ValueError("reference receipt or statement mismatch")
    seal = sha(blob(b"dogecoin/recursive-utreexo/v1") + bytes.fromhex(verified["program_postcard"])
               + bytes.fromhex(expected["statement"]))
    if seal.hex() != verified["seal"]:
        raise ValueError("public seal mismatch")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", type=int, choices=tuple(PREFIXES), help="read a pinned prefix from stdin")
    parser.add_argument("--check", nargs=2, type=Path, metavar=("VERIFIED_JSON", "RECEIPT_JSON"))
    opts = parser.parse_args()
    result = replay(sys.stdin.buffer, opts.prefix) if opts.prefix else reference()
    if opts.check:
        sidecar, receipt_path = opts.check
        check(result, json.loads(sidecar.read_text()), json.loads(receipt_path.read_text()))
    print(json.dumps(result, indent=2))
