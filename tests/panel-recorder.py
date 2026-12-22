#!/usr/bin/python3
# Simulated recorder for a private GNOME Shell session. No audio or privileges.
from pathlib import Path
import signal
import sys
import time

path = Path(sys.argv[-1])
if Path(sys.argv[0]).name == "duplex-npu":
    prefix = ["--desktop"]
else:
    prefix = ["--backend", "cpu"]
# The first attempt uses defaults, the next starts Turbo in French, then
# a mid-recording preference change applies only to the following launch.
if not path.parent.exists():
    model, language = "small", "auto"
elif not list(path.parent.glob("Duplex-*.md")):
    model, language = "large-v3-turbo", "fr"
elif prefix == ["--desktop"] and len(list(path.parent.glob("Duplex-*.md"))) == 1:
    model, language = "parakeet", "en"
else:
    model, language = "small", "en"
assert sys.argv[1:-1] == prefix + [
    "record", "--model", model, "--language", language, "--output"
]
assert path.parent == Path.home() / "Documents" / "duplex"
assert path.match("Duplex-*.md")
# Fail the first startup, as if the user declined authentication.
if not path.parent.exists():
    path.parent.mkdir(parents=True)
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

