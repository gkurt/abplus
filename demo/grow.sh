#!/bin/sh
# Lets the log of the tide service grow until Ctrl-C: demo/grow.sh [--rate LINES] [--trouble] [FOLDER]
# --rate says how many lines a second (default 6). With --trouble a gauge goes wrong for a while, with errors and stack traces.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
python=${ABP_DEMO_VENV:-$here/.venv}/bin/python
[ -x "$python" ] || { echo "Run demo/make.sh first" >&2; exit 1; }
cd "$here"
ABP_DEMO_DEFAULT="$(if [ "$(uname)" = Darwin ]; then echo "/Users/Shared/AB+ Demo/maya"; else echo "${TMPDIR:-/tmp}/abplus-demo/maya"; fi)" \
  TZ=UTC PYTHONDONTWRITEBYTECODE=1 exec "$python" -m maker.grow "$@"
