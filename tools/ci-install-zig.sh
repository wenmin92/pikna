#!/usr/bin/env bash
# CI helper for the self-hosted Linux runners: make zig and cargo-zigbuild available, downloading each only when
# the pinned version is not already there.
#
#   tools/ci-install-zig.sh
#
# Why: the release binary is built with `cargo zigbuild --target <triple>.2.28`, which pins the glibc symbol
# versions at the floor (Issue #14; tools/size-gate.ps1 does it when PIKNA_GLIBC_FLOOR is set, and
# tools/glibc-gate.sh checks the result). The runners are long-lived machines and their accounts have no sudo, so
# everything goes under $PIKNA_TOOLS_DIR (default ~/.local): zig into zig-<cpu>-linux-<version>/, cargo-zigbuild
# into bin/. Versions and SHA-256 sums are pinned here (zig's from https://ziglang.org/download/index.json,
# cargo-zigbuild's from PyPI), so what runs is the file that was checked. A step that finds the right versions
# already installed downloads nothing: the runners share a link of about 1 MB/s (the Windows runner and the
# x86_64 WSL runner are one machine), and zig alone is 50 to 57 MB. A download that gets cut off is kept as
# $PIKNA_TOOLS_CACHE/<file>.part (default ~/.local/.cache) and continued by the next try or the next run; a file
# dropped into that directory by hand (downloaded on another machine, say) is used if its sum is right.
#
# Under GitHub Actions the two directories are appended to $GITHUB_PATH for the steps that follow.
# To move to a new version: change the variables below, the sums go with them, and the old directory can be deleted.
set -euo pipefail

zig_version=0.17.1
zigbuild_version=0.24.1

case "$(uname -m)" in
  x86_64)
    cpu=x86_64
    zig_sha256=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
    wheel_url=https://files.pythonhosted.org/packages/19/bd/5476661915fd4fb8bc6eb439ac2c3682a6454cfd3efb0365832e02897556/cargo_zigbuild-0.24.1-py3-none-manylinux1_x86_64.manylinux_2_5_x86_64.whl
    wheel_sha256=238a1ab54a95053a4eadc34775c81f795a8ad75f80bfed63f3f445f518102375
    ;;
  aarch64 | arm64)
    cpu=aarch64
    zig_sha256=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795
    wheel_url=https://files.pythonhosted.org/packages/98/74/69f6f26cb6ba003c3946940afe69828354a8c78781b74651b550851f58e3/cargo_zigbuild-0.24.1-py3-none-manylinux2014_aarch64.manylinux_2_17_aarch64.whl
    wheel_sha256=07c5e3dcddf208500462ec927c556bb306cca2b533b0abe29446bffb63767b85
    ;;
  *)
    echo "unsupported machine: $(uname -m)" >&2
    exit 1
    ;;
esac

prefix=${PIKNA_TOOLS_DIR:-$HOME/.local}
zig_name=zig-$cpu-linux-$zig_version
zig_dir=$prefix/$zig_name
bin_dir=$prefix/bin
cache=${PIKNA_TOOLS_CACHE:-$prefix/.cache}
mkdir -p "$prefix" "$bin_dir" "$cache"

work=$(mktemp -d "$prefix/.install.XXXXXX")
trap 'rm -rf "$work"' EXIT

# fetch URL NAME SHA256: put the checked file at $cache/NAME. A file already there with the right sum is used as is
# (so a download made by hand on another machine can simply be dropped in). Otherwise download it, three tries,
# and keep what was received when the link drops (NAME.part) so that the next try, or the next run, continues
# from there: at 1 MB/s zig is a minute, but the link has been much slower than that.
fetch() {
  local url=$1 name=$2 sha256=$3 file part try status
  file=$cache/$name
  part=$cache/$name.part
  if [ -f "$file" ]; then
    if echo "$sha256  $file" | sha256sum --check --status; then
      echo "using the file already at $file"
      return 0
    fi
    echo "ignoring $file: checksum mismatch" >&2
    rm -f "$file"
  fi
  for try in 1 2 3; do
    status=0
    curl --fail --silent --show-error --location --connect-timeout 30 --max-time 900 \
      --continue-at - --output "$part" "$url" || status=$?
    if [ "$status" -eq 0 ]; then
      if echo "$sha256  $part" | sha256sum --check --status; then
        mv "$part" "$file"
        return 0
      fi
      echo "checksum mismatch for $url (try $try)" >&2
      rm -f "$part"
    else
      echo "download failed: $url (curl exit $status, try $try)" >&2
      case "$status" in
        # connection trouble or the time limit: what was received so far is good, the next try continues from it
        7 | 18 | 28 | 52 | 55 | 56) ;;
        # anything else (the server will not resume, a bad range...): start over
        *) rm -f "$part" ;;
      esac
    fi
    sleep $((try * 10))
  done
  echo "giving up on $url" >&2
  return 1
}

if [ -x "$zig_dir/zig" ] && [ "$("$zig_dir/zig" version)" = "$zig_version" ]; then
  echo "zig $zig_version is already at $zig_dir"
else
  echo "downloading zig $zig_version ($cpu)"
  fetch "https://ziglang.org/download/$zig_version/$zig_name.tar.xz" "$zig_name.tar.xz" "$zig_sha256"
  tar -xJf "$cache/$zig_name.tar.xz" -C "$work"
  rm -rf "$zig_dir"
  mv "$work/$zig_name" "$zig_dir"
  rm -f "$cache/$zig_name.tar.xz"
fi

if [ -x "$bin_dir/cargo-zigbuild" ] && "$bin_dir/cargo-zigbuild" --version 2>/dev/null | grep -qF "$zigbuild_version"; then
  echo "cargo-zigbuild $zigbuild_version is already at $bin_dir"
else
  echo "downloading cargo-zigbuild $zigbuild_version ($cpu)"
  wheel_name=${wheel_url##*/}
  fetch "$wheel_url" "$wheel_name" "$wheel_sha256"
  # a wheel is a zip; the program sits in <name>.data/scripts/
  python3 - "$cache/$wheel_name" "$work/cargo-zigbuild" <<'PY'
import sys
import zipfile

wheel, out = sys.argv[1:3]
with zipfile.ZipFile(wheel) as z:
    names = [n for n in z.namelist() if n.endswith(".data/scripts/cargo-zigbuild")]
    if len(names) != 1:
        sys.exit("expected exactly one cargo-zigbuild in the wheel, found: %s" % names)
    with open(out, "wb") as f:
        f.write(z.read(names[0]))
PY
  chmod +x "$work/cargo-zigbuild"
  mv "$work/cargo-zigbuild" "$bin_dir/cargo-zigbuild"
  rm -f "$cache/$wheel_name"
fi

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$zig_dir" >> "$GITHUB_PATH"
  echo "$bin_dir" >> "$GITHUB_PATH"
fi
export PATH="$zig_dir:$bin_dir:$PATH"
echo "zig $(zig version), $(cargo-zigbuild --version)"
