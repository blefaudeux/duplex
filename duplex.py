#!/usr/bin/python3
"""Offline transcription of two PipeWire streams on Linux."""
import argparse
import asyncio
import contextlib
import ctypes as ct
import datetime as dt
import errno
import json
import os
from pathlib import Path
import resource
import signal
import socket
import struct
import subprocess
import sys
import time
import wave

ROOT = Path(__file__).resolve().parent
LOCAL = ROOT / ".local"
RATE = 16000
SOURCES = ("Microphone", "Speakers")
PIPE = asyncio.subprocess.PIPE


def offline():
    """Only allow creation of local Unix sockets, including in child processes."""
    lib = ct.CDLL("libseccomp.so.2")
    lib.seccomp_init.restype = ct.c_void_p
    ctx = ct.c_void_p(lib.seccomp_init(0x7fff0000))  # SCMP_ACT_ALLOW
    if not ctx:
        raise RuntimeError("Cannot initialize offline mode")
    try:
        # struct scmp_arg_cmp { unsigned arg; enum op; uint64_t a, b; }
        rule = ct.create_string_buffer(struct.pack("IIQQ", 0, 1, socket.AF_UNIX, 0))
        syscall = lib.seccomp_syscall_resolve_name(b"socket")
        deny = 0x50000 | errno.EACCES
        if syscall < 0 or lib.seccomp_rule_add_array(ctx, deny, syscall, 1, rule) or lib.seccomp_load(ctx):
            raise RuntimeError("Cannot enforce offline mode")
    finally:
        lib.seccomp_release(ctx)


def report(message):
    print(message, file=sys.stderr, flush=True)


def log_line(file, text):
    file.write(text + "\n\n")
    file.flush()
    os.fsync(file.fileno())


def timestamp(seconds):
    seconds = max(0, int(seconds))
    return f"{seconds//3600:02}:{seconds//60%60:02}:{seconds%60:02}"


def sample():
    with wave.open(str(LOCAL / "whisper/samples/jfk.wav"), "rb") as wav:
        if (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) != (RATE, 1, 2):
            raise RuntimeError("Unexpected test audio format")
        return wav.readframes(wav.getnframes())


