#!/usr/bin/env python3
"""Dispatch prepared archive leaves over SSH while the local GPU keeps proving."""

import argparse
import asyncio
from bisect import bisect_right
from dataclasses import dataclass
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
import sys
import tempfile
import time

# Only a count and length-delimited files cross the wire. Neither peer
# specifies paths on the other machine. V2 adds a GPU-start acknowledgement
# before the same length-delimited proof. One SSH connection per leaf in both.
HEADER = struct.Struct("!8sII")
SIZE = struct.Struct("!I")
MAGIC = b"DOGELF01"
PREFETCH_MAGIC = b"DOGELF02"
STARTED = b"RUN!"
PROOF_LIMIT = 4 << 20
JOB_LIMIT = 512 << 20
BATCH_LIMIT = 4096
PARTS = (("receipt.json", 64 << 10), ("witness", 128 << 20))
REMOTE = "python3 /work/dispatch.py worker"


@dataclass(frozen=True)
class Leaf:
    start: int
    width: int
    first: int
    count: int

    @property
    def name(self):
        return f"{self.start:010}-{self.start + self.width:010}"


def read_exact(stream, length):
    data = stream.read(length)
    if len(data) != length:
        raise EOFError("short job")
    return data


def read_header(stream):
    magic, width, count = HEADER.unpack(read_exact(stream, HEADER.size))
    if (
        magic not in (MAGIC, PREFETCH_MAGIC)
        or not 0 < count <= min(BATCH_LIMIT, width)
        or width & (width - 1)
    ):
        raise ValueError("invalid job header")
    return magic, width, count


def unpack(stream, folder, header=None):
    _, width, count = header or read_header(stream)
    remaining = JOB_LIMIT
    for i in range(count):
        for suffix, limit in PARTS:
            (size,) = SIZE.unpack(read_exact(stream, SIZE.size))
            if not 0 < size <= min(remaining, limit):
                raise ValueError("invalid job size")
            remaining -= size
            with (folder / f"{i:08}.{suffix}").open("xb") as out:
                while size:
                    chunk = read_exact(stream, min(size, 1 << 16))
                    out.write(chunk)
                    size -= len(chunk)
    if stream.read(1):
        raise ValueError("trailing job data")
    (folder / "count").write_text(str(count))
    (folder / "archive-every").write_text(str(width))


def receive(args, root, lock):
    # One receiver OR waiter per installation. The directory survives script
    # replacement and needs no writable lock file under the forced SSH gate.
    def expired(*_):
        raise TimeoutError("worker receive or GPU wait timed out")

    queue = os.open(args.host.parent, os.O_DIRECTORY | os.O_RDONLY)
    try:
        fcntl.flock(queue, fcntl.LOCK_EX | fcntl.LOCK_NB)
        signal.signal(signal.SIGALRM, expired)
        signal.alarm(args.timeout)
        header = read_header(sys.stdin.buffer)
        magic = header[0]
        if magic == MAGIC:
            # Legacy clients expect a busy worker to reject the job immediately.
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        unpack(sys.stdin.buffer, root, header)
        if magic == PREFETCH_MAGIC:
            signal.alarm(args.timeout)
            fcntl.flock(lock, fcntl.LOCK_EX)
        return magic
    finally:
        signal.alarm(0)
        os.close(queue)


def worker(args):
    # A disconnected SSH client may leave a prover running briefly.
    with args.host.open("rb") as lock, tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if receive(args, root, lock) == PREFETCH_MAGIC:
            timestamp = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
            print(f"job {timestamp}", file=sys.stderr, flush=True)
            # Only now can the master open the next connection without a
            # faster upload overtaking this one.
            sys.stdout.buffer.write(STARTED)
            sys.stdout.buffer.flush()
        subprocess.run(
            [args.host, "prove-leaf", root, root / "out"],
            stdin=subprocess.DEVNULL,
            stdout=sys.stderr,
            timeout=args.timeout,
            pass_fds=(lock.fileno(),),
            env=dict(os.environ, DOGE_OPENVM_ELF=str(args.elf)),
            check=True,
        )
        with (root / "out/final.proof").open("rb") as f:
            proof = f.read(PROOF_LIMIT + 1)
        if not 0 < len(proof) <= PROOF_LIMIT:
            raise ValueError("invalid proof size")
    sys.stdout.buffer.write(SIZE.pack(len(proof)) + proof)


