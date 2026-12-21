"""Regenerate the independent mainnet checkpoint table from Dogecoin Core."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from core_blocks import ANCHOR, HEIGHT, chain

if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: checkpoints.py DOGECOIN_BLOCKS_DIRECTORY")
    blocks = chain(Path(sys.argv[1]), HEIGHT, ANCHOR)
    heights = [*range(0, HEIGHT, 1024), HEIGHT]
    data = b"".join(blocks[h][0][::-1] for h in heights)
    Path(__file__).with_name("checkpoints.bin").write_bytes(data)
