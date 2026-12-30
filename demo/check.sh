#!/bin/sh
# Looks through every file of the demo for anything of a real person: demo/check.sh [--forbid WORD]… [FOLDER]
# It also reads what is inside ZIP, Office, PDF, SQLite, Parquet, font and compressed files, archives in archives, and Git's objects.
# The names to look for come from this account, its Git identity and the computer. --forbid adds others, such as an employer.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
python=${ABP_DEMO_VENV:-$here/.venv}/bin/python
[ -x "$python" ] || { echo "Run demo/make.sh first" >&2; exit 1; }
cd "$here"
ABP_DEMO_DEFAULT="$(if [ "$(uname)" = Darwin ]; then echo "/Users/Shared/AB+ Demo/maya"; else echo "${TMPDIR:-/tmp}/abplus-demo/maya"; fi)" \
  PYTHONDONTWRITEBYTECODE=1 exec "$python" -m maker.check "$@"
