#!/usr/bin/env bash
# Smoke test of the built binary on Linux / BSD.
#
#   tools/smoke-linux.sh [path/to/pikna]        (default: target/release/pikna)
#
# - `register` / `unregister` round-trip with XDG_DATA_HOME / XDG_CONFIG_HOME pointed at a temp
#   directory (the real home is never touched). The default-programs list must come back byte for byte.
# - If Xvfb, xdotool and xprop are installed: the window opens, its class is "pikna" and it has an icon; a pin
#   (`pikna pin`) comes up with the picture's size at the place asked for, half see-through, and obeys its keys.
set -euo pipefail

BIN=${1:-target/release/pikna}
[ -x "$BIN" ] || { echo "binary not found: $BIN" >&2; exit 1; }
BIN=$(readlink -f "$BIN")

tmp=$(mktemp -d)
app_pid=""
pin_pid=""
xvfb_pid=""
cleanup() {
  [ -n "$app_pid" ] && kill "$app_pid" 2>/dev/null || true
  [ -n "$pin_pid" ] && kill "$pin_pid" 2>/dev/null || true
  [ -n "$xvfb_pid" ] && kill "$xvfb_pid" 2>/dev/null || true
  rm -rf "$tmp"
}
trap cleanup EXIT

failures=0
ok() { echo "ok    $1"; }
bad() { echo "FAIL  $1"; failures=$((failures + 1)); }
expect() { # expect "description" command...
  local what=$1
  shift
  if "$@" >/dev/null 2>&1; then ok "$what"; else bad "$what"; fi
}

# 1. starts, and says what it is
expect "--version answers" bash -c "'$BIN' --version | grep -q pikna"

# 2. register / unregister
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config"
mkdir -p "$XDG_CONFIG_HOME"
list="$XDG_CONFIG_HOME/mimeapps.list"
desktop="$XDG_DATA_HOME/applications/pikna.desktop"
icon="$XDG_DATA_HOME/icons/hicolor/256x256/apps/pikna.png"
printf '# mine\n[Default Applications]\nimage/png=eog.desktop;\ntext/plain=gedit.desktop;\n' >"$list"
cp "$list" "$tmp/original.list"

expect "register succeeds" "$BIN" register
expect "desktop entry written" test -f "$desktop"
expect "icon written" test -s "$icon"
expect "desktop entry names this binary" grep -q "^TryExec=$BIN\$" "$desktop"
expect "pikna goes in front of the previous default" grep -qx 'image/png=pikna.desktop;eog.desktop;' "$list"
expect "unrelated defaults are untouched" grep -qx 'text/plain=gedit.desktop;' "$list"
if command -v desktop-file-validate >/dev/null 2>&1; then
  expect "desktop-file-validate accepts the entry" desktop-file-validate "$desktop"
fi
if command -v gio >/dev/null 2>&1; then
  expect "gio sees pikna as the default for image/png" \
    bash -c "gio mime image/png 2>/dev/null | grep -q 'pikna.desktop'"
fi
expect "registering twice is fine" "$BIN" register
expect "unregister succeeds" "$BIN" unregister
expect "desktop entry removed" test ! -e "$desktop"
expect "icon removed" test ! -e "$icon"
expect "mimeapps.list restored byte for byte" cmp -s "$tmp/original.list" "$list"

# 3. SVG is rendered by a helper process (the binary starting itself): the picture comes out enlarged
#    to 2048 on the long edge, and a broken document is refused instead of hanging
svg="$(dirname "$(readlink -f "$0")")/../crates/pikna/tests/fixtures/quad.svg"
if [ -f "$svg" ]; then
  expect "an SVG is rendered in a helper process" "$BIN" convert "$svg" -o "$tmp/quad.png"
  if command -v python3 >/dev/null 2>&1; then
    expect "the SVG came out 2048x1024" python3 -c \
      "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == (2048, 1024) else 1)" \
      "$tmp/quad.png"
  fi
  printf '<svg width="5" height="5"><rect>' >"$tmp/broken.svg"
  expect "a broken SVG is refused" bash -c "! '$BIN' convert '$tmp/broken.svg' -o '$tmp/broken.png'"
else
  echo "skip  SVG checks (no fixture at $svg)"
fi

# 3b. PDF goes through the same helper process: the first page comes out on white paper, 2048 on the
#     long edge, and a document with an open password is refused
fixtures="$(dirname "$(readlink -f "$0")")/../crates/pikna/tests/fixtures"
if [ -f "$fixtures/quad.pdf" ]; then
  expect "a PDF is rendered in a helper process" "$BIN" convert "$fixtures/quad.pdf" -o "$tmp/quad-pdf.png"
  if command -v python3 >/dev/null 2>&1; then
    expect "the PDF came out 2048x1024" python3 -c \
      "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == (2048, 1024) else 1)" \
      "$tmp/quad-pdf.png"
  fi
  expect "a PDF with an open password is refused" bash -c "! '$BIN' convert '$fixtures/locked.pdf' -o '$tmp/locked.png'"
else
  echo "skip  PDF checks (no fixture at $fixtures/quad.pdf)"
fi

# 3c. OpenEXR is decoded in the process itself (no helper): the size-optimized release build must still
#     read a DWAA-compressed file (the most involved codec), 64x40 like the fixture
if [ -f "$fixtures/ramp-dwaa.exr" ]; then
  expect "a DWAA-compressed OpenEXR is read" "$BIN" convert "$fixtures/ramp-dwaa.exr" -o "$tmp/ramp-exr.png"
  if command -v python3 >/dev/null 2>&1; then
    expect "the EXR came out 64x40" python3 -c \
      "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == (64, 40) else 1)" \
      "$tmp/ramp-exr.png"
  fi
else
  echo "skip  EXR check (no fixture at $fixtures/ramp-dwaa.exr)"
fi

# 3d. EPS is read in the process itself too: no PostScript is run, the preview stored in the file is shown
#     (a TIFF behind the DOS header, 16x8 like the fixture); a PostScript file without any preview is refused
if [ -f "$fixtures/quad-tiff.eps" ]; then
  expect "the TIFF preview of an EPS is read" "$BIN" convert "$fixtures/quad-tiff.eps" -o "$tmp/quad-eps.png"
  if command -v python3 >/dev/null 2>&1; then
    expect "the EPS came out 16x8" python3 -c \
      "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == (16, 8) else 1)" \
      "$tmp/quad-eps.png"
  fi
  expect "an EPS without a preview is refused" bash -c "! '$BIN' convert '$fixtures/quad-noprev.eps' -o '$tmp/noprev.png'"
else
  echo "skip  EPS check (no fixture at $fixtures/quad-tiff.eps)"
fi

# 3e. Design-project files are read in the process itself as well: only the preview stored in the file is shown.
#     A ZIP-based one (an OpenRaster written by Python's zipfile) and Clip Studio's chunk container with a real
#     SQLite database inside (the size-optimized build must still walk the b-tree and the overflow pages), all
#     16x8 like the fixtures; a truncated one is refused with a reason
for name in quad.ora quad.clip quad-deep.clip; do
  if [ -f "$fixtures/$name" ]; then
    expect "the preview of $name is read" "$BIN" convert "$fixtures/$name" -o "$tmp/project-$name.png"
    if command -v python3 >/dev/null 2>&1; then
      expect "the preview of $name came out 16x8" python3 -c \
        "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == (16, 8) else 1)" \
        "$tmp/project-$name.png"
    fi
  else
    echo "skip  project check (no fixture at $fixtures/$name)"
  fi
done
if [ -f "$fixtures/quad.clip" ]; then
  head -c 201 "$fixtures/quad.clip" > "$tmp/cut.clip"
  expect "a truncated Clip Studio file is refused" bash -c "! '$BIN' convert '$tmp/cut.clip' -o '$tmp/cut.png'"
fi

