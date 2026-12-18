import asyncio
import json
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import AsyncMock, patch

import duplex as d


class AudioTests(unittest.TestCase):
    def test_routing(self):
        for label, monitor in zip(d.SOURCES, [False, True]):
            args = d.capture_command(label, "my_device")
            props = json.loads(next(arg.split("=", 1)[1] for arg in args if arg.startswith("--properties")))
            self.assertEqual(props["stream.capture.sink"], monitor)
            self.assertTrue(props["node.dont-fallback"])
            self.assertIn("--target=my_device", args)
            self.assertIn("--raw", args)

    def test_silence_boundary(self):
        pcm = bytearray(b"\xff\x01" * (15*d.RATE))
        offset = 13 * d.RATE * 2
        width = d.RATE // 10 * 2
        pcm[offset:offset+width] = bytes(width)
        self.assertEqual(d.cut_point(pcm), offset + width//2)

    def test_network_filter_inherited_by_children(self):
        test = """
import socket
socket.socket(socket.AF_UNIX).close()
for family in (socket.AF_INET, socket.AF_INET6):
    try:
        socket.socket(family)
    except PermissionError:
        continue
    raise AssertionError('Network socket allowed')
"""
        subprocess.run([sys.executable, "-c",
                        f"import duplex, subprocess, sys; duplex.offline(); "
                        f"subprocess.run([sys.executable, '-c', {test!r}], check=True)"], check=True)


class SessionTests(unittest.IsolatedAsyncioTestCase):
    async def test_merge_and_final_flush(self):
        q = asyncio.Queue()
        decoder = d.Decoder("cpu", "en")
        decoder.decode = AsyncMock(side_effect=[[(5, "middle")], [(1, "first")], [(0, "last")]])
        for t, label in [(0, "Microphone"), (0, "Speakers"), (10, "Microphone")]:
            q.put_nowait((t, label, bytes(20*d.RATE)))
        q.put_nowait((12, "Speakers", None))
        q.put_nowait(None)
        with tempfile.TemporaryFile(mode="w+") as f:
            await d.consume(q, decoder, f)
            f.seek(0)
            md = f.read()
        self.assertLess(md.index("first"), md.index("middle"))
        self.assertIn("00:00:10 · Microphone**  \nlast", md)
        self.assertIn("Speakers interrupted", md)

    async def test_retry_same_audio_on_failure(self):
        decoder = d.Decoder("auto", "en")
        decoder.active = "npu"
        decoder.infer = AsyncMock(side_effect=[TimeoutError(), [(0, "heard")]])
        decoder.start = AsyncMock()
        self.assertEqual(await decoder.decode(b"audio"), [(0, "heard")])
        decoder.start.assert_awaited_once_with("cpu")
        self.assertEqual(decoder.infer.await_args_list[0], decoder.infer.await_args_list[1])

    async def test_short_capture_drains_on_stop(self):
        q = asyncio.Queue()
        stop = asyncio.Event()
        child = AsyncMock()
        child.returncode = 0

        async def read(_):
            stop.set()
            return b"\x01\x00" * 8000

        child.stdout.read.side_effect = read
        with patch("asyncio.create_subprocess_exec", return_value=child):
            await d.capture("Speakers", "auto", q, d.time.monotonic(), stop)
        self.assertEqual(len(q.get_nowait()[2]), 16000)

    async def test_explicit_npu_never_falls_back(self):
        decoder = d.Decoder("npu", "en")
        decoder.start = AsyncMock(side_effect=RuntimeError("Missing accelerator"))
        with self.assertRaises(RuntimeError):
            await decoder.prepare()
        decoder.start.assert_awaited_once_with("npu")


if __name__ == "__main__":
    unittest.main()
