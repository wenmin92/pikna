#!/usr/bin/env bash
# glibc gate: fail when a Linux binary asks for a newer glibc than the floor we promise, or links a library
# that a plain Linux install may not have.
#
#   tools/glibc-gate.sh path/to/pikna [floor]     (floor: the argument, else $PIKNA_GLIBC_FLOOR, else 2.28)
#
# A dynamically linked binary records the glibc symbol versions it was built against, and the highest one
# decides which systems can start it. A plain `cargo build` on a fresh build machine asks for that machine's
# glibc: the CI binaries once needed GLIBC_2.43 and did not start on Ubuntu 24.04 (Issue #14). The release binary
# is therefore built with `cargo zigbuild --target <triple>.<floor>` (tools/size-gate.ps1 does it when
# PIKNA_GLIBC_FLOOR is set), which pins the versions at or below the floor. This script is the check that keeps
# it true: an upgraded build machine, or a dropped zig step, turns the gate red instead of shipping a binary that
# only starts on the newest distributions.
#
# It also checks the list of shared libraries: only glibc's own may be needed. Anything else (libgcc_s and
# libstdc++ are what a native build of the C++ parts brings along) is missing on some minimal installs.
# The window system and keyboard libraries (X11, Wayland, libxkbcommon) and libheif are opened at run time with
# dlopen, so they do not appear here; docs/install.md lists them.
set -euo pipefail
export LC_ALL=C

bin=${1:-}
floor=${2:-${PIKNA_GLIBC_FLOOR:-2.28}}
if [ -z "$bin" ]; then
  echo "usage: tools/glibc-gate.sh path/to/binary [floor]" >&2
  exit 2
fi
[ -f "$bin" ] || { echo "FAIL  binary not found: $bin"; exit 1; }
command -v readelf >/dev/null 2>&1 || { echo "FAIL  readelf is not installed (it comes with binutils)"; exit 1; }

# version_le A B: A <= B, comparing as version numbers (2.9 < 2.28 < 2.43)
version_le() { [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n 1)" = "$2" ]; }

# name@GLIBC_x.y for every symbol the binary imports from glibc (GLIBC_PRIVATE is not a version, the digit rules it out)
symbols=$(readelf --dyn-syms --wide "$bin" | grep -o '[A-Za-z0-9_.]*@GLIBC_[0-9][0-9.]*' | sort -u || true)
if [ -z "$symbols" ]; then
  echo "FAIL  $bin asks for no glibc symbol version: is it a dynamically linked glibc binary?"
  exit 1
fi
highest=$(printf '%s\n' "$symbols" | sed 's/.*@GLIBC_//' | sort -V | tail -n 1)

failed=0
if version_le "$highest" "$floor"; then
  echo "OK    $(basename "$bin"): highest glibc symbol version GLIBC_$highest, floor GLIBC_$floor"
else
  failed=1
  echo "FAIL  $(basename "$bin"): needs GLIBC_$highest, newer than the floor GLIBC_$floor"
  # the symbols above the floor, newest first (no `| head`: it would end the pipeline early and pipefail would
  # turn that into a failure of the script itself)
  over=$(printf '%s\n' "$symbols" | while read -r symbol; do
    version=${symbol##*@GLIBC_}
    version_le "$version" "$floor" || echo "$version $symbol"
  done | sort -rV | sed 's/^[^ ]* //')
  count=$(printf '%s\n' "$over" | wc -l)
  echo "      symbols that ask for more than the floor, newest first ($count):"
  printf '%s\n' "$over" | sed -n '1,12p' | sed 's/^/        /'
  if [ "$count" -gt 12 ]; then
    echo "        ... and $((count - 12)) more"
  fi
  echo "      build it with: PIKNA_GLIBC_FLOOR=$floor pwsh tools/size-gate.ps1   (needs zig and cargo-zigbuild)"
fi

needed=$(readelf -d "$bin" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
unexpected=""
for lib in $needed; do
  case "$lib" in
    libc.so.6 | libm.so.6 | libpthread.so.0 | libdl.so.2 | librt.so.1 | libutil.so.1 | ld-linux-*.so.*) ;;
    *) unexpected="$unexpected $lib" ;;
  esac
done
if [ -n "$unexpected" ]; then
  failed=1
  echo "FAIL  needs libraries that are not part of glibc:$unexpected"
fi
echo "      needs: $(printf '%s' "$needed" | tr '\n' ' ')"

exit "$failed"
