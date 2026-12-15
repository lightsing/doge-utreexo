#!/usr/bin/env python3
"""Read mainnet blk*.dat files and stream one hash-selected chain to stdout."""
import argparse
import hashlib
import mmap
from pathlib import Path
import struct
import sys

MAGIC = bytes.fromhex("c0c0c0c0")
GENESIS = bytes.fromhex("1a91e3dace36e2be3bf030a65679fe821aa1d6ef92e7c9902eb318182c355691")[::-1]
HEIGHT = 1_034_383
ANCHOR = "251f53c3e66f122347b7667c45aaadfffb52c2a05b8c80edcce68450b639f7f6"
PREFIXES = {
    10_000: "df22f3865880940c9435f778887c2206cb43f93c0f70ebc9bb0ccc8cf994c631",
    43_000: "50f5b8e7db8ca35f46fb1ff0dd413a5f20b9de636a499a9622508a1fe5e8960a",
    104_679: "35eb87ae90d44b98898fec8c39577b76cb1eb08e1261cfc10706c8ce9a1d01cf",
    145_000: "cc47cae70d7c5c92828d3214a266331dde59087d4a39071fa76ddfff9b7bde72",
    371_337: "60323982f9c5ff1b5a954eac9dc1269352835f47c2c5222691d80f0d50dcf053",
    450_000: "d279277f8f846a224d776450aa04da3cf978991a182c6f3075db4c48b173bbd7",
    771_275: "1b7d789ed82cbdc640952e7e7a54966c6488a32eaad54fc39dff83f310dbaaed",
    1_000_000: "6aae55bea74235f0c80bd066349d4440c31f2d0f27d54265ecd484d8c1d11b47",
    HEIGHT: ANCHOR,
}


def block_id(header):
    return hashlib.sha256(hashlib.sha256(header).digest()).digest()


def records(path):
    if not path.stat().st_size:
        return
    with path.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as data:
        offset = 0
        while offset + 8 <= len(data):
            magic, length = struct.unpack_from("<4sI", data, offset)
            if magic == b"\0" * 4:
                break  # Core preallocates the tail.
            if magic != MAGIC or not 81 <= length <= 8_000_000:
                raise ValueError(f"invalid mainnet record at {path.name}+{offset}")
            offset += 8
            if offset + length > len(data):
                break  # Incomplete record, cannot be used to satisfy the target.
            header = data[offset:offset + 80]
            yield block_id(header), (header[4:36], path, offset, length)
            offset += length


def chain(directory, height, display_tip):
    """Walk backwards from the requested checkpoint, ignoring unrelated branches."""
    expected = bytes.fromhex(display_tip)[::-1]
    if not 0 <= height <= 0xffffffff or len(expected) != 32:
        raise ValueError("invalid height or tip")
    index = {}
    selected = []
    for path in sorted(directory.glob("blk[0-9][0-9][0-9][0-9][0-9].dat")):
        for digest, record in records(path):
            index[digest] = record
            while expected in index:
                record = index.pop(expected)
                selected.append((expected, *record[1:]))
                if len(selected) == height + 1:
                    if expected != GENESIS or record[0] != bytes(32):
                        raise ValueError("height does not end at mainnet genesis")
                    return selected[::-1]
                if expected == GENESIS:
                    raise ValueError("tip is below the requested height")
                expected = record[0]
    raise ValueError(f"missing block at {height - len(selected)} with id {expected[::-1].hex()}")


def write_chain(records, out):
    stream = None
    try:
        for height, (digest, path, offset, length) in enumerate(records):
            if stream is None or stream.name != str(path):
                if stream:
                    stream.close()
                stream = path.open("rb")
            stream.seek(offset)
            raw = stream.read(length)
            if len(raw) != length or block_id(raw[:80]) != digest:
                raise ValueError(f"file changed while reading height {height}")
            out.write(struct.pack("<II", height, length))
            out.write(raw)
    finally:
        if stream:
            stream.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("blocks", type=Path, help="Dogecoin Core mainnet blocks directory")
    parser.add_argument("--height", type=int, help="override the bootstrap height for prefix replay")
    parser.add_argument("--tip", help="required display-order hash for an overridden height")
    args = parser.parse_args()
    if (args.height is None) != (args.tip is None):
        parser.error("supply --height and --tip together")
    if sys.stdout.isatty():
        parser.error("pipe output into the replay tool or redirect it to a new binary file")
    height, tip = (HEIGHT, ANCHOR) if args.height is None else (args.height, args.tip)
    selected = chain(args.blocks, height, tip)
    print(f"Streaming mainnet genesis through {height} ({tip})", file=sys.stderr)
    write_chain(selected, sys.stdout.buffer)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as error:
        sys.exit(str(error))
