"""Exercise dispatch without a GPU, network, or SSH credentials."""

import asyncio
from io import BytesIO
from pathlib import Path
import json
import subprocess
import tempfile
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import dispatch


class PartitionsTests(unittest.TestCase):
    def setUp(self):
        self.plan = dispatch.Partitions().plan
        self.leaves = [dispatch.Leaf(i * 1024, 1024, i, 1) for i in range(12, 76)]

    def test_hot_add_splits_unfinished_tail_without_moving_busy_jobs(self):
        busy = {}
        workers = []
        for name, offset in zip(("one", "two", "three", "four"), (32, 48, 56, 60)):
            workers.append(name)
            assigned = dict(self.plan(workers, self.leaves, busy, 4))
            self.assertEqual(assigned, {name: self.leaves[offset]})
            busy.update(assigned)
        self.assertEqual(list(self.plan(workers, self.leaves, busy, 4)), [])
        # A faster worker stays in its range even when preparation advances.
        extra = [dispatch.Leaf(i * 1024, 1024, i, 1) for i in range(76, 100)]
        missing = self.leaves + extra
        missing.remove(busy.pop("two"))
        self.assertEqual(dict(self.plan(workers, missing, busy, 4)), {"two": self.leaves[49]})

    def test_splits_by_missing_leaves_and_steals_from_largest_interval(self):
        missing = self.leaves[:8] + self.leaves[24:32]
        jobs = dict(self.plan(["one", "two"], missing, {}, 4))
        self.assertEqual(jobs, {"one": missing[8], "two": missing[12]})
        # The second worker has exhausted its quarter while the first is busy.
        jobs = dict(self.plan(["one", "two"], missing[:12], {"one": jobs["one"]}, 4))
        self.assertEqual(jobs, {"two": missing[4]})

    def test_removed_worker_drains_and_cannot_be_assigned_twice(self):
        workers = ["one", "two", "three"]
        missing = self.leaves[:7]
        assigned = dict(self.plan(workers, missing, {}, 4))
        self.assertEqual(set(assigned.values()), set(missing[4:]))
        jobs = dict(self.plan(["new"], missing, assigned, 4))
        self.assertEqual(jobs, {})
        jobs = dict(self.plan(["new"], missing[:4], {}, 4))
        self.assertEqual(jobs, {})


class DispatcherTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.inputs = self.root / "in"
        self.archive = self.root / "tree"
        self.inputs.mkdir()
        self.archive.mkdir()
        (self.archive / "index.json").write_text('{"leaf_blocks": 4}')
        (self.inputs / "archive-every").write_text("4")
        self.workers = self.root / "workers"
        self.workers.write_text("# one connection per GPU\nfast\nslow\n")
        self.args = SimpleNamespace(
            inputs=self.inputs,
            archive=self.archive,
            workers=self.workers,
            lead=2,
            timeout=3,
            ssh_config=None,
        )

    def batch(self, index, a, b):
        path = self.inputs / f"{index:08}"
        path.with_suffix(".witness").write_bytes(bytes([a, b]) * 35_000)
        path.with_suffix(".receipt.json").write_text(
            json.dumps(
                {
                    "before": {"height": a},
                    "after": {"height": b},
                }
            )
        )

    def test_scan_only_completed_full_leaves(self):
        self.batch(0, 2, 4)
        self.batch(1, 4, 5)
        self.batch(2, 5, 8)
        self.batch(3, 8, 10)
        spool = dispatch.Spool(self.inputs)
        spool.scan()
        job = dispatch.Leaf(4, 4, 1, 2)
        self.assertEqual(spool.leaves, [job])
        (self.inputs / "00000004.receipt.json").write_text("{")
        spool.scan()
        self.assertEqual(spool.leaves, [job])
        self.batch(4, 10, 12)
        spool.scan()
        (self.archive / job.name).mkdir()
        self.assertEqual(spool.missing(self.archive), [dispatch.Leaf(8, 4, 3, 2)])
        self.batch(5, 12, 17)
        with self.assertRaises(ValueError):
            spool.scan()

    def test_worker_names_are_not_commands(self):
        self.assertEqual(dispatch.aliases(self.workers), ["fast", "slow"])
        for names in ("-V", "ok\nok", "host cmd", "x;ls", "../host", "a@b"):
            self.workers.write_text(names)
            with self.assertRaises(ValueError):
                dispatch.aliases(self.workers)

    async def test_round_trip_only_sends_requested_batches(self):
        self.batch(0, 0, 4)
        self.batch(1, 4, 6)
        self.batch(2, 6, 8)
        host = self.root / "host"
        host.write_text("""#!/usr/bin/env python3
from pathlib import Path
import os, sys
assert 'DOGE_RPC_PASSWORD' not in os.environ
assert sys.argv[1] == 'prove-leaf'
data, out = map(Path, sys.argv[2:])
assert (data / 'count').read_text() == '2'
assert (data / 'archive-every').read_text() == '4'
assert (data / '00000000.witness').read_bytes() == bytes([4, 6]) * 35000
assert (data / '00000001.witness').read_bytes() == bytes([6, 8]) * 35000
assert len(list(data.iterdir())) == 6
out.mkdir()
(out / 'final.proof').write_bytes(b'proof')
print('diagnostics must not appear in the reply')
""")
        host.chmod(0o700)
        cmd = [sys.executable, dispatch.__file__, "worker", "--host", host]
        with patch.dict("os.environ", DOGE_RPC_PASSWORD="dummy"):
            proof = await dispatch.exchange(cmd, self.inputs, dispatch.Leaf(4, 4, 1, 2))
        self.assertEqual(proof, b"proof")

    def test_worker_rejects_invalid_and_truncated_frames(self):
        header = dispatch.HEADER.pack(dispatch.MAGIC, 4, 1)
        size = dispatch.SIZE.pack
        for frame in (
            b"",
            header[:-1],
            dispatch.HEADER.pack(b"x", 4, 1),
            dispatch.HEADER.pack(dispatch.MAGIC, 3, 1),
            dispatch.HEADER.pack(dispatch.MAGIC, 4, 5),
            header + size(65537),
            header + size(4) + b"a",
            header + size(1) + b"x" + size(1) + b"y!",
        ):
            with tempfile.TemporaryDirectory() as folder, self.assertRaises((EOFError, ValueError)):
                dispatch.unpack(BytesIO(frame), Path(folder))

    async def test_bad_replies_and_timeouts(self):
        self.batch(0, 0, 4)
        leaf = dispatch.Leaf(0, 4, 0, 1)
        prefix = "import sys,time;sys.stdin.buffer.read();"
        for response in (
            b"",
            dispatch.SIZE.pack(0),
            dispatch.SIZE.pack(dispatch.PROOF_LIMIT + 1),
            dispatch.SIZE.pack(2) + b"a",
            dispatch.SIZE.pack(1) + b"ab",
        ):
            cmd = [sys.executable, "-c", prefix + f"sys.stdout.buffer.write({response!r})"]
            with self.assertRaises((EOFError, ValueError)):
                await dispatch.exchange(cmd, self.inputs, leaf)
        command = [sys.executable, "-c", prefix + "time.sleep(20)"]
        with self.assertRaises(asyncio.TimeoutError):
            await asyncio.wait_for(dispatch.exchange(command, self.inputs, leaf), 0.2)

    async def test_large_job_stays_local_before_connecting(self):
        self.batch(0, 0, 4)
        with patch.object(dispatch, "JOB_LIMIT", 70000), self.assertRaises(dispatch.LocalOnly):
            await dispatch.exchange(["does-not-exist"], self.inputs, dispatch.Leaf(0, 4, 0, 1))

    async def test_archive_width_must_match_before_dispatch(self):
        self.batch(0, 0, 4)
        (self.archive / "index.json").write_text('{"leaf_blocks": 8}')
        with self.assertRaisesRegex(ValueError, "width"):
            await dispatch.coordinate(self.args)

    async def test_idle_master_picks_up_workers_and_keeps_oversized_leaf_local(self):
        for i in range(4):
            self.batch(i, i * 4, i * 4 + 4)
        (self.inputs / "count").write_text("4")
        self.workers.write_text("")
        calls = []
        sleep = asyncio.sleep
        ticks = 0

        async def assign(args, spool, name, leaf):
            calls.append(leaf.start)
            if leaf.start == 8:
                raise dispatch.LocalOnly()
            (args.archive / leaf.name).mkdir()

        async def tick(_):
            nonlocal ticks
            ticks += 1
            self.assertLess(ticks, 8)
            await sleep(0)
            if ticks == 1:
                self.assertEqual(calls, [])
                self.workers.write_text("fast\n")
            if ticks == 5:
                for start in (0, 4, 8):
                    (self.archive / dispatch.Leaf(start, 4, 0, 1).name).mkdir()

        with patch.object(dispatch, "assign", assign), patch.object(
            dispatch.asyncio, "sleep", tick
        ):
            await dispatch.coordinate(self.args)
        self.assertEqual(calls, [8, 12])

    async def test_invalid_proof_is_not_cached(self):
        for i in range(3):
            self.batch(i, i * 4, i * 4 + 4)
        spool = dispatch.Spool(self.inputs)
        spool.scan()
        self.args.host = self.root / "reject"
        self.args.vk = self.root / "pinned.vk"
        self.args.pin = "0" * 64
        self.args.host.write_text("#!/bin/sh\nexit 1\n")
        self.args.host.chmod(0o700)
        job = spool.leaves[2]
        with patch.object(dispatch, "exchange", return_value=b"bad"):
            with self.assertRaises(subprocess.CalledProcessError):
                await dispatch.assign(self.args, spool, "bad", job)
        self.assertFalse((self.archive / job.name).exists())
        self.assertIn(job, spool.missing(self.archive))

    async def test_master_keeps_local_work_and_reassigns_a_failed_job(self):
        for i in range(4):
            self.batch(i, 4 * i, 4 * (i + 1))
        (self.inputs / "count").write_text("4")
        calls = []
        sleep = asyncio.sleep
        ticks = 0

        async def assign(args, spool, name, leaf):
            calls.append((name, leaf.start))
            if name == "fast":
                raise OSError("dropped connection")
            (args.archive / leaf.name).mkdir()

        async def tick(_):
            nonlocal ticks
            ticks += 1
            self.assertLess(ticks, 10)
            await sleep(0)
            if ticks == 1:
                self.workers.write_text("slow\n")
            if ticks == 2:
                for start in (0, 4):
                    (self.archive / dispatch.Leaf(start, 4, 0, 1).name).mkdir()

        with patch.object(dispatch, "assign", assign), patch.object(
            dispatch.asyncio, "sleep", tick
        ):
            await dispatch.coordinate(self.args)
        self.assertEqual(calls, [("fast", 8), ("slow", 12), ("slow", 8)])

    async def test_late_proof_cannot_replace_local_work(self):
        for i in range(3):
            self.batch(i, i * 4, i * 4 + 4)
        spool = dispatch.Spool(self.inputs)
        spool.scan()
        job = spool.leaves[2]

        async def finish_locally(*_):
            (self.archive / job.name).mkdir()
            return b"remote"

        with patch.object(dispatch, "exchange", finish_locally), patch.object(
            dispatch, "accept"
        ) as accept:
            await dispatch.assign(self.args, spool, "slow", job)
        accept.assert_not_called()


if __name__ == "__main__":
    unittest.main()