class Spool:
    """Follow the append-only producer. Its last receipt may still be in flight."""

    def __init__(self, inputs):
        self.inputs = inputs
        self.width = int((inputs / "archive-every").read_text())
        if not 0 < self.width < 2**32 or self.width & (self.width - 1):
            raise ValueError("invalid archive width")
        self.first = self.index = 0
        self.start = self.height = None
        self.leaves = []

    def scan(self):
        while True:
            path = self.inputs / f"{self.index:08}.receipt.json"
            try:
                receipt = json.loads(path.read_bytes())
            except (FileNotFoundError, json.JSONDecodeError):
                count = self.inputs / "count"
                if count.is_file() and self.index < int(count.read_text()):
                    # The producer could have completed after the failed read.
                    receipt = json.loads(path.read_bytes())
                else:
                    return
            a, b = receipt["before"]["height"], receipt["after"]["height"]
            if self.height is None:
                self.start = self.height = a
            if a != self.height or not a < b <= (a // self.width + 1) * self.width:
                raise ValueError(f"unexpected interval at batch {self.index}")
            self.index += 1
            self.height = b
            if b % self.width == 0:
                # The local prover handles an extension's partial first leaf.
                if b - self.start == self.width:
                    self.leaves.append(
                        Leaf(self.start, self.width, self.first, self.index - self.first)
                    )
                self.first, self.start = self.index, b

    def missing(self, archive):
        return [leaf for leaf in self.leaves if not (archive / leaf.name).exists()]


class LocalOnly(ValueError):
    """A prepared leaf exceeds the wire limits. Leave it to the local GPU."""


def job_files(inputs, leaf):
    if leaf.count > BATCH_LIMIT:
        raise LocalOnly("too many batches")
    files = []
    remaining = JOB_LIMIT
    for i in range(leaf.first, leaf.first + leaf.count):
        for suffix, limit in PARTS:
            path = inputs / f"{i:08}.{suffix}"
            size = path.stat().st_size
            if not 0 < size <= min(remaining, limit):
                raise LocalOnly("invalid job size")
            remaining -= size
            files.append((path, size))
    return files


async def send_job(writer, leaf, files, magic=MAGIC):
    writer.write(HEADER.pack(magic, leaf.width, leaf.count))
    for path, size in files:
        with path.open("rb") as f:
            writer.write(SIZE.pack(size))
            while size:
                chunk = read_exact(f, min(size, 1 << 16))
                writer.write(chunk)
                await writer.drain()
                size -= len(chunk)
    writer.close()


async def read_proof(proc):
    (size,) = SIZE.unpack(await proc.stdout.readexactly(SIZE.size))
    if not 0 < size <= PROOF_LIMIT:
        raise ValueError("invalid proof size")
    proof = await proc.stdout.readexactly(size)
    if await proc.stdout.read(1) or await proc.wait() != 0:
        raise ValueError("invalid worker response")
    return proof


async def exchange(command, inputs, leaf, *, on_start=None, timeout=None):
    files = job_files(inputs, leaf)
    proc = await asyncio.create_subprocess_exec(
        *command,
        stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.DEVNULL,
    )
    try:
        if on_start is None:
            await send_job(proc.stdin, leaf, files)
            return await read_proof(proc)
        # A predecessor can use its entire proof budget while this job waits.
        await asyncio.wait_for(send_job(proc.stdin, leaf, files, PREFETCH_MAGIC), timeout)
        marker = await asyncio.wait_for(proc.stdout.readexactly(len(STARTED)), timeout)
        if marker != STARTED:
            raise ValueError("invalid worker start")
        on_start()
        return await asyncio.wait_for(read_proof(proc), timeout)
    finally:
        if proc.returncode is None:
            try:
                proc.kill()
            except ProcessLookupError:
                pass
            while await proc.stdout.read(1 << 16):
                pass
            await proc.wait()


def aliases(path):
    names = []
    for line in path.read_text().splitlines():
        name = line.partition("#")[0].strip()
        if not name:
            continue
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}", name) or name in names:
            raise ValueError("expected one unique SSH alias per line")
        names.append(name)
    return names


