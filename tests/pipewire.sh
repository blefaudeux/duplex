#!/bin/bash
# Test default routing on a private PipeWire server. Never attach physical devices.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
export XDG_RUNTIME_DIR="$tmp" PIPEWIRE_RUNTIME_DIR="$tmp" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state"
unset PIPEWIRE_REMOTE
mkdir -p "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d"
cat > "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/test.conf" <<'CONFIG'
context.objects = [
 { factory = adapter args = {
    factory.name = support.null-audio-sink
    node.name = TestOutput
    media.class = Audio/Sink
    priority.session = 2000
    audio.position = [ FL FR ]
 } }
]
context.modules = [
 { name = libpipewire-module-loopback args = {
    capture.props = { node.name = FeedInput media.class = Audio/Sink audio.position = [ MONO ] priority.session = 10 }
    playback.props = { node.name = TestInput media.class = Audio/Source audio.position = [ MONO ] }
 } }
]
CONFIG
cleanup() {
    for pid in $(jobs -p); do kill "$pid" 2>/dev/null || true; done
    wait || true
    rm -rf "$tmp"
}
trap cleanup EXIT
pipewire >"$tmp/pw.log" 2>&1 &
sleep .4
wireplumber -p policy >"$tmp/wp.log" 2>&1 &
sleep .8
source_id=$(pw-dump | .venv/bin/python -c 'import sys,json; print(next(n["id"] for n in json.load(sys.stdin) if n.get("info",{}).get("props",{}).get("node.name")=="TestInput"))')
wpctl set-default "$source_id"
sleep .3
wpctl inspect @DEFAULT_AUDIO_SOURCE@ | grep -q "node.name = \"TestInput\"" || { cat "$tmp"/*.log; exit 1; }
wpctl inspect @DEFAULT_AUDIO_SINK@ | grep -q "node.name = \"TestOutput\""
# Two different phrases from the same public-domain speech.
sample=.local/whisper/samples/jfk.wav
# Use a private home to exercise the real default and directory creation.
HOME="$tmp/home" "${DUPLEX:-./duplex}" record --seconds 17 --language en &
app=$!
dir="$tmp/home/Documents/duplex"
for i in {1..100}; do test -d "$dir" && break; sleep .1; done
sleep .8
pw-link -l
dd if="$sample" bs=32K iflag=skip_bytes,count_bytes skip=78 count=156800 status=none | pw-play --raw --rate=16000 --channels=1 --format=s16 --target=FeedInput - &
sleep 2
dd if="$sample" bs=32K iflag=skip_bytes skip=160078 status=none | pw-play --raw --rate=16000 --channels=1 --format=s16 --target=TestOutput - &
wait "$app"
sleep .3
if pw-link -l | grep -q pw-record; then echo "Recording streams remained after exit"; exit 1; fi
shopt -s nullglob
files=("$dir"/Duplex-*.md)
[[ ${#files[@]} == 1 ]]
test "$(stat -c %a "$dir")" = 700
cat "${files[0]}"
grep -A1 '· Microphone' "${files[0]}" | grep -iq 'americans'
grep -A1 '· Speakers' "${files[0]}" | grep -iq 'country'
test "$(stat -c %a "${files[0]}")" = 600
# Interrupt a short recording after killing its worker. The application must
# retry buffered speech, finish the last partial window and reap both streams.
"${DUPLEX:-./duplex}" record --mic TestInput --sink TestOutput --language en --backend cpu --seconds 25 -o "$tmp/tail.md" &
app=$!
for i in {1..100}; do test -e "$tmp/tail.md" && break; sleep .1; done
sleep .8
worker=$(pgrep -P "$app" -x worker)
kill -KILL "$worker"
dd if="$sample" bs=32K iflag=skip_bytes,count_bytes skip=78 count=156800 status=none | pw-play --raw --rate=16000 --channels=1 --format=s16 --target=FeedInput -
sleep .5
kill -INT "$app"
wait "$app"
cat "$tmp/tail.md"
grep -A1 '· Microphone' "$tmp/tail.md" | grep -iq 'americans'
if grep -q '· Speakers' "$tmp/tail.md"; then exit 1; fi
grep -q 'Finished at' "$tmp/tail.md"
