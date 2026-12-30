#!/bin/sh
# Writes the home folder of Maya Halvorsen, who doesn't exist: demo/make.sh [--today 2027-03-05] [--jobs 6] [--no-films] [FOLDER]
# It takes a few minutes and about 400 MB. A folder that is there is replaced, if this script has made it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)

today='' jobs='' films=1 folder=''
while [ $# -gt 0 ]; do
  case $1 in
    --today) today=$2; shift 2 ;;
    --jobs) jobs=$2; shift 2 ;;
    --no-films) films=0; shift ;;
    -h | --help) sed -n '2,3s/^# //p' "$0"; exit ;;
    -*) echo "Unknown option $1" >&2; exit 2 ;;
    *) folder=$1; shift ;;
  esac
done
if [ -z "$folder" ]; then
  if [ "$(uname)" = Darwin ]; then folder="/Users/Shared/AB+ Demo/maya"; else folder="${TMPDIR:-/tmp}/abplus-demo/maya"; fi
fi
case $folder in /*) ;; *) folder="$PWD/$folder" ;; esac

mark=.made-by-demo
if [ -e "$folder" ] && [ -n "$(ls -A "$folder")" ] && [ ! -e "$folder/$mark" ]; then
  echo "$folder has files that this script didn't make, so it is left alone." >&2
  exit 1
fi

venv=${ABP_DEMO_VENV:-$here/.venv}
if [ ! -x "$venv/bin/python" ]; then
  python=''
  # The packages come ready made only for some versions.
  for p in python3.14 python3.13 python3.12 python3.15 python3; do
    if command -v "$p" > /dev/null && "$p" -c 'import sys; sys.exit(sys.version_info < (3, 12))'; then python=$p; break; fi
  done
  [ -n "$python" ] || { echo "Python 3.12 or newer is needed" >&2; exit 1; }
  "$python" -m venv "$venv"
fi
if ! cmp -s "$here/requirements.txt" "$venv/installed.txt"; then
  "$venv/bin/pip" install --quiet --disable-pip-version-check --only-binary :all: -r "$here/requirements.txt"
  # For one JPEG XL picture. It is not there for every system.
  "$venv/bin/pip" install --quiet --disable-pip-version-check --only-binary :all: pillow-jxl-plugin==1.3.8 2> /dev/null || true
  cp "$here/requirements.txt" "$venv/installed.txt"
fi

# Moved by whole weeks, so that the days of the week still fit.
shift_days=0
if [ -n "$today" ]; then
  shift_days=$("$venv/bin/python" -c 'import sys, datetime as d; print((d.date.fromisoformat(sys.argv[1]) - d.date(2026, 12, 18)).days // 7 * 7)' "$today")
fi
if [ -z "$jobs" ]; then
  jobs=$(($(getconf _NPROCESSORS_ONLN) - 2))
  [ "$jobs" -gt 8 ] && jobs=8
  [ "$jobs" -lt 1 ] && jobs=1
fi

rm -rf "$folder"
mkdir -p "$folder"
touch "$folder/$mark"
cd "$here"
# All times are in UTC, so the same files come out everywhere.
TZ=UTC LC_ALL=C.UTF-8 PYTHONDONTWRITEBYTECODE=1 PYTHONHASHSEED=0 OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 VECLIB_MAXIMUM_THREADS=1 \
  ABP_DEMO_ROOT="$folder" ABP_DEMO_SHIFT="$shift_days" ABP_DEMO_JOBS="$jobs" ABP_DEMO_FILMS="$films" \
  ABP_DEMO_FFMPEG="$(command -v ffmpeg || true)" nice "$venv/bin/python" -m maker
echo "Look at it with demo/open.sh, and check it with demo/check.sh"
