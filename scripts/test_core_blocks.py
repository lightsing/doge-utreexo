"""Read-only Core export regression tests, using temporary files."""
from io import BytesIO
from pathlib import Path
import struct
import tempfile
import unittest

from core_blocks import MAGIC, block_id, chain, write_chain
from reference import FIXTURE


class CoreExport(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name)
        data = BytesIO(FIXTURE.read_bytes())
        self.blocks = []
        for _ in range(3):
            _, n = struct.unpack("<II", data.read(8))
            self.blocks.append(data.read(n))
        self.prefix = data.getvalue()[:data.tell()]
        self.tip = block_id(self.blocks[2][:80])[::-1].hex()

    def write(self, i, blocks):
        data = b"".join(MAGIC + struct.pack("<I", len(b)) + b for b in blocks)
        (self.path / f"blk{i:05}.dat").write_bytes(data + bytes(1024))

    def test_reorders_branches_and_skips_padding(self):
        first, second, third = self.blocks
        side = bytearray(second)
        side[76] ^= 1
        self.write(0, [third, first])
        self.write(1, [side, second])
        out = BytesIO()
        write_chain(chain(self.path, 2, self.tip), out)
        self.assertEqual(out.getvalue(), self.prefix)

    def test_missing_block_and_wrong_height(self):
        self.write(0, [self.blocks[0], self.blocks[2]])
        with self.assertRaisesRegex(ValueError, "missing block"):
            chain(self.path, 2, self.tip)
        self.write(1, [self.blocks[1]])
        for height in (1, 3):
            with self.assertRaises(ValueError):
                chain(self.path, height, self.tip)

    def test_changed_header_between_index_and_export(self):
        self.write(0, self.blocks)
        selected = chain(self.path, 2, self.tip)
        self.blocks[2] = bytes(len(self.blocks[2]))
        self.write(0, self.blocks)
        with self.assertRaisesRegex(ValueError, "file changed"):
            write_chain(selected, BytesIO())

if __name__ == "__main__":
    unittest.main()
