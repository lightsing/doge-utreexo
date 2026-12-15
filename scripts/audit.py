"""Audit Dogecoin Core's activation parameters against rdoge header chains."""
import argparse
import hashlib
import io
import lzma
from pathlib import Path
import re
import struct
from urllib.request import urlopen

from core_blocks import PREFIXES
from reference import skip_auxpow

REV = "e0a1c157791544e818c901bd9341896965afbf9d"
ASSET = "192254e0649e9f55304d1701143b33e859f6b4092217554e1d7b2561867bfa70"
GENESIS_ASSET = "d251e530d9e55c111f5766713d51f2002b84d14aff1eb24e1be8146b7dd5f883"
START, END = 1_000_000, 1_250_000
FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def check(ok, msg):
    if not ok:
        raise ValueError(msg)


def source(name):
    url = f"https://raw.githubusercontent.com/dogecoin/dogecoin/{REV}/src/{name}.cpp"
    with urlopen(url, timeout=45) as response:
        return response.read().decode()


def headers(path, digest, first, last):
    with path.open("rb") as f:
        sha = hashlib.sha256()
        while data := f.read(1024 * 1024):
            sha.update(data)
        check(sha.hexdigest() == digest, f"wrong rdoge release file {path.name}")
    with lzma.open(path) as f:
        for h in range(first, last + 1):
            n, length = struct.unpack("<II", f.read(8))
            check(h == n and 80 <= length <= 4_100_000, h)
            raw = f.read(length)
            check(len(raw) == length, h)
            payload = io.BytesIO(raw[80:])
            if raw[1] & 1:
                skip_auxpow(payload)
            check(not payload.read(), f"wrong header framing at {h}")
            yield h, raw[:80]


def fixture_headers():
    result = {}
    with (FIXTURES / "mainnet-0-168.bin").open("rb") as f:
        for h in range(169):
            n, length = struct.unpack("<II", f.read(8))
            check(h == n and length >= 80, h)
            result[h] = f.read(length)[:80]
        check(not f.read(1), "unexpected fixture tail")
    return result


def main(path, genesis):
    params = source("chainparams")
    validation = source("validation")
    activation = int(re.search(r"consensus.BIP34Height = (\d+);", params)[1])
    expected = re.search(r'consensus.BIP34Hash = uint256S\("0x(\w+)"', params)[1]
    check(activation == 1_034_383, "unexpected mainnet height")
    for snippet in ["nHeight >= consensusParams.BIP34Height",
                    "pprev->GetAncestor(chainparams.GetConsensus(0).BIP34Height)",
                    "!pindexBIP34height || !(pindexBIP34height->GetBlockHash() == chainparams.GetConsensus(0).BIP34Hash)"]:
        check(snippet in validation, snippet)
    section = params.split("checkpointData = (CCheckpointData) {", 1)[1].split("};", 1)[0]
    anchors = {int(h): v for h, v in re.findall(r'\(\s*(\d+), uint256S\("0x(\w+)"', section)}
    check({0, START, END}.issubset(anchors), "missing Core checkpoints")
    chunks = [(path, ASSET, START, END)]
    prev, matches, checked, auxiliary = None, [], [], 0
    examples = fixture_headers()
    if genesis:
        chunks.insert(0, (genesis, GENESIS_ASSET, 0, START - 1))
        prev = bytes(32)
    for chunk in chunks:
        for h, header in headers(*chunk):
            check(prev is None or header[4:36] == prev, f"broken link {h}")
            auxiliary += header[1] & 1
            prev = hashlib.sha256(hashlib.sha256(header).digest()).digest()
            block = prev[::-1].hex()
            if h in anchors:
                check(block == anchors[h], f"checkpoint {h}")
                checked.append(h)
            if h in examples:
                check(header == examples[h], f"wrong example header {h}")
            if h in PREFIXES:
                check(block == PREFIXES[h], f"wrong replay tip {h}")
                if h != activation:
                    print(h, block)
            if block == expected:
                matches.append(h)
            if h in (activation - 1, activation, activation + 1) or block == expected:
                check((FIXTURES / f"{h}.hex").read_text().strip() == header.hex(), h)
                print(h, block)
    check(matches == [1_032_483], matches)
    count = END - chunks[0][2] + 1
    print(f"{count:,} linked headers. Matched Core checkpoints {checked}.")
    print(f"Checked framing of {auxiliary:,} AuxPoW headers.")
    print("The activation ancestor differs from BIP34Hash. BIP30 remains enforced.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("activation", type=Path, help="mainnet-1000000-1999999.bin.xz")
    parser.add_argument("--genesis", type=Path, help="also audit mainnet-0000000-0999999.bin.xz")
    args = parser.parse_args()
    main(args.activation, args.genesis)
