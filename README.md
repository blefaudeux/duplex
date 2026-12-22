# Duplex

Duplex transcribes the microphone and the audio going to your speakers or headphones into a single timestamped Markdown file. The recorder is a Rust CLI for Ubuntu 26.04 x86-64 with PipeWire and WirePlumber. It prefers the AMD Ryzen AI NPU and can run fully offline after setup.

## Install the GNOME button

The extension targets **GNOME Shell 50 on Ubuntu 26.04 x86-64**. It uses the same local Rust recorder as the CLI. You can install it as your desktop user. The first build needs internet access and several GB of free space. The extension installer prepares both [Whisper models](#choose-a-whisper-model), reusing previously verified downloads. Recording and changing settings work offline.

**Already set up Duplex?** Run `make install-extension` in the checkout to rebuild the recorder and install the NPU button. Use `make install-extension PARAKEET=1` for [Parakeet with Turbo fallback](#parakeet-tdt-v3-on-amd-ryzen-ai), or `make install-extension BACKEND=cpu` for a CPU-only installation.

### Fresh machine

1. Check `gnome-shell --version`. On a GNOME 50 desktop with PipeWire and WirePlumber, install the build and runtime packages.

   ```bash
   sudo apt install build-essential git curl ca-certificates libseccomp2 pipewire-bin wireplumber python3 pkexec util-linux
   ```

2. Install [Rust with Cargo](https://rustup.rs/) (Rust 1.88 or newer) and [uv](https://docs.astral.sh/uv/getting-started/installation/). Open a fresh terminal and verify that `cargo --version`, `uv --version` and `gnome-extensions version` work. Clone into a permanent location.

   ```bash
   git clone https://github.com/blefaudeux/duplex.git ~/Git/duplex
   cd ~/Git/duplex
   ```

3. Choose **one** installation below. Each command builds the app, packages the extension for this checkout, installs it for the current user and asks GNOME to enable it. Run the corresponding check to transcribe a bundled sample without opening a microphone.

   | Hardware | Install | Verify |
   | --- | --- | --- |
   | Compatible AMD Ryzen AI NPU with access to `/dev/accel/accel0` | `make install-extension` | `./duplex-npu check` |
   | AMD Ryzen AI with Parakeet, Turbo and Small | `make install-extension PARAKEET=1` | `./duplex-npu check --model parakeet` |
   | Other x86-64 CPU or no working AMD driver | `make install-extension BACKEND=cpu` | `./duplex check --backend cpu` |

   All three models were [tested on Ryzen AI 7 PRO 450](#ryzen-ai-7-pro-450-results). NPU mode requires the AMD driver and firmware. CPU mode skips AMD downloads and the locked-memory prompt. If the NPU check fails, you can rerun the CPU installation in the same checkout.

4. Look for a microphone in the top bar. If it is missing, log out and back in, then run `gnome-extensions enable duplex@blefaudeux.github.io`. Check `gnome-extensions info duplex@blefaudeux.github.io` if it still does not appear. Make sure user extensions are enabled.

### Choose the model and language

Click **Small · Auto ▾** next to the microphone. The microphone itself still starts or stops recording with one click.

- **Small · Efficient** is the default. **Large v3 Turbo · High quality** uses a bigger encoder. Check its speed with `make benchmark` before using it on a live call. On CPU, start with Small because Turbo can fall behind real time.
- **Parakeet TDT v3** appears with the optional NPU install. The panel shows **Parakeet · Auto**. The language picker now sets the **Turbo fallback language**. You can switch straight back to Turbo with your language choice intact.
- For Whisper, pick **Detect automatically**, **English**, **French**, or open **More languages** for the alphabetical list. If the meeting uses one language, choosing it avoids an extra language detection pass. Cantonese requires Turbo. Switching from Cantonese to Small resets the language to automatic.
- The panel shows the selection for the next recording, for example **Turbo · FR**. GNOME saves both choices locally. Changing them while recording leaves the active session untouched. The Markdown header records the model, backend and language setting used for that session.

### Record from the panel

Get consent first. Click the microphone, approve the graphical memory-limit request if needed, and wait for **a red stop icon and timer**. The timer starts when both audio routes connect. Click again to stop. Wait for **Saving…** to finish before logging out. A notification shows the saved file, for example `~/Documents/duplex/Duplex-2026-12-18_14-30-00.md`. Disabling the extension, including when GNOME disables it at screen lock, requests a stop. Unlocking does not restart recording.

The NPU button uses strict NPU mode. On systems with a low hard limit, the desktop may ask for authorization on each start. Only `/usr/bin/prlimit` runs through `pkexec` to change the launcher's temporary [locked-memory limit](#amd-locked-memory-limit). The recorder runs as you. Canceling authorization prevents capture. CPU mode needs no such authorization. To avoid repeat prompts, see [one-time NPU setup](#use-the-npu-without-repeated-password-prompts).

The extension and CLI save new transcripts in `~/Documents/duplex/`. Duplex creates the folder on first use and leaves existing files in place. Use `--output` to choose another path from the CLI. If you have enabled file synchronization for Documents, your sync service may upload files independently of Duplex.

### Update, move or remove

- Stop recording before updates. Run `git pull --ff-only` and repeat your chosen install command. Log out and back in to reload changed extension code or switch backends.
- Keep the checkout in place. The extension stores its absolute path. On another machine, clone and build there. The ZIP from `make extension` contains the GNOME code, the settings schema and launcher arguments. The binaries and models stay in the checkout.
- Run `make uninstall-extension` to remove the panel button. The checkout and saved Markdown files are preserved.

## Record from a terminal

Get permission from participants first. The playback track includes all sound routed to the chosen output, including notifications and other apps.

```bash
cd ~/Git/duplex
./duplex check
./duplex record
```

For NPU recording on Ubuntu sessions with a low locked-memory limit, use [the NPU launcher](#amd-locked-memory-limit).

Wait for both **Microphone connected** and **Speakers connected**. Press **Ctrl+C** once to finish. Duplex processes pending speech before printing the final path. Open the new file in `~/Documents/duplex/`. It looks like this.

> **00:00:02 · Microphone**
> Let's review the agenda.
>
> **00:00:06 · Speakers**
> Can we start with the release date?

Consecutive speech from one source shares a timestamp if the next segment starts within two seconds of the previous segment ending. Long turns get a paragraph break at the first segment after 30 seconds. A source change, longer pause or recording notice starts a new block. Text is synced to disk as it arrives.

The labels identify audio routes. Duplex does not access your calendar or identify individuals.

| What you want | Command |
| --- | --- |
| Test the NPU with fallback disabled | `./duplex check --backend npu` |
| List audio node names | `./duplex devices` |
| Select specific devices | `./duplex record --mic INPUT_NAME --sink OUTPUT_NAME` |
| Use English and a new filename | `./duplex record --language en -o transcripts/planning.md` |
| Stop automatically after a minute | `./duplex record --seconds 60` |
| Use CPU explicitly | `./duplex record --backend cpu` |

Defaults are resolved when the streams open and again on reconnect. Use the actual output node name, without a monitor suffix. If the meeting app uses different devices, select the same nodes in Duplex. Headphones help prevent microphone echo. Opening a Bluetooth mic may switch a headset into call mode. Selecting the built-in laptop microphone can preserve higher playback quality.

For Whisper, language detection runs per speech window by default. Specifying `--language en` or `--language fr` reduces work and helps with short turns. The first update normally takes 15–20 seconds plus recognition time. Whisper uses a five-candidate beam search, which spends a little more CPU time on ambiguous words. The speech detector accepts shorter and quieter replies, and the recognizer adds half a second of silence after each window to help finish the last word. Times are approximate. Speech recognition can miss brief utterances, split words or produce incorrect text.

## Rebuild or install

Use Rust 1.88 or newer with Cargo and [uv](https://docs.astral.sh/uv/getting-started/installation/). On a fresh Ubuntu desktop the system packages are available with the following command.

```bash
sudo apt install build-essential git curl ca-certificates libseccomp2 pipewire-bin wireplumber
```

From a fresh checkout, run `./setup`. This is the online step. The script builds the Rust application and two native whisper.cpp workers, then leaves `./duplex` ready to run. No system libraries, kernel modules or autostart entries are installed. Allow a few GB of free space for downloads and compilation.

```bash
git clone https://github.com/blefaudeux/duplex.git ~/Git/duplex
cd ~/Git/duplex
./setup
./duplex check --backend npu
```

- `make install` builds and creates a symlink at `~/.local/bin/duplex`. Keep the checkout in place. Override with `make install PREFIX=/desired/path`. `make uninstall` removes only the matching symlink. Use the same prefix for removal.
- `./setup --cpu` skips the AMD build and downloads. Use `--backend cpu` to force CPU on a checkout that already has AMD support.
- `Cargo.lock` pins Rust dependencies. `pyproject.toml`, `.python-version` and `uv.lock` pin the build tools. Setup uses `uv sync --managed-python --locked` with a checkout-local Python installation. CMake runs from `.venv`. AMD FlexML links against the Python 3.12 shared library. Recording requires no activation or uv invocation.
- Setup pins the [whisper.cpp](https://github.com/ggml-org/whisper.cpp/tree/c331e9ca30b539cb5104150cabd654b6d6cd011c) source revision and verifies SHA-256 hashes for [Whisper small](https://huggingface.co/ggerganov/whisper.cpp), [Silero VAD](https://huggingface.co/ggml-org/whisper-vad), the [AMD encoder](https://huggingface.co/amd/whisper-small-onnx-npu), [FlexML](https://github.com/lemonade-sdk/whisper.cpp-rocm/releases/tag/deps) and Ubuntu XRT packages. Downloaded artifacts and caches are ignored by Git.

## Choose a Whisper model

Duplex defaults to Whisper Small. Run `./setup --turbo` to install Small and Large v3 Turbo together, or `./setup --cpu --turbo` for CPU only. The extra downloads are about 1.6 GB for the [Turbo weights](https://huggingface.co/ggerganov/whisper.cpp/blob/fb5ed9369c26eaf08392504d8446da431e0fffb9/ggml-large-v3-turbo.bin) and 743 MB for the [AMD encoder](https://huggingface.co/amd/whisper-large-turbo-onnx-npu/commit/149424fe9377d71dfbd474dddb2aa47bb53076db). Setup verifies both SHA-256 checksums. No downloads happen during recording.

```bash
./setup --turbo
make benchmark
./duplex-npu record --model large-v3-turbo --language en
```

Use `--model small` for the efficient profile or `--model large-v3-turbo` (alias `turbo`) for high quality. Use `--language auto` for automatic detection or a Whisper language code such as `fr`. The chosen model is preserved on retries and recorded in the Markdown header.

`make benchmark` checks both models on the NPU with the same English sample and silence. Use `make benchmark BACKEND=cpu` for CPU. This is a speed and basic recognition check. Compare accuracy on representative speech before choosing a default. If Turbo fails to load, select Small. Strict NPU mode keeps the encoder on the NPU.

## Parakeet TDT v3 on AMD Ryzen AI

To install or update the GNOME option, run `make install-extension PARAKEET=1` and log out and back in. This adds about 1.35 GB of downloads to the Turbo installation. The installer checks speech and silence on the NPU before replacing the extension. If the check fails, see `.local/parakeet-worker.log` and keep using Turbo. A plain `make install-extension` installs the two Whisper choices.

For the CLI alone, use the following commands.

```bash
./setup --parakeet
./duplex-npu check --model parakeet
./duplex-npu record --model parakeet --language en
```

- [NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) detects speech in 25 European languages, including English and French. The language cannot be forced. In the example, `en` applies only to Turbo. For meetings outside Parakeet's language coverage, select Turbo directly.
- If Parakeet fails to load, times out, exits or reports CPU execution, recording switches to **Whisper Large v3 Turbo** for the session. Duplex retries the pending audio, reports the switch and records the actual model in Markdown. The next recording tries your selected model again. Recognition errors alone do not trigger a retry.
- The GNOME NPU launcher and `./duplex-npu` require a working NPU for both models. With `./duplex record --model parakeet --backend auto`, Turbo can also run on CPU. The Parakeet **check** never substitutes Turbo or CPU.
- Setup verifies the [FastFlowLM 1.0.17](https://github.com/ROCm/FastFlowLM/releases/tag/v1.0.17) package, matching headers, XRT development files and [NPU2 model conversion](https://huggingface.co/FastFlowLM/Parakeet-TDT-0.6B-v3-NPU2/tree/77208f6d44ce1f9bfa2462c52cfd6acaca773785) of NVIDIA's [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) weights. It extracts the native library and two kernels locally. No FastFlowLM service is installed or started. The NPU runs the encoder blocks and TDT decoder. The CPU handles voice detection, audio features and parts of attention and projection.

### Ryzen AI 7 PRO 450 results

All three models passed the bundled speech and silence checks on Ubuntu 26.04. Each time below is one run on the same 11-second clip after model loading. Whisper used `--language en` and Parakeet used automatic detection.

| Model | NPU encoder | CPU only |
| --- | ---: | ---: |
| Small | 1.07 s | 3.13 s |
| Large v3 Turbo | 2.14 s | 15.06 s |
| Parakeet TDT v3 | 0.12 s | NPU required |

Parakeet and Turbo produced identical words and punctuation on this clip. Small differed in punctuation. This single-source test does not measure meeting accuracy, simultaneous speakers, or video-call load.

## AMD locked-memory limit

On this Ryzen AI laptop the driver requests a locked 64 MiB mapping while the desktop session allows 8 MiB. A low limit can cause FlexML to report `mmap(... len=67108864 ... flags=8209 ...) failed (err=-11)`. Check your session with `ulimit -l` (KiB). For a temporary limit, use the included launcher from the checkout.

```bash
./duplex-npu check
./duplex-npu record
```

The launcher runs in strict NPU mode. It permits up to 1 GiB of locked memory for the new process and its children. The limit is a ceiling and does not reserve 1 GiB. If your hard limit is lower, it asks for sudo to run only `/usr/bin/prlimit` on its own PID. Duplex runs as your normal user. The limit expires with the process tree. There are no changes to login settings, kernel drivers or other sessions. Never run the recorder itself with sudo.

The regular `./duplex` command never raises limits or asks for administrator privileges. It uses CPU automatically when the NPU is unavailable. Use `./duplex check --backend cpu` for a CPU-only test.

### Use the NPU without repeated password prompts

On Ubuntu, you can give your account a higher **hard** locked-memory limit once. The GNOME button and `./duplex-npu` then raise the **soft** limit for each run without asking for authorization. No rebuild or extension reinstall is needed.

1. In Bash, run `ulimit -Hl` as your normal desktop user. If it prints `1048576` or higher, or `unlimited`, skip to verification. This setting only helps if you already have read/write access to `/dev/accel/accel0`.

2. If the limit is lower, create a [PAM limits rule](https://man7.org/linux/man-pages/man5/limits.conf.5.html) for your login. The command uses your current username and requires administrator access once. If `/etc/security/limits.d/90-duplex.conf` already contains this rule for your username, skip to step 3.

   ```bash
   printf '%s hard memlock 1048576\n' "$(id -un)" | sudo tee -a /etc/security/limits.d/90-duplex.conf
   ```

   The value is 1 GiB in KiB. It reserves no memory. Other processes running as your user can also raise their own soft limit up to this ceiling.

3. **Reboot** so both the login session and the [systemd user manager](https://manpages.ubuntu.com/manpages/resolute/man5/systemd.exec.5.html) pick up the rule. Opening a new terminal alone may leave the old limit in effect.

**Verify** from the checkout in a fresh desktop session.

```bash
ulimit -Hl
./duplex-npu check
```

Expect a hard limit of at least `1048576` KiB or `unlimited`, followed by a successful NPU speech and silence check without a password prompt. The shell's soft limit (`ulimit -Sl`) can still show `8192` KiB. Use the launcher for this check because the plain `./duplex` binary leaves the soft limit unchanged.

**Undo** the change by removing the dedicated file you created and rebooting. If you edited an existing file, remove only the line you added.

```bash
sudo rm /etc/security/limits.d/90-duplex.conf
```

## Hardware and privacy

Rust manages capture, the inference process, recovery and transcript writing. A small C++ adapter in `worker.cpp` uses the pinned whisper.cpp API. The AMD Whisper worker runs the encoder on the NPU through Vitis AI. With Whisper, the CPU handles voice detection and text decoding. GPU acceleration is disabled. Recognition runs at reduced scheduling priority with two inference threads. The same Silero speech detector gates both model families.

`check` uses the bundled JFK speech sample and silence without opening either live audio stream. Check the printed backend. The NPU needs the Linux `amdxdna` driver and read/write access to `/dev/accel/accel0`. Run the strict NPU check from your desktop session. If the device is hidden in a container, the strict check fails. For initialization errors see `.local/npu-worker.log`. Automatic mode reports a CPU fallback and retries a failed window once. The strict mode never switches to CPU.

A Linux seccomp filter restricts socket creation to Unix sockets for the recorder and its children. The local PipeWire connection uses a Unix socket. There is no cloud service or background downloader. Audio stays in memory. Transcripts are created exclusively, with owner-only permissions. Default transcripts live outside the checkout. Runtime logs are ignored by Git. Keep custom paths in a private, ignored directory.

After 15 seconds Duplex looks back five seconds for a pause of at least 300 ms. If speech continues it waits up to five more seconds, then splits at a low-energy point. It preserves every sample across the split, orders segments across both sources and syncs each published entry to disk. Lost streams are retried and marked in the transcript. A prolonged backlog or failed recording is reported. Sudden termination can lose pending speech.

## Tests

```bash
make test
make test-extension
make integration
./duplex check --backend cpu
./duplex check --backend npu
```

`make test` runs Rust tests, rustfmt and Clippy.

Run `make test-extension` as your normal desktop user. It checks both launcher configurations with a simulated recorder. It needs no administrator privileges, audio input or NPU access. For a real hardware check, use `./duplex-npu check` as described [above](#amd-locked-memory-limit).

The test starts a temporary GNOME Shell with a virtual monitor for each package. A virtual pointer clicks the actual button, selects all installed models and multiple languages, and verifies that preferences survive re-enabling the extension. The first simulated recording deliberately fails to check recovery, then the test verifies that stopping or disabling the extension finishes the transcript. The test shell disables calendar events and uses a private D-Bus without service activation.

The default output shows one result per package. A failed panel run prints the captured GNOME log automatically. Run `make test-extension VERBOSE=1` for full logs on success too. Wayland, X11 and graphics messages come from the virtual desktop. Warnings about missing desktop services are expected in the isolated session. Normal recording uses your existing desktop.

The integration test also needs `dbus-run-session` and `pgrep` from Ubuntu packages `dbus-daemon` and `procps`. It creates an isolated PipeWire server with virtual devices, feeds distinct phrases to the two routes, checks the Markdown and file mode, then tests worker loss and Ctrl+C during a short session. It never uses the live microphone or speakers.
