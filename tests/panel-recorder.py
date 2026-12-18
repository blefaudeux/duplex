#!/usr/bin/python3
# Simulated recorder for a private GNOME Shell session. No audio or privileges.
from pathlib import Path
import signal
import sys
import time

if Path(sys.argv[0]).name == "duplex-npu":
    assert sys.argv[1:-1] == ["--desktop", "record", "--output"]
else:
    assert sys.argv[1:-1] == ["--backend", "cpu", "record", "--output"]
path = Path(sys.argv[-1])
assert path.parent == Path.home() / "Documents"
assert path.match("Duplex-*.md")
# Fail the first startup, as if the user declined authentication.
if not path.parent.exists():
    path.parent.mkdir()
    time.sleep(0.25)
    print("Simulated startup rejection (expected in this test)", file=sys.stderr)
    sys.exit(126)
stop = False


def finish(*_):
    global stop
    stop = True


signal.signal(signal.SIGINT, finish)
print("Microphone connected to VirtualMic", file=sys.stderr, flush=True)
print("Speakers connected to VirtualOutput", file=sys.stderr, flush=True)
for _ in range(150):
    if stop:
        time.sleep(0.2)
        with path.open("x") as transcript:
            transcript.write("finished")
        break
    time.sleep(0.1)
else:
    sys.exit(1)