def ssh(name, config, timeout):
    return [
        "ssh",
        *(["-F", str(config)] if config else []),
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "IdentitiesOnly=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "--",
        name,
        f"{REMOTE} --timeout {timeout}",
    ]


def accept(args, leaf, proof):
    # Reconstruct the receipt from the coordinator's files. The worker has
    # no control over the archive path, verification key or expected seal.
    with tempfile.NamedTemporaryFile() as file:
        file.write(proof)
        file.flush()
        subprocess.run(
            [
                args.host,
                "--trusted-vk",
                args.vk,
                args.pin,
                "--archive",
                args.archive,
                "accept-leaf",
                args.inputs,
                str(leaf.first),
                str(leaf.count),
                str(leaf.start),
                file.name,
            ],
            stdin=subprocess.DEVNULL,
            timeout=60,
            check=True,
        )


async def assign(args, spool, name, leaf, *, started=None, prefetch=False):
    def dispatch():
        if started is not None:
            started(name, leaf)
        print(f"dispatch={name} leaf={leaf.name} batches={leaf.count}", flush=True)

    command = ssh(name, args.ssh_config, args.timeout)
    if started is None:
        dispatch()
        proof = await asyncio.wait_for(exchange(command, args.inputs, leaf), args.timeout)
    else:
        event = "prefetch" if prefetch else "transfer"
        print(f"{event}={name} leaf={leaf.name} batches={leaf.count}", flush=True)
        proof = await exchange(
            command, args.inputs, leaf, on_start=dispatch, timeout=args.timeout
        )
    # Leave the active leaf and one spare to the local prover even if a
    # slow worker fell behind. Late results cannot replace completed nodes.
    if leaf not in spool.missing(args.archive)[2:]:
        print(f"late={name} leaf={leaf.name}", flush=True)
        return
    await asyncio.to_thread(accept, args, leaf, proof)
    print(f"accepted={name} leaf={leaf.name}", flush=True)


