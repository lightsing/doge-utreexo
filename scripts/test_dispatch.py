"""Exercise dispatch without a GPU, network, or SSH credentials."""

import asyncio
from contextlib import redirect_stdout
from io import BytesIO, StringIO
from pathlib import Path
import json
import subprocess
import tempfile
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import dispatch


async def wait_until(predicate):
    async def poll():
        while not predicate():
            await asyncio.sleep(0.01)

    await asyncio.wait_for(poll(), 5)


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

    def test_idle_workers_take_priority_and_both_draining_leaves_stay_reserved(self):
        missing = self.leaves[:7]
        active = {"removed": missing[4], "one": missing[5]}
        jobs = dict(self.plan(["one", "new"], missing, {}, 4, active=active))
        self.assertEqual(jobs, {"new": missing[6]})
        self.assertEqual(
            list(self.plan(["new"], missing, {"removed": missing[6]}, 4, active=active)),
            [],
        )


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
        self.workers.write_text("# one alias per GPU\nfast\nslow\n")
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

    def prepare(self, count):
        for i in range(count):
            self.batch(i, 4 * i, 4 * (i + 1))
        (self.inputs / "count").write_text(str(count))
        spool = dispatch.Spool(self.inputs)
        spool.scan()
        return spool.leaves

    def fake_worker(self):
        # A real worker process, with a filesystem barrier in place of a GPU.
        host = self.root / "host"
        host.write_text("""#!/usr/bin/env python3
from pathlib import Path
import json, sys, time
base = Path(__file__).parent
assert sys.argv[1] == "prove-leaf"
data, out = map(Path, sys.argv[2:])
start = json.loads((data / "00000000.receipt.json").read_bytes())["before"]["height"]
assert (data / "00000000.witness").read_bytes() == bytes([start, start + 4]) * 35000
gpu = base / "gpu"
gpu.mkdir()  # concurrent proofs must fail this independent guard
try:
    (base / f"running-{start}").touch()
    deadline = time.monotonic() + 10
    while not (base / f"release-{start}").exists():
        assert time.monotonic() < deadline
        time.sleep(0.01)
    if (base / f"fail-{start}").exists():
        sys.exit(1)
    out.mkdir()
    (out / "final.proof").write_text(str(start))
finally:
    gpu.rmdir()
""")
        host.chmod(0o700)
        # Like the forced gate, pass no prefetch or timeout options.
        return [
            "/bin/sh", "-c", 'exec "$@" 2>>"$0"', self.root / "prove.log",
            sys.executable, "-B", dispatch.__file__, "worker", "--host", host,
        ]

    async def test_prefetch_overlaps_proof_bounds_queue_and_drains_on_removal(self):
        leaves = self.prepare(8)
        self.workers.write_text("fast\n")
        self.args.prefetch = 1
        command = self.fake_worker()
        scratch = self.root / "scratch"
        scratch.mkdir()
        log = StringIO()
        accepted = []

        def accept(args, leaf, proof):
            self.assertEqual(proof, str(leaf.start).encode())
            (args.archive / leaf.name).mkdir()
            accepted.append(leaf)

        def received():
            return len(list(scratch.glob("*/archive-every"))) == 2

        with patch.dict("os.environ", TMPDIR=str(scratch)), redirect_stdout(log), patch.object(
            dispatch, "ssh", return_value=command
        ) as ssh, patch.object(dispatch, "accept", accept):
            master = asyncio.create_task(dispatch.coordinate(self.args))
            await wait_until(received)
            await wait_until((self.root / "running-16").exists)
            self.assertFalse((self.root / "running-20").exists())
            self.assertEqual(ssh.call_count, 2)
            self.assertEqual(
                log.getvalue().splitlines()[1:],
                [
                    f"transfer=fast leaf={leaves[4].name} batches=1",
                    f"dispatch=fast leaf={leaves[4].name} batches=1",
                    f"prefetch=fast leaf={leaves[5].name} batches=1",
                ],
            )
            timing = self.root / "prove.log"
            self.assertRegex(timing.read_text(), r"^job \d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ\n$")
            # Even a second coordinator cannot add a third job to this worker.
            with self.assertRaises((EOFError, BrokenPipeError, ConnectionResetError)):
                await asyncio.wait_for(
                    dispatch.exchange(command, self.inputs, leaves[6], on_start=self.fail),
                    2,
                )
            self.assertTrue(received())
            self.assertFalse((self.root / "running-24").exists())
            self.workers.write_text("")
            (self.root / "release-16").touch()
            await wait_until((self.root / "running-20").exists)
            await wait_until(lambda: f"accepted=fast leaf={leaves[4].name}" in log.getvalue())
            self.assertIn(f"dispatch=fast leaf={leaves[5].name} batches=1", log.getvalue())
            self.assertIn("workers=0", log.getvalue())
            self.assertEqual(ssh.call_count, 2)
            # Local completion while draining cannot publish a second result.
            for leaf in leaves:
                (self.archive / leaf.name).mkdir(exist_ok=True)
            self.assertFalse(master.done())
            (self.root / "release-20").touch()
            await asyncio.wait_for(master, 5)
        self.assertEqual(accepted, [leaves[4]])
        self.assertIn(f"late=fast leaf={leaves[5].name}", log.getvalue())
        self.assertEqual(timing.read_text().count("job "), 2)
        self.assertEqual(list(scratch.iterdir()), [])

    async def test_worker_failure_releases_scratch_and_promotes_waiter(self):
        leaves = self.prepare(3)
        command = self.fake_worker()
        scratch = self.root / "scratch"
        scratch.mkdir()
        started = []

        async def prove(i):
            return await dispatch.exchange(
                command, self.inputs, leaves[i], on_start=lambda: started.append(i), timeout=5
            )

        with patch.dict("os.environ", TMPDIR=str(scratch)):
            (self.root / "fail-0").touch()
            first = asyncio.create_task(prove(0))
            await wait_until((self.root / "running-0").exists)
            second = asyncio.create_task(prove(1))
            await wait_until(lambda: len(list(scratch.glob("*/archive-every"))) == 2)
            self.assertEqual(started, [0])
            (self.root / "release-0").touch()
            with self.assertRaises(EOFError):
                await first
            (self.root / "release-4").touch()
            self.assertEqual(await second, b"4")
            self.assertEqual(started, [0, 1])
            self.assertEqual(list(scratch.iterdir()), [])
            # An old master can still use this worker, without start markers.
            (self.root / "release-8").touch()
            self.assertEqual(await dispatch.exchange(command, self.inputs, leaves[2]), b"8")
            self.assertEqual((self.root / "prove.log").read_text().count("job "), 2)
            self.assertEqual(list(scratch.iterdir()), [])

    async def test_worker_queue_timeout_releases_only_the_waiter(self):
        leaves = self.prepare(2)
        command = self.fake_worker()
        scratch = self.root / "scratch"
        scratch.mkdir()
        with patch.dict("os.environ", TMPDIR=str(scratch)):
            first = asyncio.create_task(dispatch.exchange(command, self.inputs, leaves[0]))
            await wait_until((self.root / "running-0").exists)
            # V1 still fails fast on a busy GPU. V2 can wait, but is bounded.
            with self.assertRaises((EOFError, BrokenPipeError, ConnectionResetError)):
                await asyncio.wait_for(dispatch.exchange(command, self.inputs, leaves[1]), 2)
            with self.assertRaises(EOFError):
                await dispatch.exchange(
                    command + ["--timeout", "1"], self.inputs, leaves[1],
                    on_start=self.fail, timeout=4,
                )
            self.assertIn("GPU wait timed out", (self.root / "prove.log").read_text())
            self.assertEqual(len(list(scratch.iterdir())), 1)
            self.assertFalse(first.done())
            (self.root / "release-0").touch()
            self.assertEqual(await first, b"0")
            self.assertEqual(list(scratch.iterdir()), [])

    async def test_start_marker_required_and_proof_gets_a_fresh_timeout(self):
        leaf = self.prepare(1)[0]
        prefix = "import sys,time;sys.stdin.buffer.read();out=sys.stdout.buffer;"
        response = dispatch.SIZE.pack(1) + b"P"
        cmd = [sys.executable, "-c", prefix + f"out.write({response!r})"]
        with self.assertRaisesRegex(ValueError, "invalid worker start"):
            await dispatch.exchange(cmd, self.inputs, leaf, on_start=self.fail, timeout=1)
        cmd[-1] = (
            prefix + f"time.sleep(.6);out.write({dispatch.STARTED!r});out.flush();"
            f"time.sleep(.6);out.write({response!r})"
        )
        started = asyncio.Event()
        proof = await dispatch.exchange(cmd, self.inputs, leaf, on_start=started.set, timeout=1)
        self.assertTrue(started.is_set())
        self.assertEqual(proof, b"P")

    async def test_queued_leaf_that_enters_local_reserve_is_skipped(self):
        leaves = self.prepare(4)
        spool = dispatch.Spool(self.inputs)
        spool.scan()

        async def exchange(*args, on_start, timeout):
            on_start()
            for leaf in leaves[:2]:
                (self.archive / leaf.name).mkdir()
            return b"remote"

        with patch.object(dispatch, "exchange", exchange), patch.object(
            dispatch, "accept"
        ) as accept:
            await dispatch.assign(
                self.args, spool, "slow", leaves[3], started=lambda *_: None, prefetch=True
            )
        accept.assert_not_called()
        self.assertEqual(spool.missing(self.archive), leaves[2:])

    async def test_old_reply_outstanding_never_opens_a_third_slot(self):
        leaves = self.prepare(8)
        self.workers.write_text("fast\n")
        self.args.prefetch = 1
        uploads = []
        start = {}
        reply = {}
        log = StringIO()

        async def exchange(command, inputs, leaf, *, on_start, timeout):
            uploads.append(leaf)
            start[leaf] = on_start
            reply[leaf] = asyncio.Future()
            return await reply[leaf]

        def accept(args, leaf, proof):
            self.assertEqual(proof, leaf.name.encode())
            (args.archive / leaf.name).mkdir()

        a, b, c = leaves[4:7]
        with redirect_stdout(log), patch.object(dispatch, "exchange", exchange), patch.object(
            dispatch, "accept", accept
        ), patch.object(dispatch, "aliases", wraps=dispatch.aliases) as polls:
            master = asyncio.create_task(dispatch.coordinate(self.args))
            await wait_until(lambda: a in start)
            self.assertEqual(uploads, [a])
            start[a]()
            await wait_until(lambda: b in start)
            before = polls.call_count
            start[b]()  # B took the GPU, but A's SSH response is still pending.
            await wait_until(lambda: polls.call_count > before)
            self.assertEqual(uploads, [a, b])
            reply[a].set_result(a.name.encode())
            await wait_until(lambda: c in start)
            self.assertIn(f"prefetch=fast leaf={c.name}", log.getvalue())
            start[c]()
            # Reverse the reply order this time. B's stale acknowledgement
            # must not become active again when C finishes first.
            reply[c].set_result(c.name.encode())
            await wait_until(lambda: f"accepted=fast leaf={c.name}" in log.getvalue())
            self.assertEqual(uploads, [a, b, c])
            for leaf in leaves:
                (self.archive / leaf.name).mkdir(exist_ok=True)
            reply[b].set_result(b.name.encode())
            await asyncio.wait_for(master, 5)
        self.assertIn(f"late=fast leaf={b.name}", log.getvalue())
        self.assertEqual(uploads, [a, b, c])

    async def test_failed_prefetch_is_retried_without_releasing_active_or_draining_jobs(self):
        leaves = self.prepare(6)
        self.args.prefetch = 1
        uploads = []
        finish = {}

        async def assign(args, spool, name, leaf, *, started, prefetch):
            key = (name, leaf)
            uploads.append((name, leaf, prefetch))
            finish[key] = asyncio.Future()
            if not prefetch:
                started(name, leaf)
            await finish[key]
            (args.archive / leaf.name).mkdir()

        with patch.object(dispatch, "assign", assign):
            master = asyncio.create_task(dispatch.coordinate(self.args))
            await wait_until(lambda: len(uploads) >= 4)
            self.assertEqual(len(uploads), 4)
            self.assertCountEqual([leaf for _, leaf, _ in uploads], leaves[2:])
            self.assertEqual(
                {(name, queued) for name, _, queued in uploads},
                {("fast", False), ("fast", True), ("slow", False), ("slow", True)},
            )
            failed = next(leaf for name, leaf, queued in uploads if name == "fast" and queued)
            self.workers.write_text("slow\nnew\n")
            finish["fast", failed].set_exception(OSError("transfer failed"))
            await wait_until(lambda: len(uploads) >= 5)
            self.assertEqual(uploads[4:], [("new", failed, False)])
            for leaf in leaves[:2]:
                (self.archive / leaf.name).mkdir()
            for future in finish.values():
                if not future.done():
                    future.set_result(None)
            await asyncio.wait_for(master, 5)
        self.assertEqual(len(uploads), 5)
        self.assertTrue(all((self.archive / leaf.name).exists() for leaf in leaves))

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
