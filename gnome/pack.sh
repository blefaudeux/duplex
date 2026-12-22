#!/bin/bash
# Package the path of this checkout. No models or recordings go in the ZIP.
set -euo pipefail
cd "$(dirname "$0")/.."
backend=${1:-npu}
dest=${2:-"$PWD/.local/extensions"}
root=${3:-"$PWD"}
case "$backend" in
    npu) command=("$root/duplex-npu" --desktop) ;;
    cpu) command=("$root/duplex" --backend cpu) ;;
    *) echo 'Use BACKEND=npu or BACKEND=cpu' >&2; exit 2 ;;
esac
mkdir -p "$dest"
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT
cp gnome/metadata.json gnome/extension.js gnome/*.gschema.xml "$stage/"
/usr/bin/python3 -c 'import json,sys; print("export const launcher = " + json.dumps(sys.argv[1:]) + ";")' \
    "${command[@]}" >"$stage/checkout.js"
if [[ $backend == npu && ${PARAKEET:-0} == 1 ]]; then
    echo 'export const hasParakeet = true;' >>"$stage/checkout.js"
else
    echo 'export const hasParakeet = false;' >>"$stage/checkout.js"
fi
gnome-extensions pack --force --schema=org.gnome.shell.extensions.duplex.gschema.xml --extra-source=checkout.js --out-dir="$dest" "$stage"
