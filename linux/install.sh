#!/bin/sh
# Installs AB+ from this folder for you alone, in ~/.local, or in the folder that PREFIX names: ./install.sh
# ./install.sh remove takes it away again. bin/abp also runs from here without being installed.
set -eu
cd "$(dirname "$0")"
case "${1:-}" in "" | remove) ;; *) echo "Use ./install.sh or ./install.sh remove" >&2; exit 2 ;; esac
to=${PREFIX:-$HOME/.local}
files=$(find bin share -type f)
if [ "${1:-}" = remove ]; then
  for f in $files; do rm -f "$to/$f"; done
  rmdir "$to/share/doc/abplus" 2>/dev/null || true
else
  for f in $files; do
    mkdir -p "$to/$(dirname "$f")"
    # A program that runs can't be written over, but it can be replaced.
    rm -f "$to/$f"
    cp -p "$f" "$to/$f"
  done
  # A desktop may not look for programs in that folder.
  entry=$to/share/applications/local.lab.abplus.desktop
  sed -e "s|^Exec=abp|Exec=\"$to/bin/abp\"|" -e "s|^TryExec=abp|TryExec=$to/bin/abp|" "share/applications/local.lab.abplus.desktop" > "$entry"
fi
for run in "update-mime-database $to/share/mime" "update-desktop-database $to/share/applications" "gtk-update-icon-cache -qtf $to/share/icons/hicolor"; do
  if command -v "${run%% *}" >/dev/null; then $run >/dev/null 2>&1 || true; fi
done
[ "${1:-}" = remove ] && echo "AB+ is removed. Its settings are in ~/.config/abplus." && exit
echo "AB+ is installed in $to."
case ":$PATH:" in *":$to/bin:"*) ;; *) echo "Add $to/bin to your PATH for the command abp." ;; esac
