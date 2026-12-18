# Duplex

Save microphone and computer playback to one private, timestamped Markdown file on Ubuntu 26.04 with PipeWire. Start and stop recording explicitly. Get everyone’s permission first. The playback track includes all sound routed to the selected output.

## Record

Run `./setup` once with internet access. This builds [whisper.cpp](https://github.com/ggml-org/whisper.cpp#amd-ryzen-ai-npu-support) and downloads multilingual Whisper small, Silero VAD, [AMD’s encoder](https://huggingface.co/amd/whisper-small-onnx-npu) and local runtime libraries into the ignored `.local/` directory. Requires Git, curl, a C++ compiler, Make, CMake or uv, Python 3.11+, libseccomp and PipeWire tools. It makes no system or driver changes.

```bash
cd ~/Git/duplex
./duplex.py check
./duplex.py record
```

Wait for the recording message. Press **Ctrl+C** once to stop and let the last words finish. Look in `transcripts/` for the new Markdown file. The default name uses local date and time. Files are created exclusively with owner-only permissions. Existing files are never overwritten.

- `./duplex.py check --backend npu` runs the included JFK sample and silence through the AMD backend with CPU fallback disabled. This check uses no live audio.
- `./duplex.py record --language en -o transcripts/planning.md` fixes the language for short English turns. Use `fr` for French. The default detects language per speech window.
- `./duplex.py devices` shows PipeWire names. Use `--mic NAME` and `--sink NAME` if a call uses different devices from the defaults. Use the actual output node name, without a monitor suffix. Headphones help prevent microphone echo. A Bluetooth headset may switch profiles when its mic opens. To preserve playback quality, select the laptop mic explicitly.
- `./duplex.py record --seconds 60` stops automatically after one minute.

## Reliability and privacy

Recording uses two local PipeWire streams and one persistent, lower-priority recognition process. A Linux seccomp filter only permits Unix sockets after startup, including in child processes. There is no cloud service or calendar lookup. Audio is buffered in memory. Transcripts and runtime logs stay out of Git by default. Keep custom output paths in a private, ignored directory.

The AMD build offloads the encoder using FlexML and XRT. Decoding still uses the CPU. Automatic mode reports a CPU fallback on initialization failure and retries the same audio on CPU if the NPU worker crashes or times out. Use `--backend cpu` to skip the accelerator. The two builds have separate diagnostic logs in `.local/`. If setup fails during the AMD steps, `./setup --cpu` prepares just the local CPU path.

Duplex looks for a quiet cut between 12 and 15 seconds, skips windows without detected speech and merges results by elapsed time. It syncs each published entry to disk, reports gaps, retries lost streams and stops on a prolonged backlog. Sudden termination can lose pending speech. Time labels are approximate. Whisper can miss short utterances, split words or produce incorrect text. Labels identify audio routes. Individual participant names are outside this version.

## Tests

```bash
/usr/bin/python3 -m unittest -v
./duplex.py check --backend cpu
./duplex.py check --backend npu
```
