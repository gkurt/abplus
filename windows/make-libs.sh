#!/bin/bash
# Makes the .lib files that `blood build` and rustc ask lld-link for, from mingw-w64's .def files (shipped with zig)
# and from shim/. Uses nothing of Microsoft's. Usage: make-libs.sh x64|arm64
set -euo pipefail
W="$(cd "$(dirname "$0")" && pwd)"; A=$1; O="$W/../target/windows/lib-$A"
B=${LLVM_BIN:-/opt/homebrew/opt/llvm@19/bin}; M=${MINGW:-$HOME/.zvm/0.16.0/lib/libc/mingw}
case $A in x64) T=x86_64-pc-windows-msvc; D=i386:x86-64; P=__x86_64__; S=x64.S;; arm64) T=aarch64-pc-windows-msvc; D=arm64; P=__aarch64__; S=arm64.S;; esac
rm -rf "$O"; mkdir -p "$O/tmp"
def() { # def OUT NAME: OUT.lib from NAME.def or NAME.def.in
  if [ -f "$M/lib-common/$2.def" ]; then cp "$M/lib-common/$2.def" "$O/tmp/$1.def"
  else "$B/clang" -w -E -P -undef -x c -D$P -I"$M/def-include" "$M/lib-common/$2.def.in" -o "$O/tmp/$1.def"; fi
  sed -E -i "" "s/@[0-9]+( DATA)?\$/\1/" "$O/tmp/$1.def"  # only 32-bit names carry @bytes
  "$B/llvm-dlltool" -m $D -d "$O/tmp/$1.def" -l "$O/$1.lib"
}
def kernel32 kernel32; def bcrypt bcrypt; def ws2_32 ws2_32; def ntdll ntdll; def userenv userenv; def dbghelp dbghelp; def shell32 shell32
# WebView2's loader asks for these three.
def advapi32 advapi32; def ole32 ole32
"$B/llvm-lib" /nologo /llvmlibempty /out:"$O/uuid.lib"
# The updater's downloads ask for these.
def secur32 secur32; def crypt32 crypt32; def version version
def synchronization api-ms-win-core-synch-l1-2-0
# vcruntime140.dll is not part of Windows, but ucrtbase.dll is and exports the same functions.
def ucrt ucrtbase
for f in tls misc dllmain exemain atexit stdio loader; do "$B/clang-cl" --target=$T /nologo /O2 /Zl /GS- /w -ffreestanding /c /Fo"$O/tmp/$f.obj" -- "$W/shim/$f.c"; done
"$B/clang" --target=$T -c "$W/shim/$S" -o "$O/tmp/arch.obj"
"$B/llvm-lib" /nologo /out:"$O/msvcrt.lib" "$O"/tmp/{tls,misc,dllmain,exemain,atexit,loader,arch}.obj
"$B/llvm-lib" /nologo /out:"$O/legacy_stdio_definitions.lib" "$O/tmp/stdio.obj"
cp "$O/ucrt.lib" "$O/vcruntime.lib"
"$B/llvm-lib" /nologo /llvmlibempty /out:"$O/oldnames.lib"  # clang always asks for it; nothing uses it
ls -la "$O"