class Decoder:
    def __init__(self, backend, language):
        self.backend = backend
        self.language = language
        self.process = None
        self.active = None

    async def close(self):
        p, self.process = self.process, None
        if p:
            if p.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    p.kill()
            await p.wait()

    async def start(self, backend):
        env = os.environ.copy()
        env.pop("OVERRIDE_VITISAI_MODEL_PATH", None)
        if backend == "npu":
            if not os.access("/dev/accel/accel0", os.R_OK | os.W_OK):
                raise RuntimeError("cannot open /dev/accel/accel0 for reading and writing")
            env["LD_LIBRARY_PATH"] = ":".join(str(p) for p in (
                LOCAL / "flexmlrt/lib", LOCAL / "xrt/usr/lib/x86_64-linux-gnu",
                "/opt/xilinx/xrt/lib"))
        with (LOCAL / f"{backend}-worker.log").open("wb") as log:
            self.process = await asyncio.create_subprocess_exec(
                LOCAL / backend / "worker", LOCAL / "ggml-small.bin",
                LOCAL / "ggml-silero-v6.2.0.bin", self.language,
                stdin=PIPE, stdout=PIPE, stderr=log, env=env, start_new_session=True)
        async with asyncio.timeout(45):
            while line := await self.process.stdout.readline():
                if line.strip() == f"READY {backend}".encode():
                    self.active = backend
                    return
        raise RuntimeError(f"{backend} failed to load, see {LOCAL}/{backend}-worker.log")

    async def prepare(self):
        choices = ["npu", "cpu"] if self.backend == "auto" else [self.backend]
        for backend in choices:
            try:
                await self.start(backend)
                return
            except (OSError, RuntimeError, TimeoutError) as error:
                await self.close()
                if backend == choices[-1]:
                    raise
                report(f"NPU unavailable ({error}). Using local CPU.")

    async def infer(self, pcm):
        async with asyncio.timeout(60):
            p = self.process
            p.stdin.write(struct.pack("<I", len(pcm) // 2) + pcm)
            await p.stdin.drain()
            result = []
            while line := await p.stdout.readline():
                if line == b"DONE\n":
                    return result
                if line.startswith(b"TEXT "):
                    _, offset, text = line.decode(errors="replace").split(" ", 2)
                    if text.strip():
                        result.append((int(offset) / 100, " ".join(text.split())))
        raise RuntimeError(f"{self.active} worker stopped, see {LOCAL}/{self.active}-worker.log")

    async def decode(self, pcm):
        try:
            return await self.infer(pcm)
        except (OSError, RuntimeError, TimeoutError) as error:
            await self.close()
            retry = "cpu" if self.backend == "auto" else self.active
            report(f"{self.active} failed ({error}). Retrying this audio on {retry}.")
            await self.start(retry)
            return await self.infer(pcm)


def capture_command(label, target):
    props = {"media.name": "Duplex " + label, "application.name": "Duplex",
             "stream.capture.sink": label == "Speakers"}
    if target != "auto":
        props["node.dont-fallback"] = True
    return ["pw-record", "--raw", "--rate=16000", "--format=s16", "--channels=1",
            "--channel-map=mono", "--target=" + target, "--properties=" + json.dumps(props), "-"]


def cut_point(pcm):
    """Split near a pause between seconds 12 and 15. Never discard samples."""
    width = RATE // 10 * 2
    quietest = min(range(15*RATE*2-width, 12*RATE*2-1, -width),
                   key=lambda i: sum(abs(x) for x in memoryview(pcm)[i:i+width].cast("h")))
    return quietest + width // 2


async def capture(label, target, queue, origin, stop):
    """Restart a lost route and explicitly mark the interruption."""
    failures = 0
    while not stop.is_set():
        proc = await asyncio.create_subprocess_exec(*capture_command(label, target),
                                                    stdout=PIPE, start_new_session=True)
        buf = bytearray()
        start = None
        last_data = time.monotonic()
        try:
            while not stop.is_set():
                try:
                    data = await asyncio.wait_for(proc.stdout.read(6400), 0.25)
                except TimeoutError:
                    if time.monotonic() - last_data > 6:
                        break
                    continue
                if not data:
                    break
                last_data = time.monotonic()
                if start is None:
                    start = max(0, last_data - origin - len(data)/(2*RATE))
                failures = 0
                buf.extend(data)
                if len(buf) >= 15 * RATE * 2:
                    if queue.qsize() >= 24:
                        raise asyncio.QueueFull
                    n = cut_point(buf)
                    queue.put_nowait((start, label, bytes(buf[:n])))
                    del buf[:n]
                    start += n / (2 * RATE)
        finally:
            if proc.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    proc.terminate()
            try:
                await asyncio.wait_for(proc.wait(), 2)
            except TimeoutError:
                with contextlib.suppress(ProcessLookupError):
                    proc.kill()
                await proc.wait()
        if start is not None and len(buf) >= 2:
            queue.put_nowait((start, label, bytes(buf[:len(buf)//2*2])))
        if not stop.is_set():
            failures += 1
            report(f"{label} interrupted. Reconnecting…")
            queue.put_nowait((time.monotonic()-origin, label, None))
            if failures >= 4:
                raise RuntimeError(f"No data from {label}. Check wpctl status and your audio routing.")
            with contextlib.suppress(TimeoutError):
                await asyncio.wait_for(stop.wait(), 1)


async def consume(queue, decoder, file):
    # Each source can split at a different pause. Only publish segments when
    # both streams have passed them, so an earlier speaker never arrives late.
    watermarks = dict.fromkeys(SOURCES, 0)
    pending = []
    while (item := await queue.get()) is not None:
        start, label, pcm = item
        if pcm is None:
            pending.append((start, f"> {timestamp(start)} · {label} interrupted. Retrying capture."))
            watermarks[label] = start
        else:
            backend = decoder.active
            lines = await decoder.decode(pcm)
            if backend != decoder.active:
                pending.append((start, f"> {timestamp(start)} · Switched to {decoder.active.upper()}."))
            for offset, text in lines:
                t = start + offset
                pending.append((t, f"**{timestamp(t)} · {label}**  \n{text}"))
            watermarks[label] = start + len(pcm) / (2 * RATE)
        pending.sort()
        while pending and pending[0][0] <= min(watermarks.values()):
            log_line(file, pending.pop(0)[1])
    for _, line in pending:
        log_line(file, line)


async def record(args, decoder, file):
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        loop.add_signal_handler(sig, stop.set)
    if args.seconds:
        loop.call_later(args.seconds, stop.set)
    origin = time.monotonic()
    queue = asyncio.Queue()
    writer = asyncio.create_task(consume(queue, decoder, file))
    sources = [asyncio.create_task(capture(label, target, queue, origin, stop))
               for label, target in zip(SOURCES, (args.mic, args.sink))]
    try:
        await asyncio.wait([*sources, writer], return_when=asyncio.FIRST_COMPLETED)
        stop.set()
        report("Stopping capture and finishing pending speech…")
        errors = await asyncio.gather(*sources, return_exceptions=True)
        if not writer.done():
            await queue.put(None)
        await writer
        for error in errors:
            if error:
                raise error
    finally:
        for task in [*sources, writer]:
            task.cancel()
        await asyncio.gather(*sources, writer, return_exceptions=True)
    log_line(file, f"---\n\nFinished at {dt.datetime.now().astimezone():%H:%M:%S %Z}.")


async def run(args):
    if args.command == "devices":
        return subprocess.call(["wpctl", "status", "--name"])
    if not (LOCAL / "cpu/worker").exists():
        raise RuntimeError("Run ./setup first.")
    decoder = Decoder(args.backend, args.language)
    try:
        await decoder.prepare()
        report(f"Loaded {decoder.active.upper()} encoder. Offline mode enabled.")
        if args.command == "check":
            pcm = sample()
            start = time.monotonic()
            lines = await decoder.decode(pcm)
            elapsed = time.monotonic() - start
            text = " ".join(line for _, line in lines)
            if not text or await decoder.decode(bytes(len(pcm))):
                raise RuntimeError("Speech or silence test failed")
            print(f"{decoder.active.upper()} · {len(pcm)/(2*RATE):.1f}s audio in {elapsed:.2f}s")
            print(text)
            return 0
        now = dt.datetime.now().astimezone()
        path = args.output or ROOT / "transcripts" / now.strftime("%Y-%m-%d_%H-%M-%S.md")
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with path.open("x", encoding="utf-8") as file:
            log_line(file, f"# Meeting · {now:%Y-%m-%d %H:%M:%S %Z}\n\n"
                     f"Whisper small · {decoder.active.upper()} encoder · {args.language}")
            report(f"Recording microphone and playback → {path.resolve()}\nPress Ctrl+C to finish.")
            try:
                await record(args, decoder, file)
            except Exception:
                log_line(file, "> Recording incomplete. Check the terminal for details.")
                raise
        report(f"Saved {path.resolve()}")
        return 0
    finally:
        await decoder.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["record", "devices", "check"], default="record", nargs="?")
    parser.add_argument("--backend", choices=["auto", "npu", "cpu"], default="auto")
    parser.add_argument("--language", default="auto", help="Whisper language code, e.g. en or fr")
    parser.add_argument("--mic", default="auto", help="PipeWire input node name or serial")
    parser.add_argument("--sink", default="auto", help="PipeWire output node name or serial")
    parser.add_argument("-o", "--output", type=Path, help="new .md file")
    parser.add_argument("--seconds", type=int, help="stop after this many seconds")
    args = parser.parse_args()
    if args.seconds is not None and args.seconds < 1:
        parser.error("--seconds must be positive")
    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    os.nice(7)
    try:
        offline()
        return asyncio.run(run(args))
    except asyncio.QueueFull:
        report("Stopped because transcription fell several minutes behind capture.")
    except (OSError, RuntimeError, TimeoutError, ValueError) as error:
        report(f"Duplex stopped. {error or type(error).__name__}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