# 3e2. GIMP's XCF holds no merged image: the layers are composited in the process itself (on several threads).
#      Files GIMP 3.2.8 saved, 72x66 (one of them gzip-wrapped); a truncated one is refused
for name in real-basic.xcf real-groups.xcf real-gz.xcfgz; do
  if [ -f "$fixtures/xcf/$name" ]; then
    expect "the layers of $name are composited" "$BIN" convert "$fixtures/xcf/$name" -o "$tmp/xcf-$name.png"
    if command -v python3 >/dev/null 2>&1; then
      expect "$name came out 72x66" python3 -c \
        "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == (72, 66) else 1)" \
        "$tmp/xcf-$name.png"
    fi
  else
    echo "skip  XCF check (no fixture at $fixtures/xcf/$name)"
  fi
done
if [ -f "$fixtures/xcf/real-basic.xcf" ]; then
  head -c 100 "$fixtures/xcf/real-basic.xcf" > "$tmp/cut.xcf"
  expect "a truncated XCF is refused" bash -c "! '$BIN' convert '$tmp/cut.xcf' -o '$tmp/cut-xcf.png'"
fi

# 3e3. Aseprite files hold no merged image either: the layers are composited in the process itself with
#      Aseprite's own 8-bit blend arithmetic. Files made with Aseprite (the asefile project's test data);
#      a file cut short is refused
for spec in basic-16x16:16 blend_saturation_bug:32 tilemap:32 grayscale:64 indexed:64; do
  name=${spec%%:*}
  side=${spec##*:}
  if [ -f "$fixtures/aseprite/$name.aseprite" ]; then
    expect "the layers of $name.aseprite are composited" "$BIN" convert "$fixtures/aseprite/$name.aseprite" -o "$tmp/ase-$name.png"
    if command -v python3 >/dev/null 2>&1; then
      expect "$name.aseprite came out ${side}x${side}" python3 -c \
        "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == ($side, $side) else 1)" \
        "$tmp/ase-$name.png"
    fi
  else
    echo "skip  Aseprite check (no fixture at $fixtures/aseprite/$name.aseprite)"
  fi
done
if [ -f "$fixtures/aseprite/basic-16x16.aseprite" ]; then
  head -c 140 "$fixtures/aseprite/basic-16x16.aseprite" > "$tmp/cut.aseprite"
  expect "a truncated Aseprite file is refused" bash -c "! '$BIN' convert '$tmp/cut.aseprite' -o '$tmp/cut-ase.png'"
fi

# 3e4. Blender scenes can't be drawn by anything but Blender: what shows is the thumbnail stored at the very start of
#      the file, and gzip / zstd compressed files are unpacked only that far. Real files from Blender 2.81 to 4.4
#      (trimmed to their first few KB); a file cut short is refused
for spec in real-281-gzip:128:128 real-293-gzip:128:128 real-303-zstd:128:71 real-304-zstd:128:128 real-404-zstd:128:71; do
  IFS=: read -r name width height <<< "$spec"
  if [ -f "$fixtures/blend/$name.blend" ]; then
    expect "the thumbnail of $name.blend is taken out" "$BIN" convert "$fixtures/blend/$name.blend" -o "$tmp/blend-$name.png"
    if command -v python3 >/dev/null 2>&1; then
      expect "$name.blend came out ${width}x${height}" python3 -c \
        "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1], 'rb').read(24)[16:24]) == ($width, $height) else 1)" \
        "$tmp/blend-$name.png"
    fi
  else
    echo "skip  Blender check (no fixture at $fixtures/blend/$name.blend)"
  fi
done
if [ -f "$fixtures/blend/real-293-gzip.blend" ]; then
  head -c 4000 "$fixtures/blend/real-293-gzip.blend" > "$tmp/cut.blend"
  expect "a truncated Blender file is refused" bash -c "! '$BIN' convert '$tmp/cut.blend' -o '$tmp/cut-blend.png'"
fi

# 3e5. KTX and KTX2 (GPU texture containers): Khronos' own test files, taken to PNG next to the picture taken out
#      separately by a few lines of Python (Pillow saved the reference PNG). Both go through the same PNG encoder,
#      so identical pixels give identical files. The ASTC twin of a red square is exact too; the ETC2 / EAC files
#      only have to decode (the two spellings of the ETC2 photo must agree). What cannot be shown is refused
for spec in unicode.ktx:unicode unicode_zstd.ktx2:unicode orient_up_metadata.ktx2:orient orient_down_metadata.ktx:orient \
            l8_unorm_metadata.ktx:l8_unorm_metadata r8g8b8_srgb_mip.ktx:r8g8b8_srgb_mip r8g8b8a8_srgb_mip_astc.ktx2:r8g8b8a8_srgb_mip; do
  file=${spec%%:*}
  ref=${spec##*:}
  if [ -f "$fixtures/ktx/$file" ] && [ -f "$fixtures/ktx/reference-$ref.png" ]; then
    expect "$file is opened" "$BIN" convert "$fixtures/ktx/$file" -o "$tmp/ktx-$file.png"
    expect "the reference picture of $file is re-encoded" "$BIN" convert "$fixtures/ktx/reference-$ref.png" -o "$tmp/ktx-ref-$file.png"
    expect "$file agrees with the picture taken out separately" cmp -s "$tmp/ktx-$file.png" "$tmp/ktx-ref-$file.png"
  else
    echo "skip  KTX check (no fixture at $fixtures/ktx/$file)"
  fi
done
for name in etc1.ktx etc2_rgba1.ktx eac_r11.ktx eac_rg11_signed.ktx; do
  if [ -f "$fixtures/ktx/$name" ]; then
    expect "$name is decoded" "$BIN" convert "$fixtures/ktx/$name" -o "$tmp/ktx-$name.png"
  else
    echo "skip  KTX check (no fixture at $fixtures/ktx/$name)"
  fi
done
if [ -f "$fixtures/ktx/etc2_rgba8.ktx" ] && [ -f "$fixtures/ktx/etc2_srgba8.ktx" ]; then
  expect "the linear ETC2 photo is decoded" "$BIN" convert "$fixtures/ktx/etc2_rgba8.ktx" -o "$tmp/ktx-etc2-linear.png"
  expect "the sRGB ETC2 photo is decoded" "$BIN" convert "$fixtures/ktx/etc2_srgba8.ktx" -o "$tmp/ktx-etc2-srgb.png"
  expect "the linear and sRGB spellings of the ETC2 photo come out the same" cmp -s "$tmp/ktx-etc2-linear.png" "$tmp/ktx-etc2-srgb.png"
fi
if [ -f "$fixtures/ktx/unicode.ktx2" ]; then
  head -c 100 "$fixtures/ktx/unicode.ktx2" > "$tmp/cut.ktx2"
  expect "a truncated KTX2 file is refused" bash -c "! '$BIN' convert '$tmp/cut.ktx2' -o '$tmp/cut-ktx.png'"
fi

# 3e5b. Basis Universal, in a KTX2 or as a .basis file (ETC1S and UASTC, with and without alpha, mipmaps, a cube, an
#       array). Khronos' BasisLZ sample is a flat red; the other files were made with Binomial's own encoder from
#       synthetic pictures. Each must come out as exactly the picture Binomial's own transcoder makes of it (both
#       go through the same PNG encoder, so identical pixels give identical files). A .basis cut short is refused.
for spec in ktx/r8g8b8a8_srgb_mip_blze.ktx2:ktx/reference-blze.png \
            basis/etc1s_rgb.ktx2:basis/reference-etc1s_rgb.png basis/etc1s_rgba_mip.ktx2:basis/reference-etc1s_rgba_mip.png \
            basis/etc1s_cube.ktx2:basis/reference-etc1s_cube.png basis/uastc_rgb_zstd.ktx2:basis/reference-uastc_rgb_zstd.png \
            basis/uastc_rgba_raw.ktx2:basis/reference-uastc_rgba_raw.png basis/uastc_la.ktx2:basis/reference-uastc_la.png \
            basis/uastc_array.ktx2:basis/reference-uastc_array.png basis/etc1s_alpha.basis:basis/reference-etc1s_alpha.png \
            basis/uastc.basis:basis/reference-uastc.png; do
  file=${spec%%:*}
  ref=${spec##*:}
  base=$(basename "$file")
  if [ -f "$fixtures/$file" ] && [ -f "$fixtures/$ref" ]; then
    expect "$file is opened" "$BIN" convert "$fixtures/$file" -o "$tmp/basis-$base.png"
    expect "the reference picture of $file is re-encoded" "$BIN" convert "$fixtures/$ref" -o "$tmp/basis-ref-$base.png"
    expect "$file agrees with the Basis Universal transcoder" cmp -s "$tmp/basis-$base.png" "$tmp/basis-ref-$base.png"
  else
    echo "skip  Basis Universal check (no fixture at $fixtures/$file)"
  fi
done
if [ -f "$fixtures/basis/uastc.basis" ]; then
  head -c 1000 "$fixtures/basis/uastc.basis" > "$tmp/cut.basis"
  expect "a truncated .basis file is refused" bash -c "! '$BIN' convert '$tmp/cut.basis' -o '$tmp/cut-basis.png'"
fi

# 3e6. Single-file textures and a stereo photo. red.astc and etc1.pkm carry the very blocks of two Khronos test files
#      (r8g8b8a8_srgb_mip_astc.ktx2, etc1.ktx) under the 16-byte header of their own format, so each has to come out
#      as the same PNG as its KTX twin. quad.mpo is two JPEGs one after the other: the first is what shows (16x8).
for spec in red.astc:r8g8b8a8_srgb_mip_astc.ktx2 etc1.pkm:etc1.ktx; do
  loose=${spec%%:*}
  twin=${spec##*:}
  if [ -f "$fixtures/ktx/$loose" ] && [ -f "$fixtures/ktx/$twin" ]; then
    expect "$loose is opened" "$BIN" convert "$fixtures/ktx/$loose" -o "$tmp/loose-$loose.png"
    expect "$twin is opened" "$BIN" convert "$fixtures/ktx/$twin" -o "$tmp/loose-twin-$loose.png"
    expect "$loose shows what $twin shows" cmp -s "$tmp/loose-$loose.png" "$tmp/loose-twin-$loose.png"
  else
    echo "skip  single-file texture check (no fixture at $fixtures/ktx/$loose)"
  fi
done
if [ -f "$fixtures/quad.mpo" ]; then
  expect "the first picture of an MPO is shown" "$BIN" convert "$fixtures/quad.mpo" -o "$tmp/mpo.png"
  if command -v python3 >/dev/null 2>&1; then
    expect "the MPO came out 16x8" python3 -c \
      "import struct,sys; sys.exit(0 if struct.unpack('>II', open(sys.argv[1],'rb').read(24)[16:24]) == (16, 8) else 1)" "$tmp/mpo.png"
  fi
else
  echo "skip  MPO check (no fixture at $fixtures/quad.mpo)"
fi

# 3e7. DPX and Cineon (film stills). ImageMagick wrote the 7x5 gradients (8/10/12/16-bit, big and little endian, rows that
#      do not end on a 32-bit word) from odd-rgb.png and odd-gray.png, and nuke-bars.dpx is a crop of a 10-bit file Nuke
#      wrote (OpenImageIO-images) next to the picture ImageMagick shows for it: each has to come out as the very PNG
#      its reference picture is re-encoded to. The Cineon crop and the one with alpha agree with ImageMagick only to
#      within a few levels (different rounding and log curve), which the Windows smoke test checks; here they are
#      only read (40x24 and 48x32).
if [ -f "$fixtures/film/im-odd10.dpx" ]; then
  for spec in im-odd8.dpx:odd-rgb.png im-odd10.dpx:odd-rgb.png im-odd12-le.dpx:odd-rgb.png im-odd16.dpx:odd-rgb.png \
      im-odd-gray16.dpx:odd-gray.png nuke-bars.dpx:nuke-bars.png; do
    film=${spec%%:*}
    ref=${spec##*:}
    expect "$film is opened" "$BIN" convert "$fixtures/film/$film" -o "$tmp/film-$film.png"
    expect "the reference picture of $film is re-encoded" "$BIN" convert "$fixtures/film/$ref" -o "$tmp/film-ref-$film.png"
    expect "$film agrees with the picture taken out separately" cmp -s "$tmp/film-$film.png" "$tmp/film-ref-$film.png"
  done
  if command -v python3 >/dev/null 2>&1; then
    for spec in checker.cin:40x24 nuke-alpha.dpx:48x32; do
      film=${spec%%:*}
      size=${spec##*:}
      expect "$film is opened" "$BIN" convert "$fixtures/film/$film" -o "$tmp/film-$film.png"
      expect "$film came out $size" python3 -c \
        "import struct,sys; w,h=struct.unpack('>II', open(sys.argv[1],'rb').read(24)[16:24]); sys.exit(0 if '%dx%d' % (w,h) == sys.argv[2] else 1)" \
        "$tmp/film-$film.png" "$size"
    done
  fi
  head -c 8300 "$fixtures/film/im-odd10.dpx" > "$tmp/cut.dpx"
  expect "a truncated DPX is refused" bash -c "! '$BIN' convert '$tmp/cut.dpx' -o '$tmp/cut-dpx.png'"
else
  echo "skip  DPX check (no fixtures at $fixtures/film)"
fi

# 3e8. GIMP brushes (GBR) and patterns (PAT): a small big-endian header and raw pixels. quad.pat / quad-a.pat (RGB,
#      RGBA) and quad.gbr / quad-v1.gbr (RGBA, version 2 and 1) were written from quad.png and quad-a.png by hand to GIMP's
#      documentation (Pillow and a pure Python reader read them back the same); recessed, warning and stripes2px are files
#      GIMP itself ships (gimp-data) next to what that Python reader gets out of them. Each has to come out as the very PNG
#      its reference picture is re-encoded to. A grey brush is a mask drawn as black ink; the unit tests check its pixels.
if [ -f "$fixtures/quad.gbr" ]; then
  for spec in quad.pat:quad.png quad-a.pat:quad-a.png quad.gbr:quad-a.png quad-v1.gbr:quad-a.png \
      gimp-data/recessed.pat:gimp-data/recessed.png gimp-data/warning.pat:gimp-data/warning.png \
      gimp-data/stripes2px.pat:gimp-data/stripes2px.png; do
    file=${spec%%:*}
    ref=${spec##*:}
    out=$(echo "$file" | tr '/' '-')
    expect "$file is opened" "$BIN" convert "$fixtures/$file" -o "$tmp/gimp-$out.png"
    expect "the reference picture of $file is re-encoded" "$BIN" convert "$fixtures/$ref" -o "$tmp/gimp-ref-$out.png"
    expect "$file agrees with the picture taken out separately" cmp -s "$tmp/gimp-$out.png" "$tmp/gimp-ref-$out.png"
  done
  expect "a grey brush is opened" "$BIN" convert "$fixtures/mask.gbr" -o "$tmp/gimp-mask.png"
  head -c 300 "$fixtures/quad.gbr" > "$tmp/cut.gbr"
  expect "a truncated GBR is refused" bash -c "! '$BIN' convert '$tmp/cut.gbr' -o '$tmp/cut-gbr.png'"
else
  echo "skip  GBR/PAT check (no fixture at $fixtures/quad.gbr)"
fi

# 3e9. Valve VTF textures (Source engine). The sample_*.vtf files are srctools' own samples (one per pixel format, each next to
#      the picture its tests expect); the others were written by srctools from four-quadrant pictures: several frames, cube
#      maps, resource tables of versions 7.3 to 7.5. Each has to come out as the very PNG its reference picture is re-encoded
#      to (the bump-map formats are shown without opacity, and their references say so).
if [ -f "$fixtures/vtf/sample_dxt1.vtf" ]; then
  for name in sample_a8 sample_bgr565 sample_bgra4444 sample_dxt1 sample_dxt5 sample_ia88 sample_rgb888_bluescreen \
      sample_uvwq8888 anim3 cube6 cube7 v73-dxt5 v75-dxt1; do
    expect "$name.vtf is opened" "$BIN" convert "$fixtures/vtf/$name.vtf" -o "$tmp/vtf-$name.png"
    expect "the reference picture of $name.vtf is re-encoded" "$BIN" convert "$fixtures/vtf/$name.png" -o "$tmp/vtf-ref-$name.png"
    expect "$name.vtf agrees with the reference picture" cmp -s "$tmp/vtf-$name.png" "$tmp/vtf-ref-$name.png"
  done
  head -c 1000 "$fixtures/vtf/sample_dxt1.vtf" > "$tmp/cut.vtf"
  expect "a truncated VTF is refused" bash -c "! '$BIN' convert '$tmp/cut.vtf' -o '$tmp/cut-vtf.png'"
else
  echo "skip  VTF check (no fixtures at $fixtures/vtf)"
fi

# 3e10. Blizzard BLP textures (Warcraft III, World of Warcraft): samples from Pillow, War3Net and warcraft-rs, each next to the
#       picture it decoded or was made from. Palette storage and the DXT5 with solid blocks must come out as the very PNG the
#       reference picture is re-encoded to. The JPEG and DXT1 samples are rounded differently by other decoders, so here they
#       only have to open (the tolerance comparison lives in the Windows script and the unit tests).
if [ -f "$fixtures/blp/blp2_raw.blp" ]; then
  for pair in blp2_raw:blp2_raw colorPalettedMip8Blp1:color colorPalettedMip8Blp2:color colorDxtMip8Blp2:color \
      test_simple_with_alpha:test_image_source test_rect_with_alpha:test_image_source_rect; do
    name="${pair%%:*}"
    reference="${pair##*:}"
    # --strip: some reference pictures carry text chunks (the software that saved them), which would otherwise travel along
    expect "$name.blp is opened" "$BIN" convert "$fixtures/blp/$name.blp" -o "$tmp/blp-$name.png" --strip
    expect "the reference picture $reference.png is re-encoded" "$BIN" convert "$fixtures/blp/$reference.png" -o "$tmp/blp-ref-$name.png" --strip
    expect "$name.blp agrees with $reference.png" cmp -s "$tmp/blp-$name.png" "$tmp/blp-ref-$name.png"
  done
  for name in blp1_jpeg map101 blp2_dxt1 blp2_dxt1a; do
    expect "$name.blp is opened" "$BIN" convert "$fixtures/blp/$name.blp" -o "$tmp/blp-$name.png"
  done
  head -c 1000 "$fixtures/blp/blp2_raw.blp" > "$tmp/cut.blp"
  expect "a truncated BLP is refused" bash -c "! '$BIN' convert '$tmp/cut.blp' -o '$tmp/cut-blp.png'"
else
  echo "skip  BLP check (no fixtures at $fixtures/blp)"
fi

# 3e11. Old bitmap formats: XWD (X screenshots), PlayStation TIM, Windows 1/2 MSP, MacPaint. The 16x8 files must come out as the
#       very PNG quad.png is re-encoded to: the XWD files were taken by xwd on an Xvfb screen of each depth (plain and with -xy
#       planes) or hand-made after Xlib's rules, the TIM files were written to the specification and read back by ImageMagick.
#       imagemagick-input.xwd is ImageMagick's own test file, stripes-rle.msp a hand-made run-length MSP and dither.mac a
#       MacPaint file netpbm wrote, each next to the picture an independent reader made of it.
if [ -f "$fixtures/quad.xwd" ]; then
  for pair in quad.xwd:quad.png quad-16.xwd:quad.png quad-8.xwd:quad.png quad-xy.xwd:quad.png quad-4bit.xwd:quad.png \
      quad-direct.xwd:quad.png imagemagick-input.xwd:imagemagick-input-xwd-ref.png quad-4bit.tim:quad.png \
      quad-8bit.tim:quad.png quad-16bit.tim:quad.png quad-24bit.tim:quad.png stripes-rle.msp:stripes-rle-msp-ref.png \
      dither.mac:dither-mac-ref.png; do
    name="${pair%%:*}"
    reference="${pair##*:}"
    expect "$name is opened" "$BIN" convert "$fixtures/$name" -o "$tmp/old-$name.png" --strip
    expect "the reference picture $reference is re-encoded" "$BIN" convert "$fixtures/$reference" -o "$tmp/old-ref-$name.png" --strip
    expect "$name agrees with $reference" cmp -s "$tmp/old-$name.png" "$tmp/old-ref-$name.png"
  done
  for name in quad.xwd quad-8bit.tim stripes-rle.msp dither.mac; do
    head -c "$(( $(wc -c < "$fixtures/$name") - 20 ))" "$fixtures/$name" > "$tmp/cut-$name"
    expect "a truncated $name is refused" bash -c "! '$BIN' convert '$tmp/cut-$name' -o '$tmp/cut-$name.png'"
  done
else
  echo "skip  old bitmap check (no fixture at $fixtures/quad.xwd)"
fi

# 3e12. Amiga IFF pictures. The plain ones (2-plane palette with and without ByteRun1, 24-bit, PBM from Deluxe Paint on the PC,
#       a 4-bit palette stored shifted into the high nibble, the first frame of an ANIM) must come out as the very PNG quad.png
#       is re-encoded to: netpbm's ppmtoilbm wrote the first three, the rest were made by a small script after the
#       specification. HAM6, HAM8, Extra Half-Brite and a 13x5 picture are each compared with the picture an independent reader
#       made of it (netpbm's ilbmtoppm, or a decoder written separately for HAM).
if [ -f "$fixtures/quad.iff" ]; then
  for pair in quad.iff:quad.png quad-raw.iff:quad.png quad-24bit.iff:quad.png quad-pbm.iff:quad.png quad-pbm-raw.iff:quad.png \
      quad-shifted.iff:quad.png frames.anim:quad.png gradient-ham6.iff:gradient-ham6-ref.png \
      gradient-ham8.iff:gradient-ham8-ref.png ham6-hand.iff:ham6-hand-ref.png ehb-all.iff:ehb-all-ref.png \
      odd-width.iff:odd-width-ref.png; do
    name="${pair%%:*}"
    reference="${pair##*:}"
    expect "$name is opened" "$BIN" convert "$fixtures/$name" -o "$tmp/iff-$name.png" --strip
    expect "the reference picture $reference is re-encoded" "$BIN" convert "$fixtures/$reference" -o "$tmp/iff-ref-$name.png" --strip
    expect "$name agrees with $reference" cmp -s "$tmp/iff-$name.png" "$tmp/iff-ref-$name.png"
  done
  for name in quad.iff quad-pbm.iff; do
    head -c "$(( $(wc -c < "$fixtures/$name") - 20 ))" "$fixtures/$name" > "$tmp/cut-$name"
    expect "a truncated $name is refused" bash -c "! '$BIN' convert '$tmp/cut-$name' -o '$tmp/cut-$name.png'"
  done
else
  echo "skip  IFF check (no fixture at $fixtures/quad.iff)"
fi

# 3e13. FITS (astronomy) pictures. The RGB ones (three planes, 16-bit and 8-bit) must come out as the very PNG quad.png is
#       re-encoded to; the made-up starfield (float32 with noise and a few bright stars, which goes through the automatic
#       stretch) must match the picture numpy computed on its own from astropy's reading of the file. A truncated file and a
#       tile-compressed one are refused.
if [ -f "$fixtures/starfield.fits" ]; then
  for pair in quad-rgb.fits:quad.png quad-rgb-8bit.fits:quad.png starfield.fits:starfield-ref.png; do
    name="${pair%%:*}"
    reference="${pair##*:}"
    expect "$name is opened" "$BIN" convert "$fixtures/$name" -o "$tmp/fits-$name.png" --strip
    expect "the reference picture $reference is re-encoded" "$BIN" convert "$fixtures/$reference" -o "$tmp/fits-ref-$name.png" --strip
    expect "$name agrees with $reference" cmp -s "$tmp/fits-$name.png" "$tmp/fits-ref-$name.png"
  done
  head -c 3000 "$fixtures/quad-16bit.fits" > "$tmp/cut-quad-16bit.fits"
  expect "a truncated FITS is refused" bash -c "! '$BIN' convert '$tmp/cut-quad-16bit.fits' -o '$tmp/cut-fits.png'"
  expect "a tile-compressed FITS is refused" bash -c "! '$BIN' convert '$fixtures/compressed.fits' -o '$tmp/compressed-fits.png'"
else
  echo "skip  FITS check (no fixture at $fixtures/starfield.fits)"
fi

# 3e14. PVR (PowerVR textures, as the iPhone-era games, cocos2d and the PowerVR SDK use them) and the CCZ cocos2d wraps
#       around them. The PVRTC files (both bit rates, PVR 3 and the old header, with and without alpha), the plain RGBA one
#       and the CCZ must come out as the very picture an independent reader made of them (the PowerVR SDK's own
#       decompressor compiled unchanged, texture2ddecoder, zlib); text-fri.pvr and rocks.pvr say their rows run bottom-up,
#       so they must come out turned over. PVRTC2 is refused by name; a truncated PVR and a truncated CCZ are refused.
if [ -f "$fixtures/ktx/pvr/rocks.pvr" ]; then
  for pair in test_image_pvrtc4bpp_v3.pvr:reference-pvrtc4bpp.png test_image_pvrtc2bpp_v3.pvr:reference-pvrtc2bpp.png \
      test_image_pvrtc4bpp.pvr:reference-test_image_pvrtc4bpp.png test_image_pvrtc2bpp.pvr:reference-test_image_pvrtc2bpp.png \
      rocks.pvr:reference-rocks.png text-fri.pvr:reference-text-fri.png fire_rgba8888.pvr:reference-fire_rgba8888.png \
      nonencryptedAtlas.pvr.ccz:reference-nonencryptedAtlas.png; do
    name="${pair%%:*}"
    reference="${pair##*:}"
    expect "$name is opened" "$BIN" convert "$fixtures/ktx/pvr/$name" -o "$tmp/pvr-$name.png"
    expect "the reference picture $reference is re-encoded" "$BIN" convert "$fixtures/ktx/pvr/$reference" -o "$tmp/pvr-ref-$name.png"
    expect "$name agrees with $reference" cmp -s "$tmp/pvr-$name.png" "$tmp/pvr-ref-$name.png"
  done
  expect "a PVRTC2 file is refused by name" \
    bash -c "out=\$('$BIN' convert '$fixtures/ktx/pvr/test_image_pvrtcii2bpp_v3.pvr' -o '$tmp/pvrtc2.png' 2>&1 || true); [ ! -e '$tmp/pvrtc2.png' ] && grep -q PVRTC2 <<<\"\$out\""
  head -c 100 "$fixtures/ktx/pvr/test_image_pvrtc4bpp_v3.pvr" > "$tmp/cut.pvr"
  expect "a truncated PVR is refused" bash -c "! '$BIN' convert '$tmp/cut.pvr' -o '$tmp/cut-pvr.png'"
  head -c 100 "$fixtures/ktx/pvr/nonencryptedAtlas.pvr.ccz" > "$tmp/cut.pvr.ccz"
  expect "a truncated CCZ is refused" bash -c "! '$BIN' convert '$tmp/cut.pvr.ccz' -o '$tmp/cut-ccz.png'"
else
  echo "skip  PVR check (no fixture at $fixtures/ktx/pvr/rocks.pvr)"
fi

# 3e15. Mac PICT pictures. The palette ones (ImageMagick 7 and netpbm's ppmtopict wrote them) and the pixel layouts no tool
#       writes (2-bit, unpacked 4-bit, wide row counts, 16-bit, raw 32-bit, 24-bit without the pad byte, no 512-byte preface; a
#       small script made them after the specification) must come out as the very PNG quad.png is re-encoded to; the 24-bit
#       gradient ImageMagick wrote must match the PNG it was written from. The JPEG one is lossy, so here it only has to open
#       (the tolerance comparison lives in the Windows script and the unit tests). A truncated file is refused.
if [ -f "$fixtures/quad.pict" ]; then
  for pair in quad.pict:quad.png quad-netpbm.pict:quad.png hand-2bit.pict:quad.png hand-4bit-raw.pict:quad.png \
      hand-8bit-wide.pict:quad.png hand-16bit.pict:quad.png hand-16bit-raw.pict:quad.png hand-32bit-raw.pict:quad.png \
      hand-24bit-packed.pict:quad.png hand-24bit-nohdr.pict:quad.png gradient-24bit.pict:gradient-pict-ref.png; do
    name="${pair%%:*}"
    reference="${pair##*:}"
    expect "$name is opened" "$BIN" convert "$fixtures/$name" -o "$tmp/pict-$name.png" --strip
    expect "the reference picture $reference is re-encoded" "$BIN" convert "$fixtures/$reference" -o "$tmp/pict-ref-$name.png" --strip
    expect "$name agrees with $reference" cmp -s "$tmp/pict-$name.png" "$tmp/pict-ref-$name.png"
  done
  expect "quad-jpeg.pict is opened" "$BIN" convert "$fixtures/quad-jpeg.pict" -o "$tmp/pict-quad-jpeg.png"
  head -c 700 "$fixtures/quad.pict" > "$tmp/cut.pict"
  expect "a truncated PICT is refused" bash -c "! '$BIN' convert '$tmp/cut.pict' -o '$tmp/cut-pict.png'"
  head -c 800 "$fixtures/quad-jpeg.pict" > "$tmp/cut-jpeg.pict"
  expect "a truncated PICT with a JPEG is refused" bash -c "! '$BIN' convert '$tmp/cut-jpeg.pict' -o '$tmp/cut-pict-jpeg.png'"
else
  echo "skip  PICT check (no fixture at $fixtures/quad.pict)"
fi

# 3e16. Kodak Photo CD. hopper.pcd (a real Base-only file from Pillow's tests): the 96x64 block at (224,96) that --crop cuts
#       out of it must be the very PNG the golden crop is re-encoded to (an independent implementation computed that crop).
#       A file cut after a smaller level still opens (192x128 or 384x256, checked with python3 when it is there); one cut
#       before the smallest level is refused; an OVERVIEW.PCD is refused with an explanation.
if [ -f "$fixtures/hopper.pcd" ]; then
  expect "hopper.pcd is opened" "$BIN" convert "$fixtures/hopper.pcd" -o "$tmp/pcd-full.png"
  expect "hopper.pcd is cropped" "$BIN" convert "$fixtures/hopper.pcd" -o "$tmp/pcd-crop.png" --crop 224,96,96,64 --strip
  expect "the golden crop is re-encoded" "$BIN" convert "$fixtures/hopper-pcd-crop.png" -o "$tmp/pcd-crop-ref.png" --strip
  expect "hopper.pcd agrees with the golden crop" cmp -s "$tmp/pcd-crop.png" "$tmp/pcd-crop-ref.png"
  head -c 196608 "$fixtures/hopper.pcd" > "$tmp/cut-base4.pcd"
  expect "a Photo CD cut after its second level is opened" "$BIN" convert "$tmp/cut-base4.pcd" -o "$tmp/pcd-base4.png"
  head -c 45056 "$fixtures/hopper.pcd" > "$tmp/cut-base16.pcd"
  expect "a Photo CD cut after its smallest level is opened" "$BIN" convert "$tmp/cut-base16.pcd" -o "$tmp/pcd-base16.png"
  if command -v python3 >/dev/null 2>&1; then
    expect "the Photo CD sizes are 768x512, 384x256 and 192x128" python3 -c \
      "import struct,sys; d=sys.argv[1]; sizes=[struct.unpack('>II', open(f'{d}/pcd-{n}.png','rb').read(24)[16:24]) for n in ('full','base4','base16')]; sys.exit(0 if sizes == [(768,512),(384,256),(192,128)] else 1)" \
      "$tmp"
  fi
  head -c 20000 "$fixtures/hopper.pcd" > "$tmp/cut-small.pcd"
  expect "a Photo CD cut before its smallest level is refused" bash -c "! '$BIN' convert '$tmp/cut-small.pcd' -o '$tmp/pcd-small.png'"
  python3 -c "import sys; open(sys.argv[1], 'wb').write(b'PCD_OPA' + bytes(16377))" "$tmp/overview.pcd" 2>/dev/null \
    || { printf 'PCD_OPA' > "$tmp/overview.pcd"; head -c 16377 /dev/zero >> "$tmp/overview.pcd"; }
  expect "an OVERVIEW.PCD is refused with an explanation" \
    bash -c "out=\$('$BIN' convert '$tmp/overview.pcd' -o '$tmp/overview.png' 2>&1 || true); [ ! -e '$tmp/overview.png' ] && grep -q OVERVIEW <<<\"\$out\""
else
  echo "skip  Photo CD check (no fixture at $fixtures/hopper.pcd)"
fi

# 3e17. Autodesk FLIC animations and Quake II WAL textures. convert writes the first frame of an animation, so each FLIC is
#       compared with the first frame of its reference strip (the frames side by side, drawn by the generating script, not by
#       a decoder). A FLIC cut inside its last frame still opens, one cut inside its first frame is refused. A WAL has no
#       palette of its own: next to colormap.pcx (a made-up one here: indices 1 to 4 are red, blue, green and white) or inside
#       a Quake II folder tree it must give quad.png exactly, and with no palette near it is refused with a reason that names
#       colormap.pcx.
if [ -f "$fixtures/delta-lc.fli" ]; then
  for triple in delta-lc.fli:delta-lc-fli-ref.png:0,0,40,12 delta-ss2.flc:delta-ss2-flc-ref.png:0,0,37,9; do
    name="${triple%%:*}"
    rest="${triple#*:}"
    strip="${rest%%:*}"
    first="${rest#*:}"
    expect "$name is opened" "$BIN" convert "$fixtures/$name" -o "$tmp/flic-$name.png" --strip
    expect "the first frame is cut out of $strip" "$BIN" convert "$fixtures/$strip" -o "$tmp/flic-ref-$name.png" --strip --crop "$first"
    expect "$name agrees with the first frame of $strip" cmp -s "$tmp/flic-$name.png" "$tmp/flic-ref-$name.png"
  done
  head -c "$(( $(wc -c < "$fixtures/delta-lc.fli") - 20 ))" "$fixtures/delta-lc.fli" > "$tmp/cut-late.fli"
  expect "a FLIC cut inside its last frame still opens" "$BIN" convert "$tmp/cut-late.fli" -o "$tmp/flic-cut-late.png"
  head -c 140 "$fixtures/delta-lc.fli" > "$tmp/cut-first.fli"
  expect "a FLIC cut inside its first frame is refused" bash -c "! '$BIN' convert '$tmp/cut-first.fli' -o '$tmp/flic-cut-first.png'"
else
  echo "skip  FLIC check (no fixture at $fixtures/delta-lc.fli)"
fi
if [ -f "$fixtures/quad.wal" ] && [ -f "$fixtures/colormap.pcx" ]; then
  expect "quad.wal is opened next to its colormap.pcx" "$BIN" convert "$fixtures/quad.wal" -o "$tmp/wal.png" --strip
  expect "quad.png is re-encoded" "$BIN" convert "$fixtures/quad.png" -o "$tmp/wal-ref.png" --strip
  expect "quad.wal agrees with quad.png" cmp -s "$tmp/wal.png" "$tmp/wal-ref.png"
  mkdir -p "$tmp/q2/baseq2/pics" "$tmp/q2/baseq2/textures/e1u1" "$tmp/q2-lonely"
  cp "$fixtures/colormap.pcx" "$tmp/q2/baseq2/pics/colormap.pcx"
  cp "$fixtures/quad.wal" "$tmp/q2/baseq2/textures/e1u1/quad.wal"
  cp "$fixtures/quad.wal" "$tmp/q2-lonely/quad.wal"
  expect "a WAL in a Quake II folder tree finds the palette in baseq2/pics" \
    "$BIN" convert "$tmp/q2/baseq2/textures/e1u1/quad.wal" -o "$tmp/wal-tree.png" --strip
  expect "the WAL in the folder tree agrees with quad.png" cmp -s "$tmp/wal-tree.png" "$tmp/wal-ref.png"
  expect "a WAL with no palette near it is refused, and the reason names colormap.pcx" \
    bash -c "out=\$('$BIN' convert '$tmp/q2-lonely/quad.wal' -o '$tmp/wal-lonely.png' 2>&1 || true); [ ! -e '$tmp/wal-lonely.png' ] && grep -q colormap.pcx <<<\"\$out\""
else
  echo "skip  WAL check (no fixtures at $fixtures/quad.wal and $fixtures/colormap.pcx)"
fi

# 3f. Windows metafiles need the system's GDI+: here they are recognized and refused, and the reason says so
if [ -f "$fixtures/quad.emf" ]; then
  expect "an EMF is refused with the reason (needs Windows)" \
    bash -c "out=\$('$BIN' convert '$fixtures/quad.emf' -o '$tmp/emf.png' 2>&1 || true); [ ! -e '$tmp/emf.png' ] && grep -q Windows <<<\"\$out\""
else
  echo "skip  EMF check (no fixture at $fixtures/quad.emf)"
fi

# 3g. Pages of a document: `--page` writes one numbered file per page, each page at its own size. The PDF is drawn
#     page by page in the helper process (pages of 200x100, 100x200 and 150x150 points, 2048 on the long edge),
#     the multi-page TIFF is read page by page; a page the document does not have fails while the others are written
if [ -f "$fixtures/pages3.pdf" ] && [ -f "$fixtures/pages3.tif" ]; then
  pages="$tmp/pages"
  expect "every page of a PDF is rendered with --page all" "$BIN" convert "$fixtures/pages3.pdf" -o "$pages/all/" --page all
  expect "the PDF pages are written as numbered files" \
    bash -c "[ \"\$(ls '$pages/all' | tr '\n' ' ')\" = 'pages3-1.png pages3-2.png pages3-3.png ' ]"
  if command -v python3 >/dev/null 2>&1; then
    expect "every PDF page came out at its own size" python3 -c \
      "import struct,sys; d=sys.argv[1]; sizes=[struct.unpack('>II', open(f'{d}/pages3-{n}.png','rb').read(24)[16:24]) for n in (1,2,3)]; sys.exit(0 if sizes == [(2048,1024),(1024,2048),(2048,2048)] else 1)" \
      "$pages/all"
  fi
  expect "the later pages of a multi-page TIFF are read" "$BIN" convert "$fixtures/pages3.tif" -o "$pages/tif/" -f png --page 2-
  expect "the TIFF pages are written as numbered files" \
    bash -c "[ \"\$(ls '$pages/tif' | tr '\n' ' ')\" = 'pages3-2.png pages3-3.png ' ]"
  expect "a page the document does not have fails but the others are written" \
    bash -c "! '$BIN' convert '$fixtures/pages3.pdf' -o '$pages/gone/' --page 2,9 && [ -f '$pages/gone/pages3-2.png' ] && [ ! -e '$pages/gone/pages3-9.png' ]"
  expect "without --page only the first page is written, under the plain name" \
    bash -c "'$BIN' convert '$fixtures/pages3.pdf' -o '$pages/first/' && [ \"\$(ls '$pages/first')\" = 'pages3.png' ]"
  # A DCX (several PCX pages in one file: 16x8 palette, 7x5 true colour, 24x10 one-bit) is read page by page too.
  # Each page is compared with the picture Pillow's PCX decoder made of it, both written out by this program
  if [ -f "$fixtures/pages3.dcx" ]; then
    expect "every page of a DCX is read with --page all" "$BIN" convert "$fixtures/pages3.dcx" -o "$pages/dcx/" -f png --page all
    expect "the DCX pages are written as numbered files" \
      bash -c "[ \"\$(ls '$pages/dcx' | tr '\n' ' ')\" = 'pages3-1.png pages3-2.png pages3-3.png ' ]"
    for n in 1 2 3; do
      expect "page $n of the DCX is the picture Pillow decoded from it" \
        bash -c "'$BIN' convert '$fixtures/pages3-dcx-$n.png' -o '$pages/ref-$n.png' && cmp -s '$pages/ref-$n.png' '$pages/dcx/pages3-$n.png'"
    done
  else
    echo "skip  DCX page checks (no fixture at $fixtures/pages3.dcx)"
  fi
else
  echo "skip  page checks (no fixtures at $fixtures/pages3.pdf, pages3.tif)"
fi

# 3h. Text recognition runs through an outside tesseract. The runner has none (and its language data would be one more moving
#     part), so a stand-in script plays it: it answers --list-langs, insists on being handed a PNG that is really there, and
#     prints the TSV a real one prints for the sample. That walks the whole path with the shipped binary: find the program,
#     write the temporary picture, run it, read its output, clean up. A tesseract that is not there is said so, with how to
#     get one.
if [ -f "$fixtures/ocr-hello.png" ]; then
  mkdir -p "$tmp/fake-tess"
  cat >"$tmp/fake-tess/tesseract" <<'EOF'
#!/bin/sh
if [ "$1" = "--list-langs" ]; then
  printf 'List of available languages in "/usr/share/tessdata/" (2):\neng\nosd\n'
  exit 0
fi
# the picture it is handed has to be a PNG that is still there
[ "$(head -c 4 "$1" | tail -c 3)" = "PNG" ] || { echo "not a PNG: $1" >&2; exit 1; }
printf 'level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n'
printf '5\t1\t1\t1\t1\t1\t48\t48\t232\t56\t96.0\tHELLO\n'
EOF
  chmod +x "$tmp/fake-tess/tesseract"
  ocr_tmp=${TMPDIR:-/tmp}
  ocr_before=$(ls -d "$ocr_tmp"/pikna-ocr-* 2>/dev/null | sort || true)
  expect "ocr prints the text tesseract found" \
    bash -c "[ \"\$('$BIN' ocr '$fixtures/ocr-hello.png' --engine tesseract --tesseract '$tmp/fake-tess/tesseract')\" = HELLO ]"
  expect "ocr --json names the engine, the box and the box of each word" \
    bash -c "'$BIN' ocr '$fixtures/ocr-hello.png' --engine tesseract --tesseract '$tmp/fake-tess/tesseract' --json | grep -q '\"lines\":\[{\"text\":\"HELLO\",\"x\":48,\"y\":48,\"w\":232,\"h\":56,\"words\":\[{\"text\":\"HELLO\",\"x\":48,\"y\":48,\"w\":232,\"h\":56}]}]'"
  expect "ocr --list-languages lists what tesseract has installed" \
    bash -c "'$BIN' ocr --list-languages --engine tesseract --tesseract '$tmp/fake-tess/tesseract' | grep -q eng"
  expect "ocr says so when the tesseract it was told about is not there" \
    bash -c "out=\$('$BIN' ocr '$fixtures/ocr-hello.png' --engine tesseract --tesseract '$tmp/no-such-tesseract' 2>&1 >/dev/null); [ \$? -eq 1 ] && grep -q ocr.tesseract <<<\"\$out\""
  expect "ocr of a file that is not there is a usage error" \
    bash -c "'$BIN' ocr '$tmp/no-such-picture.png' >/dev/null 2>&1; [ \$? -eq 2 ]"
  ocr_after=$(ls -d "$ocr_tmp"/pikna-ocr-* 2>/dev/null | sort || true)
  expect "ocr leaves no temporary folder behind" test "$ocr_before" = "$ocr_after"
else
  echo "skip  OCR checks (no fixture at $fixtures/ocr-hello.png)"
fi

# 3i. A pin is a window of its own, kept by a second process (this binary started with a hidden argument). Without a screen
#     what can be checked is the refusals: wrong usage is exit 2, and with no display at all the command says so and returns 1
#     instead of hanging (a pin process that held on to the caller would show up here as a timeout).
expect "pin with nothing to pin is a usage error" \
  bash -c "'$BIN' pin </dev/null >/dev/null 2>&1; [ \$? -eq 2 ]"
expect "pin with an opacity out of range is a usage error" \
  bash -c "'$BIN' pin --opacity 5 '$tmp/no-such-picture.png' </dev/null >/dev/null 2>&1; [ \$? -eq 2 ]"
expect "pin of a file that is not there is a usage error" \
  bash -c "'$BIN' pin '$tmp/no-such-picture.png' </dev/null >/dev/null 2>&1; [ \$? -eq 2 ]"
if [ -f "$fixtures/ocr-hello.png" ]; then
  expect "pin without a display says so and returns 1 instead of hanging" \
    bash -c "env -u DISPLAY -u WAYLAND_DISPLAY -u WAYLAND_SOCKET timeout 30 '$BIN' pin '$fixtures/ocr-hello.png' </dev/null >/dev/null 2>&1; [ \$? -eq 1 ]"
else
  echo "skip  pin without a display (no fixture at $fixtures/ocr-hello.png)"
fi

# 3j. Every frame of an animation as a file of its own: anim.gif has three 8x8 frames, so a folder "spin-frames" appears next
#     to the copy holding spin-1.png to spin-3.png. A second run opens "spin-frames (2)" instead of writing into the first
#     one, and a still picture is skipped (nothing exported at all is exit 1, and no folder is made for it).
if [ -f "$fixtures/anim.gif" ] && [ -f "$fixtures/still.gif" ]; then
  cp "$fixtures/anim.gif" "$tmp/spin.gif"
  expect "frames exports an animated GIF" "$BIN" frames "$tmp/spin.gif"
  expect "the frames are written as numbered files" \
    bash -c "[ \"\$(ls '$tmp/spin-frames' | tr '\n' ' ')\" = 'spin-1.png spin-2.png spin-3.png ' ]"
  if command -v python3 >/dev/null 2>&1; then
    expect "every frame came out 8x8" python3 -c \
      "import struct,sys; sys.exit(0 if all(struct.unpack('>II', open(p, 'rb').read(24)[16:24]) == (8, 8) for p in sys.argv[1:]) else 1)" \
      "$tmp/spin-frames/spin-1.png" "$tmp/spin-frames/spin-2.png" "$tmp/spin-frames/spin-3.png"
  fi
  expect "a second run goes into a new folder and leaves the first alone" \
    bash -c "'$BIN' frames '$tmp/spin.gif' >/dev/null && [ \"\$(ls '$tmp/spin-frames (2)' | wc -l)\" -eq 3 ] && [ \"\$(ls '$tmp/spin-frames' | wc -l)\" -eq 3 ]"
  expect "a still picture is skipped, and with nothing exported the exit code is 1" \
    bash -c "'$BIN' frames '$fixtures/still.gif' -o '$tmp/still' >/dev/null 2>&1; [ \$? -eq 1 ] && [ ! -e '$tmp/still' ]"
else
  echo "skip  frames checks (no fixtures at $fixtures/anim.gif)"
fi

# 4. the window (only where there is an X server to try it on)

process_state() {
  local pid=$1 state=""
  if [ -r "/proc/$pid/status" ]; then
    state=$(sed -n 's/^State:[[:space:]]*//p' "/proc/$pid/status" | head -n 1)
    [ -n "$state" ] && { echo "$state"; return; }
  fi
  if kill -0 "$pid" 2>/dev/null; then echo "running"; else echo "gone"; fi
}

# Starts an Xvfb on a display number nobody else is using and exports DISPLAY for it. A fixed number is a trap:
# two runs of this script on one machine (two runners, or a run that was cut off) fight over it, and a window that
# tries to open on a server the other run has just shut down fails for no reason of its own. Xvfb exits at once when
# the number is taken, so a server of our own that is still alive and answering is the proof that the number is ours.
# (-displayfd would pick the number by itself, but it gives up where /tmp/.X11-unix cannot be written, e.g. WSL.)
start_xvfb() {
  local n
  for n in $(seq 97 130); do
    Xvfb ":$n" -screen 0 1280x800x24 >/dev/null 2>&1 &
    xvfb_pid=$!
    for _ in $(seq 1 50); do
      kill -0 "$xvfb_pid" 2>/dev/null || break
      DISPLAY=":$n" xprop -root >/dev/null 2>&1 && break
      sleep 0.1
    done
    if kill -0 "$xvfb_pid" 2>/dev/null && DISPLAY=":$n" xprop -root >/dev/null 2>&1; then
      export DISPLAY=":$n"
      return 0
    fi
    kill "$xvfb_pid" 2>/dev/null || true
    wait "$xvfb_pid" 2>/dev/null || true
    xvfb_pid=""
  done
  return 1
}

if command -v Xvfb >/dev/null 2>&1 && command -v xdotool >/dev/null 2>&1 && command -v xprop >/dev/null 2>&1; then
  unset WAYLAND_DISPLAY
  if start_xvfb; then
    # a 1x1 PNG
    base64 -d >"$tmp/dot.png" <<<'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=='
    "$BIN" "$tmp/dot.png" >"$tmp/app.log" 2>&1 &
    app_pid=$!
    wid=""
    for _ in $(seq 1 100); do
      wid=$(xdotool search --onlyvisible --pid "$app_pid" 2>/dev/null | head -n 1 || true)
      [ -n "$wid" ] && break
      sleep 0.1
    done
    if [ -n "$wid" ]; then
      ok "the window opens"
      expect "window class is pikna" bash -c "xprop -id $wid WM_CLASS | grep -q '\"pikna\", \"pikna\"'"
      # xprop cuts long properties short unless told otherwise
      expect "window has a 256x256 icon" bash -c "xprop -len 4000000 -id $wid _NET_WM_ICON | grep -q '256 x 256'"
    else
      bad "the window opens"
      echo "diagnostic: DISPLAY=${DISPLAY:-<unset>}"
      [ -n "$xvfb_pid" ] && echo "diagnostic: Xvfb process $xvfb_pid state: $(process_state "$xvfb_pid")"
      [ -n "$app_pid" ] && echo "diagnostic: viewer process $app_pid state: $(process_state "$app_pid")"
      if [ -n "${DISPLAY:-}" ]; then
        if xprop -root >/dev/null 2>&1; then
          echo "diagnostic: xprop can still connect to the X server"
        else
          echo "diagnostic: xprop cannot connect to the X server"
        fi
      fi
      cat "$tmp/app.log" || true
    fi

    # 4b. A pin: the command comes back once the window is up (with its output in a pipe, which the pin process must not
    #     hold on to: the pipeline runs in the background so that a hang fails this check instead of the whole run), the
    #     window stays after it, it is the picture's size at the place it was told, and it is half see-through. No window
    #     manager runs on the Xvfb, so the position is not moved by a frame.
    if [ -f "$fixtures/ocr-hello.png" ]; then
      rm -f "$tmp/pin.done"
      (
        set +e
        timeout 30 "$BIN" pin "$fixtures/ocr-hello.png" --opacity 50 --at 40,40 2>&1 | cat >"$tmp/pin.log"
        echo "${PIPESTATUS[0]}" >"$tmp/pin.done"
      ) &
      for _ in $(seq 1 150); do
        [ -e "$tmp/pin.done" ] && break
        sleep 0.1
      done
      if [ -e "$tmp/pin.done" ] && [ "$(cat "$tmp/pin.done")" = 0 ]; then
        ok "pin returns once the window is up, and does not hold on to a pipe"
      else
        bad "pin returns once the window is up, and does not hold on to a pipe"
        cat "$tmp/pin.log" 2>/dev/null || true
      fi
      # the pattern [_]_pin matches the hidden argument but not the line of this very script
      pin_pid=$(pgrep -n -f '[_]_pin' || true)
      pin_wid=""
      if [ -n "$pin_pid" ]; then
        for _ in $(seq 1 50); do
          pin_wid=$(xdotool search --onlyvisible --pid "$pin_pid" 2>/dev/null | head -n 1 || true)
          [ -n "$pin_wid" ] && break
          sleep 0.1
        done
      fi
      if [ -n "$pin_wid" ]; then
        ok "the pin window is still there after the command has gone"
        expect "the pin window class is pikna, instance pikna-pin" \
          bash -c "xprop -id $pin_wid WM_CLASS | grep -q '\"pikna-pin\", \"pikna\"'"
        expect "the pin window is the size of the picture (328x152)" \
          bash -c "xdotool getwindowgeometry $pin_wid | grep -q 'Geometry: 328x152'"
        expect "the pin window is where it was told to be" \
          bash -c "xdotool getwindowgeometry $pin_wid | grep -q 'Position: 40,40'"
        expect "the pin window is half see-through" \
          bash -c "xprop -id $pin_wid _NET_WM_WINDOW_OPACITY | grep -q '= 2147483648'"

        # Keys reach the pin once it has the focus (a window manager would give it on a click; here it is given by hand):
        # = zooms in, 0 is back to actual size, [ turns it more see-through, Escape closes it and its process ends.
        pin_width() { xdotool getwindowgeometry --shell "$pin_wid" | sed -n 's/^WIDTH=//p'; }
        # a process nobody has reaped yet (a zombie) is gone for our purposes
        pin_alive() { [ -d "/proc/$pin_pid" ] && ! grep -q '^State:[[:space:]]*Z' "/proc/$pin_pid/status" 2>/dev/null; }
        xdotool mousemove 120 100 windowfocus "$pin_wid"
        xdotool key equal
        pin_zoomed=""
        for _ in $(seq 1 30); do
          [ "$(pin_width)" -gt 328 ] && pin_zoomed=yes && break
          sleep 0.1
        done
        expect "the = key zooms the pin in" test -n "$pin_zoomed"
        xdotool key 0
        pin_back=""
        for _ in $(seq 1 30); do
          [ "$(pin_width)" -eq 328 ] && pin_back=yes && break
          sleep 0.1
        done
        expect "the 0 key brings it back to actual size" test -n "$pin_back"
        xdotool key bracketleft bracketleft
        pin_dimmer=""
        for _ in $(seq 1 30); do
          xprop -id "$pin_wid" _NET_WM_WINDOW_OPACITY 2>/dev/null | grep -q '= 1717986918' && pin_dimmer=yes && break
          sleep 0.1
        done
        expect "the [ key twice takes 50% opacity down to 40%" test -n "$pin_dimmer"
        xdotool key Escape
        for _ in $(seq 1 30); do
          pin_alive || break
          sleep 0.1
        done
        if pin_alive; then bad "Escape closes the pin and its process ends"; else ok "Escape closes the pin and its process ends"; fi
      else
        bad "the pin window is still there after the command has gone"
      fi
      [ -n "$pin_pid" ] && kill "$pin_pid" 2>/dev/null || true
      pin_pid=""
    else
      echo "skip  pin window checks (no fixture at $fixtures/ocr-hello.png)"
    fi
  else
    bad "Xvfb starts on a free display number"
  fi
else
  echo "skip  window checks (need Xvfb, xdotool and xprop)"
fi

if [ "$failures" -gt 0 ]; then
  echo
  echo "$failures check(s) failed."
  exit 1
fi
echo
echo "all smoke checks passed."