class Partitions:
    """Keep cuts stable as witnesses arrive. The local prover owns the prefix."""

    def __init__(self):
        self.starts = {}

    def plan(self, workers, missing, busy, lead, *, active=None):
        self.starts = {name: cut for name, cut in self.starts.items() if name in workers}
        active = active or {}
        reserved = set(missing[:lead]) | set(busy.values()) | set(active.values())
        # Give idle GPUs first choice before filling any prefetch slots.
        for name in sorted(workers, key=lambda name: name in active):
            if name in busy:
                continue
            cuts = sorted(self.starts.values())
            ranges = [[] for _ in range(len(cuts) + 1)]
            for leaf in missing:
                ranges[bisect_right(cuts, leaf.start)].append(leaf)

            # Finish the current interval from left to right. A returning
            # worker whose interval is empty can help the largest backlog.
            old = self.starts.get(name)
            if old is not None:
                i = bisect_right(cuts, old)
                job = next((leaf for leaf in ranges[i] if leaf not in reserved), None)
                if job is not None:
                    reserved.add(job)
                    yield name, job
                    continue
                del self.starts[name]
                ranges[i - 1].extend(ranges.pop(i))

            # New workers successively bisect the tail (1/2, 3/4, 7/8).
            # Include occupied leaves when computing the cut, but never
            # take a reserved or in-flight job.
            order = sorted(ranges, key=len, reverse=True)
            if old is None:
                order = [ranges[-1]] + [r for r in order if r is not ranges[-1]]
            for group in order:
                job = next(
                    (
                        leaf
                        for leaf in group[len(group) // 2 :]
                        if leaf not in reserved and leaf.start not in self.starts.values()
                    ),
                    None,
                )
                if job is not None:
                    self.starts[name] = job.start
                    reserved.add(job)
                    yield name, job
                    break


async def coordinate(args):
    spool = Spool(args.inputs)
    index = json.loads((args.archive / "index.json").read_bytes())
    if index["leaf_blocks"] != spool.width:
        raise ValueError("archive and producer leaf widths differ")
    pending = {}  # (worker, leaf) -> task, including removed workers draining
    active = {}  # latest GPU-start acknowledgement per worker
    prefetch = getattr(args, "prefetch", 0)
    changed = asyncio.Event()

    def started(name, leaf):
        active[name] = leaf
        changed.set()

    partitions = Partitions()
    retry = {}
    local_only = set()
    current = None
    while True:
        changed.clear()
        spool.scan()
        try:
            workers = aliases(args.workers)
        except (OSError, ValueError) as error:
            workers = []
            print(f"worker config unavailable: {error}", file=sys.stderr, flush=True)
        if workers != current:
            current = workers
            print(f"workers={len(workers)} local_reserve={args.lead}", flush=True)
        for (name, leaf), task in list(pending.items()):
            if task.done():
                del pending[name, leaf]
                # A successor can start or even finish while its predecessor
                # is still returning or verifying a proof.
                if active.get(name) == leaf:
                    del active[name]
                try:
                    task.result()
                except LocalOnly as error:
                    local_only.add(leaf)
                    print(f"local_only={leaf.name} reason={error}", flush=True)
                except Exception as error:
                    # Another worker may retry. The local GPU never waits
                    # on a lease and will prove any uncached leaf itself.
                    retry[name] = time.monotonic() + 60
                    print(
                        f"failed={name} leaf={leaf.name} error={type(error).__name__}",
                        file=sys.stderr,
                        flush=True,
                    )
        missing = spool.missing(args.archive)
        if not missing and not pending and (args.inputs / "count").is_file():
            if int((args.inputs / "count").read_text()) == spool.index:
                return
        # Only an acknowledged, sole job permits another transfer. Anything
        # else (uploading, queued, older reply, or legacy job) blocks a slot.
        busy = {name: leaf for name, leaf in pending if active.get(name) != leaf}
        available = [name for name in workers if retry.get(name, 0) <= time.monotonic()]
        eligible = [leaf for leaf in missing if leaf not in local_only]
        for name, leaf in partitions.plan(available, eligible, busy, args.lead, active=active):
            if prefetch:
                job = assign(args, spool, name, leaf, started=started, prefetch=name in active)
            else:
                job = assign(args, spool, name, leaf)
            task = asyncio.create_task(job)
            pending[name, leaf] = task
            if prefetch:
                task.add_done_callback(lambda _: changed.set())
        if prefetch:
            try:
                await asyncio.wait_for(changed.wait(), 3)
            except asyncio.TimeoutError:
                pass
        else:
            await asyncio.sleep(3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=("master", "worker"))
    parser.add_argument("--host", type=Path, default=Path("/work/doge-openvm"))
    parser.add_argument("--elf", type=Path, default=Path("/work/openvm.elf"))
    parser.add_argument("--timeout", type=int, default=3600)
    parser.add_argument("--inputs", type=Path, default=Path("/work/in"))
    parser.add_argument("--archive", type=Path, default=Path("/work/tree"))
    parser.add_argument("--workers", type=Path, default=Path("/work/workers"))
    parser.add_argument(
        "--ssh-config", type=Path, help="use this OpenSSH config for worker aliases"
    )
    parser.add_argument("--lead", type=int, default=4)
    parser.add_argument(
        "--prefetch",
        type=int,
        choices=(0, 1),
        default=0,
        help="master: overlap one extra witness transfer per GPU (requires upgraded workers)",
    )
    parser.add_argument("--vk", type=Path, default=Path("/work/openvm.vk"))
    parser.add_argument("--pin")
    args = parser.parse_args()
    os.umask(0o077)
    for key in list(os.environ):
        if key.startswith("DOGE_RPC_"):
            del os.environ[key]
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if args.role == "worker":
        return worker(args)
    if args.lead < 2:
        parser.error("--lead must be at least 2")
    if not args.pin or hashlib.sha256(args.vk.read_bytes()).hexdigest() != args.pin:
        parser.error("specify --pin matching the trusted VK digest")
    if not os.access(args.host, os.X_OK):
        parser.error("missing host executable")
    with (args.archive / "index.json").open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        asyncio.run(coordinate(args))


if __name__ == "__main__":
    main()
