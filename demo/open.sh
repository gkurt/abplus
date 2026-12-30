#!/bin/sh
# Starts AB+ in the demo folder: demo/open.sh [--home FOLDER] [FILE…]. Files are relative to the folder. ABP names another program.
set -eu
folder=''
if [ "${1:-}" = --home ]; then folder=$2; shift 2; fi
if [ -z "$folder" ]; then
  if [ "$(uname)" = Darwin ]; then folder="/Users/Shared/AB+ Demo/maya"; else folder="${TMPDIR:-/tmp}/abplus-demo/maya"; fi
fi
[ -e "$folder/.made-by-demo" ] || { echo "There is no demo in $folder. Make it with demo/make.sh" >&2; exit 1; }
if [ "$(uname)" = Darwin ]; then
  settings="$folder/Library/Application Support/AB+/settings.txt"
  program=${ABP:-/Applications/AB+.app/Contents/MacOS/abp}
else
  settings="$folder/.config/abplus/settings.txt"
  program=${ABP:-$(command -v abp || true)}
fi
case $program in /* | '') ;; *) program=$PWD/$program ;; esac
[ -x "$program" ] || { echo "AB+ is not at ${program:-abp}. Set ABP to where it is" >&2; exit 1; }
cd "$folder"
mkdir -p "$folder/.cache/tmp"
# Only what a program needs is handed on, because the rest can name the person.
exec env -i HOME="$folder" ABP_SETTINGS="$settings" ABP_DEMO=1 USER=maya LOGNAME=maya SHELL=/bin/zsh TZ=UTC \
  PATH=/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin LANG="${LANG:-en_GB.UTF-8}" TMPDIR="$folder/.cache/tmp" \
  ${DISPLAY:+DISPLAY="$DISPLAY"} ${WAYLAND_DISPLAY:+WAYLAND_DISPLAY="$WAYLAND_DISPLAY"} ${XDG_RUNTIME_DIR:+XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR"} \
  ${XAUTHORITY:+XAUTHORITY="$XAUTHORITY"} "$program" "$@"
