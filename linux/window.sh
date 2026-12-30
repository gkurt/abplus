#!/bin/bash
# Opens files in a real window on a display without a screen, presses keys and takes a picture. Runs inside the container:
# linux/run.sh linux/window.sh out.png samples/people.csv [-- ctrl+comma …]
set -euo pipefail
out=$1; shift
files=()
while [ $# -gt 0 ] && [ "$1" != -- ]; do files+=("$1"); shift; done
[ $# -gt 0 ] && shift
home=$(mktemp -d)
export DISPLAY=:7 XDG_CONFIG_HOME="$home"
Xvfb :7 -screen 0 1400x900x24 >/dev/null 2>&1 & started=($!)
trap 'kill "${started[@]}" 2>/dev/null || true; rm -rf "$home"' EXIT
sleep 1
openbox >/dev/null 2>&1 & started+=($!)
sleep 1
/target/release/abp "${files[@]}" & app=$!
started+=($app)
sleep 4
for key in "$@"; do xdotool key "$key"; sleep 1; done
sleep 1
import -window root "$out"
kill -0 "$app"
