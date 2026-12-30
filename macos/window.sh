#!/bin/zsh
# Opens files in a real window behind all others, clicks and presses keys there, and takes a picture. Needs `cargo build --release`.
# It doesn't take the mouse, the keyboard, the focus or the clipboard, so the Mac can be used meanwhile.
# macos/window.sh out.png copy.png -- key:h wait drag:350,260,436,313 key:cmd+s
#
# One step a second: wait, click:x,y double:x,y right:x,y move:x,y drag:x,y,x,y, hold:x,y,x,y (waits before it moves) and key:name.
# Those with the mouse can hold keys, as in cmd+click:x,y. early: is a click whose keys are let go before the button.
# A drag out of the window goes nowhere, and what is in it is printed. With WINDOW_DRAG_HANGS=1 it never ends.
# WINDOW_SETTINGS has more lines for the settings, such as "theme=dark". Files that are edited are changed, so give it copies.
set -euo pipefail
cd "${0:A:h}/.."
out=$1; shift
files=()
while [ $# -gt 0 ] && [ "$1" != -- ]; do files+=("$1"); shift; done
[ $# -gt 0 ] && shift
home=$(mktemp -d)
app=
trap '[ -z "$app" ] || kill $app 2>/dev/null || true; rm -rf "$home"' EXIT
clang -fobjc-arc -Wno-deprecated-declarations -dynamiclib macos/window.m -o "$home/window.dylib" -framework AppKit -framework ApplicationServices -framework WebKit
printf 'theme=light\nmenu_bar=false\nreopen=false\nupdates=false\npanel=false\n%s\n' "${WINDOW_SETTINGS:-}" > "$home/settings.txt"
: > "$home/said"
WINDOW_STEPS=${(F)@} DYLD_INSERT_LIBRARIES="$home/window.dylib" ABP_SETTINGS="$home/settings.txt" target/release/abp "${files[@]}" > "$home/said" & app=$!
for i in {1..$(( ($# + 15) * 5 ))}; do
    # Works for a Mac that nobody uses, too.
    [ "$(lsappinfo info -only pid "$(lsappinfo front)" | tr -dc 0-9)" != $app ] || { echo "The app came to the front" >&2; exit 1; }
    number=$(sed -n 's/^window //p' "$home/said")
    [ -z "$number" ] || break
    kill -0 $app
    sleep 0.2
done
sleep 1
screencapture -x -o -l"${number:?The window did not open}" "$out"
