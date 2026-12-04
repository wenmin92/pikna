#!/usr/bin/env bash
# Smoke test of the macOS application bundle (macOS only).
#
#   tools/smoke-macos.sh [path/to/Pikna.app]        (default: target/macos/Pikna.app)
#
# Checks the bundle the way Launch Services will read it: Info.plist is valid and names the executable and icon that
# are really there, the document types cover the formats Pikna opens and have a Chinese name each, the icon is a valid
# ICNS (Apple's own iconutil unpacks it), the signature verifies, and the binary inside runs and converts a picture.
#
# It does not start the graphical interface: a CI Mac has someone's desktop on it. Opening a file through
# Finder's "Open With" or dropping one on the Dock icon is therefore not driven here (docs/quality.md).
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
app=${1:-$root/target/macos/Pikna.app}
[ -d "$app" ] || { echo "bundle not found: $app" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

plist=$app/Contents/Info.plist
exe=$app/Contents/MacOS/pikna
failures=0
ok() { echo "ok    $1"; }
bad() { echo "FAIL  $1"; failures=$((failures + 1)); }
expect() { # expect "description" command...
  local what=$1
  shift
  if "$@" >/dev/null 2>&1; then ok "$what"; else bad "$what"; fi
}
# PLISTBUDDY lets the script itself be tried on a machine without macOS (with a stand-in)
plist_value() { "${PLISTBUDDY:-/usr/libexec/PlistBuddy}" -c "Print :$1" "$plist"; }

expect "Info.plist is valid" plutil -lint "$plist"
expect "the executable named by CFBundleExecutable exists and is executable" \
  test -x "$app/Contents/MacOS/$(plist_value CFBundleExecutable)"
expect "the icon named by CFBundleIconFile exists" \
  test -s "$app/Contents/Resources/$(plist_value CFBundleIconFile).icns"
expect "the package type is APPL" test "$(plist_value CFBundlePackageType)" = APPL
expect "the bundle identifier is reverse-DNS" bash -c '[[ $1 =~ ^[a-z0-9.-]+$ ]]' _ "$(plist_value CFBundleIdentifier)"
expect "high-resolution rendering is declared" test "$(plist_value NSHighResolutionCapable)" = true

# The version in Info.plist is the one the binary reports, and no placeholder is left
reported=$("$exe" --version | head -n 1 | awk '{print $2}')
expect "CFBundleShortVersionString is the binary's version ($reported)" \
  test "$(plist_value CFBundleShortVersionString)" = "$reported"
expect "CFBundleVersion is the binary's version" test "$(plist_value CFBundleVersion)" = "$reported"
expect "no placeholder is left in Info.plist" bash -c '! grep -q "@VERSION@" "$1"' _ "$plist"

# Document types: the generic image type, and a spread of formats from every corner of the table
plist_value CFBundleDocumentTypes >"$tmp/types.txt"
expect "document types include public.image" grep -q 'public.image' "$tmp/types.txt"
expect "document types include public.folder (folders can be dropped on the Dock icon)" \
  grep -q 'public.folder' "$tmp/types.txt"
# -w: "png" must be an extension of its own, not the tail of "apng"
for ext in png jpg heic webp svg psd exr dds cbz zip; do
  expect "document types include .$ext" grep -qw -- "$ext" "$tmp/types.txt"
done

# Languages: the development region is English and so are the type names in Info.plist; the Chinese names live in
# zh-Hans.lproj/InfoPlist.strings and are looked up by the English name, so every type name needs a line there. Whether
# Finder really shows them on a Chinese system is not checked here (nobody has looked: docs/limitations.md).
expect "the development region is English" test "$(plist_value CFBundleDevelopmentRegion)" = en
plist_value CFBundleLocalizations >"$tmp/localizations.txt"
expect "both languages are declared (en, zh-Hans)" \
  bash -c 'grep -qw en "$1" && grep -qw zh-Hans "$1"' _ "$tmp/localizations.txt"
names=$app/Contents/Resources/zh-Hans.lproj/InfoPlist.strings
expect "the Chinese names file is valid" plutil -lint "$names"
awk -F' = ' '/CFBundleTypeName = /{print $2}' "$tmp/types.txt" | sort -u >"$tmp/type-names.txt"
expect "there are document type names to look up" test -s "$tmp/type-names.txt"
untranslated=0
while IFS= read -r name; do
  grep -qF -- "\"$name\" = \"" "$names" || { echo "      no Chinese name for: $name"; untranslated=$((untranslated + 1)); }
done <"$tmp/type-names.txt"
expect "every document type name has a Chinese name" test "$untranslated" -eq 0

# The icon is a valid ICNS: iconutil is Apple's own reader
expect "iconutil unpacks the icon" iconutil --convert iconset --output "$tmp/pikna.iconset" \
  "$app/Contents/Resources/pikna.icns"
for name in icon_16x16 icon_32x32 icon_128x128 icon_256x256 icon_512x512; do
  expect "the icon has $name.png" test -s "$tmp/pikna.iconset/$name.png"
done

expect "the bundle's signature verifies" codesign --verify --strict "$app"
expect "the binary is a 64-bit Mach-O executable" bash -c 'file "$1" | grep -q "Mach-O 64-bit executable"' _ "$exe"
expect "the licence is in the bundle" test -s "$app/Contents/Resources/LICENSE"

# The binary inside runs, and converts a picture (no window involved)
fixture=$root/crates/pikna/tests/fixtures/quad.png
if [ -f "$fixture" ]; then
  expect "the bundled binary converts a picture" "$exe" convert "$fixture" -o "$tmp/out.jpg"
  expect "... and writes a JPEG" bash -c 'file "$1" | grep -q "JPEG image data"' _ "$tmp/out.jpg"
else
  echo "note: $fixture not found; skipping the conversion check"
fi

# Text recognition goes through Apple's Vision framework (a JavaScript for Automation script run by osascript, so no
# window and no extra install): the sample of big block letters must come out as the word it spells. Nothing may be
# left behind in the temporary folder either.
ocr_fixture=$root/crates/pikna/tests/fixtures/ocr-hello.png
if [ -f "$ocr_fixture" ]; then
  ocr_before=$(ls -d "${TMPDIR:-/tmp}"/pikna-ocr-* 2>/dev/null | sort || true)
  expect "Vision reads the block letters of the OCR sample" \
    bash -c 'out=$("$1" ocr "$2" --engine system) && [ "$(printf %s "$out" | tr a-z A-Z)" = HELLO ]' _ "$exe" "$ocr_fixture"
  expect "... and its JSON names the engine and the box" \
    bash -c '"$1" ocr "$2" --engine system --json | grep -q "\"engine\":.*\"lines\":\[{\"text\":\"[Hh][Ee][Ll][Ll][Oo]\",\"x\":"' _ "$exe" "$ocr_fixture"
  # The box of every word is what lets single characters be picked on the picture. Vision only gives it when asked for
  # the box of a range of the text, which is not something this check can insist on: say what happened, do not fail.
  if "$exe" ocr "$ocr_fixture" --engine system --json | grep -q "\"words\":\[{\"text\":\"[Hh][Ee][Ll][Ll][Oo]\",\"x\":"; then
    echo "ok    ... and gives the box of the word, so single characters can be picked"
  else
    echo "note: Vision gave no word boxes; characters are then placed by spreading the line evenly"
  fi
  ocr_after=$(ls -d "${TMPDIR:-/tmp}"/pikna-ocr-* 2>/dev/null | sort || true)
  expect "text recognition leaves no temporary folder behind" test "$ocr_before" = "$ocr_after"
else
  echo "note: $ocr_fixture not found; skipping the text recognition check"
fi

# A pin is a window of its own, kept by a second process (the binary started with a hidden argument). No window is opened
# here: only the refusals that come before any window are checked, wrong usage is exit 2.
expect "pin with nothing to pin is a usage error" \
  bash -c '"$1" pin </dev/null >/dev/null 2>&1; [ $? -eq 2 ]' _ "$exe"
expect "pin with an opacity out of range is a usage error" \
  bash -c '"$1" pin --opacity 5 "$2" </dev/null >/dev/null 2>&1; [ $? -eq 2 ]' _ "$exe" "$tmp/no-such-picture.png"
expect "pin of a file that is not there is a usage error" \
  bash -c '"$1" pin "$2" </dev/null >/dev/null 2>&1; [ $? -eq 2 ]' _ "$exe" "$tmp/no-such-picture.png"

if [ "$failures" -gt 0 ]; then
  echo
  echo "$failures check(s) failed."
  exit 1
fi
echo
echo "all bundle checks passed."
