# Size

Pikna wants to be small, but **features come first**: the formats that designers and graphics professionals need (vector graphics, PDF, OpenEXR and the like) are worth a little extra size. So it does not chase “the absolute smallest”. It aims at two things: every part of the size is accounted for, and formats you do not need can be cut out at build time.

- [How big it is now](#how-big-it-is-now)
- [Why it is this big](#why-it-is-this-big)
- [What each format costs](#what-each-format-costs)
- [How to get a smaller build](#how-to-get-a-smaller-build)
- [The size gate](#the-size-gate)
- [Why the platforms differ in size](#why-the-platforms-differ-in-size)
- [What was tried to save space](#what-was-tried-to-save-space)

## How big it is now

| Platform | File | Size | Budget |
| --- | --- | --- | --- |
| Windows x86_64 | `pikna.exe` | 11.94 MiB | 12 MiB |
| Windows terminal entry | `pikna.com` | 323 KiB | 400 KB |
| Linux x86_64 | `pikna` | 14.05 MiB | 14.5 MiB |
| Linux ARM64 | `pikna` | 11.59 MiB | 14.5 MiB |
| macOS (Apple silicon) | `pikna` | 9.25 MiB | 9.5 MiB |

The numbers in the table are what CI’s size gate measured (taken from the run for commit `ae95d44` on 2026-12-23, with the English interface already included). How far each platform is from its budget: Windows 0.06 MiB, Linux x86_64 0.45 MiB, Linux ARM64 2.91 MiB, macOS 0.25 MiB. The two batches from `f0423c2` to `ae95d44` (the text box caret/selection and the pin windows, the last two pieces of #35: text boxes report caret and selection through a TextRun child node with SetTextSelection end to end; pins live one-process-many-windows, each window its own tree — the window named by the picture, the picture reporting the name and natural dimensions, and the creation visibility reordered to hidden-at-creation everywhere; two pure documentation commits in between occupy no bytes): Windows grew by 12,288 bytes (12,503,552 to 12,515,840 — 2,560 for the selection batch and 9,728 for the pin batch, headroom 67,072 bytes or 0.06 MiB — the ceiling alarm is now critical and the #30 discussion can no longer wait), macOS grew by 96 (9,702,816 to 9,702,912 — 16 for the selection batch, 80 for the pin batch), and for the first time the Linux legs are no longer zero-growth: x86_64 grew by 1,280 (14,727,704 to 14,728,984) and ARM64 by 4,192 (12,150,960 to 12,155,152 — a combined delta for ARM64, the selection batch’s leg having been canceled by concurrency). The “construction is compiled out entirely on Linux” streak is broken; the cause is unverified, with the leading suspects being the cross-platform text-input helper methods (never gated) and monomorphization noise from the pin event type parameterization — barely five KiB combined, recorded here as it is. The two batches from `da7a78c` to `f0423c2` (the gallery grid and the thumbnail strip joining the main window tree, #35: the gallery reported as a data grid — every cell named, carrying SelectionItem, selected-state always false, Select activation opens the picture, the chrome honestly leaves the tree while the wall covers it, plus a fix for redraws returning early and skipping the tree sync; the strip reported as a list — navigation is selection, the selected cell migrates on its own as pages turn; the commits in between are docs-only): Windows grew 9,728 bytes (12,493,824 became 12,503,552, headroom 79,360 bytes — 0.08 MiB, one step closer to the budget), Linux x86_64 and ARM64 are both byte-identical (the construction is gated out at compile time on Linux — the fifth demonstration), macOS grew 16,528 (9,686,288 became 9,702,816 — the gallery batch alone accounts for 16,512 of it, the strip adds only 16). The gallery batch’s own Windows and ARM64 deltas cannot be measured: the Windows leg failed at the i18n check step (straight apostrophes in that batch’s docs, fixed in `f0423c2`), and the ARM64 leg was concurrency-canceled — what is recorded here is the combined delta of both batches. The batch from `fe3b997` to `da7a78c` (the screen-reader welcome card, #35: the empty window’s card exposed as a group — line-by-line texts, the Open button being Action::Open itself, the two preset buttons, the recent rows and Clear, plus the value fix for static text names; one commit in between is docs-only): Windows grew 11,264 bytes (12,482,560 became 12,493,824, headroom 89,088 bytes — 0.08 MiB, one step closer to the budget), Linux x86_64 grew 256 (14,727,448 became 14,727,704), ARM64 grew 64 (12,150,896 became 12,150,960 — the combined delta of this batch and the previous one, see below), macOS grew 80 (9,686,208 became 9,686,288). The batch from `b87a6c7` to `fe3b997` (the edit panels joining the main window tree, #35: the form construction parameterized and embedded, the panel reported as a labeled group; plus a compile-time gating fix that does not change the runtime): Windows grew 1,536 bytes (12,481,024 became 12,482,560), Linux x86_64 is byte-identical, macOS grew 16 (9,686,192 became 9,686,208) — the ARM64 leg’s log was lost to a concurrency cancellation, so its delta cannot be measured and is folded into the next batch. The batch from `24f7ae1` to `b87a6c7` (the right-click menu reported to the accessibility tree, #35: items with their shortcut hints, checked and grayed states, submenu nesting, focus following; two commits in between are docs-only): Windows grew 6,144 bytes (12,474,880 became 12,481,024), both Linux legs are byte-identical (x86_64 14,727,448, ARM64 12,150,896 — the accessibility construction is compile-time gated out on Linux), macOS grew 32 (9,686,160 became 9,686,192).The batch from `a8f9b7c` to `24f7ae1` (keyboard toolbar reveal #78 — F10 shows the top bar, the discovery entry for screen-reader and keyboard users; and screen-reader value editing, the second half of #35 step two: the value-action protocol of the Settings window — check boxes toggling, radio cells and list rows selecting, sliders and spin boxes stepping or taking absolute values, wholesale text replacement, list scrolling, plus the stale-tree guard that silences out-of-range actions instead of panicking): Windows grew by 3,584 bytes (12,471,296 to 12,474,880, headroom 108,032 bytes — 0.10 MiB, so the next sizable feature will hit the gate and the #30 yardstick has to come to the table), Linux x86_64 by 512 (14,726,936 to 14,727,448), ARM64 by 544 (12,150,352 to 12,150,896), macOS by 16,528 (9,669,632 to 9,686,160) — action dispatch and the value protocol add no dependencies, this is still pure-logic money; macOS growing a notch more than Windows is unverified, somewhere between noise and template expansion. The batch from `433e97b` to `a8f9b7c` (the screen-reader form tree, step two of #35: the Settings window exposed in full—page navigation, every setting with its current value, radio groups, check boxes, sliders and spin boxes, buttons, keyboard focus mirrored both ways, with one documentation-only commit in between that takes no space): Windows grew by 17,408 bytes (12,453,888 to 12,471,296, headroom 111,616 bytes — 0.11 MiB, one step closer to the gate), Linux x86_64 by 160 (14,726,776 to 14,726,936), ARM64 by 192 (12,150,160 to 12,150,352), macOS by 96 (9,669,536 to 9,669,632) — the machinery was paid for in step one (the adapters and the accesskit core were already inside the binary), so the form tree is only a pure-data mapping over existing structures and even Windows grows by just seventeen KiB; no new dependencies. The batch from `da12146` to `433e97b` (the screen-reader skeleton, step one of #35: the AccessKit adapter plus the window/canvas/toolbar/status-bar node tree of the main window, with three documentation-only commits in between that take no space): Windows grew by 179,712 bytes (12,274,176 to 12,453,888, headroom 129,024 bytes — 0.12 MiB, so the next sizable feature will hit the gate), Linux x86_64 by 160 (14,726,616 to 14,726,776), ARM64 by 32 (12,150,128 to 12,150,160), macOS by 139,088 (9,530,448 to 9,669,536, headroom 291,936 bytes) — the accesskit foursome (core, consumer, the Windows/macOS platform layers, the winit glue) is the first genuinely new dependency in the binary; the two Linux builds grew by less than two hundred bytes between them (x86_64 just 160, ARM64 just 32) — the platform layer is not linked there to begin with, and the linker drops even the core data structures wholesale, so headroom barely moved. The batch from `89aba85` to `da12146` (the pin text tool, #77 — click to write, input-method pass-through, automatic outline, plus one documentation-only commit): Windows grew by 8,704 bytes (12,265,472 to 12,274,176), Linux x86_64 by 8,896 (14,717,720 to 14,726,616), ARM64 by 6,624 (12,143,504 to 12,150,128), macOS by 16,544 (9,513,904 to 9,530,448) — fonts, shaping and rasterization were already inside the same binary, so what this batch pays for is the editing state logic and the IME wiring; no new dependencies. The batch from `1c91a28` to `89aba85` (the #67 finale: true mosaic previews with a hint for silently dropped strokes, custom #rrggbb colors, pin annotation aligned with the main window, text outline and instant re-rasterization, annotation-panel hotkeys, and multi-line text with \n threading through annotation, watermark, batch and CLI, plus two documentation-only commits): Windows grew by 8,704 bytes (12,256,768 to 12,265,472), Linux x86_64 by 9,952 (14,707,768 to 14,717,720), ARM64 by 8,256 (12,135,248 to 12,143,504), macOS by 48 (9,513,856 to 9,513,904 — near zero once more: annotation and hotkeys are drawing and key wiring, and the Mac page alignment swallowed them); no new dependencies. The batch from `569958a` to `a3e10ff` (the six slices of the unreachable-network-drive freeze campaign—open, jump-to-folder, refresh, sort and prefetch cascade, cache validation, panels and paste—plus i18n fixes such as the trash name split by platform and language): Windows grew by 20,480 bytes (12,212,224 to 12,232,704), Linux x86_64 by 21,824 (14,662,296 to 14,684,120), ARM64 by 17,216 (12,098,224 to 12,115,440), macOS by 16,672 (9,480,496 to 9,497,168) — mostly real code for probe threads, tickets and background pipelines; no new dependencies. The batch from `a3e10ff` to `22d776d` (macOS window contents tagged as sRGB, plus the rc.2 version commit): Windows stayed byte-identical (12,232,704), macOS stayed byte-identical (9,497,168 — sRGB is a few lines of runtime objc calls and cannot beat alignment noise), Linux x86_64 shrank 32, ARM64 grew 96. The batch from `22d776d` to `1ddb1a6` (location stripping on save and convert, the EXIF half of #39): Windows grew by 8,192 bytes (12,232,704 to 12,240,896), Linux x86_64 by 8,256 (14,684,088 to 14,692,344), ARM64 by 8,000 (12,115,536 to 12,123,536), macOS by 32 (9,497,168 to 9,497,200 — near zero once more: stripping is in-place editing with no new dependencies, and page alignment swallowed it); no new dependencies. The batch from `1ddb1a6` to `1c91a28` (complex-script shaping, #41: bidirectional segmentation, per-font sub-segmentation, harfrust shaping, unified width accounting, mask() integration, the `shaping` feature on by default): Windows grew by 15,872 bytes (12,240,896 to 12,256,768, headroom 326,144 bytes), Linux x86_64 by 15,424 (14,692,344 to 14,707,768, headroom 496,584 bytes), ARM64 by 11,712 (12,123,536 to 12,135,248), macOS by 16,656 (9,497,200 to 9,513,856, headroom 447,616 bytes) — the shaping engines harfrust and unicode-bidi were already in the binary through svg-text, so what this batch pays for is only glue and caching; no new dependencies. The batch from `ec8881e` to `0b41cda` (key-preset plumbing and Alt+left-drag moving the window): Windows grew by 1,536 bytes (12,180,992 to 12,182,528), Linux x86_64 by 2,112 (14,633,656 to 14,635,768, headroom down to 44,296 bytes), ARM64 by 2,048, and macOS did not change (9,463,872, byte for byte). The batch from `ffff4aa` to `ec8881e` (side-by-side comparison): Windows grew by 18,432 bytes (12,162,560 to 12,180,992), Linux x86_64 by 21,728, ARM64 by 17,056, macOS by 16,576. The batch from `0b41cda` to `dc0b62b` (the first-run key preset chooser): Windows grew by 10,240 bytes (12,182,528 to 12,192,768), Linux x86_64 by 8,160 (14,635,768 to 14,643,928), ARM64 by 7,680, macOS by 48. This batch raised the Linux budget from 14 to 14.5 MiB: the decision was made on a local measurement of +53,248 bytes, but CI measured only a tenth of that — **lesson: local builds skip the source-path remap (about 18 KB), so local and CI numbers cannot be compared across**; the headroom is kept for slice 5's floating title bar (a medium-sized piece). The batch from `dc0b62b` to `880b232` (the key-preset dropdown in the settings window, with the preset becoming a regular setting): Windows shrank by 512 bytes (12,192,768 to 12,192,256), Linux x86_64 grew by 256 (14,643,928 to 14,644,184, headroom 560,168 bytes), ARM64 by 576, macOS by 32 — the removed `keys.preset` special-casing and the new settings wiring roughly cancel out. The batch from `880b232` to `afaa752` (window controls merged into the toolbar: the minimize button, fullscreen moving into the right-end cluster, and the strip body as a drag handle): Windows grew by 1,024 bytes (12,192,256 to 12,193,280), Linux x86_64 by 1,280 (14,644,184 to 14,645,464, headroom 558,888 bytes), ARM64 by 640, and macOS did not change (9,463,904, byte for byte — the second zero-growth batch: one more command and one more icon could not beat alignment noise). The batch from `afaa752` to `bb111b9` (check for updates: the menu and the command palette open the Releases page): Windows grew by 512 bytes (12,193,280 to 12,193,792, headroom 389,120 bytes), Linux x86_64 by 704 (14,645,464 to 14,646,168, headroom 558,184 bytes), and macOS did not grow at all for the third time (9,463,904, byte for byte the same); ARM64 measured 12,084,496—the previous run’s logs could not be fetched, so the difference waits for the next batch. See “Size policy” in the [roadmap](roadmap.md). The batch from `3e1bfc6` to `569958a` (arrow annotations draw the same geometry in preview as committed, plus two documentation-only commits): Windows stayed byte-identical (12,212,224), Linux x86_64 grew 64 (14,662,232 to 14,662,296, headroom 542,056 bytes), ARM64 grew 32 (12,098,192 to 12,098,224), and macOS shrank 16 (9,480,512 to 9,480,496, headroom 480,976 bytes) — a changed preview shape, below the alignment noise floor. The batch from `9ec8d0f` to `3e1bfc6` (the open pipeline goes asynchronous: directory enumeration moves to a background thread so unreachable network drives no longer freeze the window, Issue #63): Windows grew 3,584 bytes (12,208,640 to 12,212,224, headroom 370,688 bytes), Linux x86_64 grew 4,864 (14,657,368 to 14,662,232, headroom 542,120 bytes), ARM64 grew 4,448 (12,093,744 to 12,098,192), and macOS grew 32 (9,480,480 to 9,480,512, headroom 480,960 bytes — near zero again: this batch mostly relocates existing logic, and the probe thread, ticket invalidation and the transitional flash add little); no new dependencies. The batch from `bb111b9` to `9ec8d0f` (check for updates moved in-program: the system curl queries GitHub and the version is compared): Windows grew by 14,848 bytes (12,193,792 to 12,208,640, headroom 374,272 bytes), Linux x86_64 by 11,200 (14,646,168 to 14,657,368, headroom 546,984 bytes), ARM64 by 9,248 (12,084,496 to 12,093,744), and macOS by 16,576 (9,463,904 to 9,480,480, headroom 480,992 bytes — the zero-growth streak ends at three: curl orchestration, the modal prompts and the version comparison are real code); no new dependencies, and no TLS in the binary. The batch from `11e74df` to `ffff4aa` (thumbnail badges, on-disk thumbnail cache): Windows grew by 26,624 bytes (12,135,936 to 12,162,560), Linux x86_64 by 32,592, ARM64 by 23,016, macOS by 33,248. The macOS budget was raised from 9 MiB to 9.5 MiB in this batch (in the same commit as the on-disk cache): after the badges it had only 6,624 bytes of headroom left, and the #30 policy is to leave room for platform noise rather than shave bytes off features. The batch from `3a21dce` to `11e74df` (themes with a light theme, gallery multi-select and batch operations, undo delete): Windows grew by 245,760 bytes (11,890,176 to 12,135,936), Linux x86_64 by 264,920, ARM64 by 207,520, macOS by 182,576. The two Linux builds are made with zig, which pins glibc 2.28 (Issue #14): in the batch of commits that switched to zig, x86_64 went from 14,289,624 to 14,312,592 bytes and ARM64 from 11,811,952 to 11,823,816 bytes; that includes the growth of the same batch of commits (Windows grew by 3,072 bytes in it), and measured alone, zig cost 25 KiB in one trial. Since then, up to `3a21dce` (Windows now draws text with the system’s font rasterizer, the right-click menu is tighter, and a missing X library now names the packages to install): Windows grew by 9,216 bytes (11,880,960 to 11,890,176), Linux x86_64 by 1,824 bytes, ARM64 by 1,536 bytes, and macOS did not change. The Linux budget (14 MiB) was set by x86_64: that build first went over the old budget (13 MiB) by about 28 KB, so the budget was raised by one step; the ARM64 build is a little over 2 MiB smaller.

**What the English interface cost** (Issues #7–#9; the table above already includes it; this paragraph was measured on a local Windows machine, with the same method as the size gate): `pikna.exe` went from 11.13 MiB to 11.27 MiB, 140 KiB more. Of that, the English language pack (2,473 entries when it was measured, compressed) accounts for 54.3 KiB, and the rest is the code at the call sites that fetches the text; the pack now has 2,530 entries, 55.6 KiB compressed. It is unpacked only the first time English is used; the Chinese interface never touches the pack. The roughly 4 KiB that `pikna.com` gained is its own built-in pair of Chinese and English messages (it does not use the language pack). Adding one more interface language would add about 56 KiB again.

The “budget” is the ceiling of the [size gate](#the-size-gate), not a target. The finished program is a single file: it needs no installer and ships no data files (the interface text uses system fonts); no runtime libraries have to be installed on Windows or macOS, and on Linux it uses the keyboard and window libraries that a desktop system already has, which a minimal install may lack (see [Install](install.md)). On Windows there is also a small program that only serves as the terminal entry, `pikna.com`; for the reason, see [Known limitations](limitations.md#terminals-and-scripts-windows).

## Why it is this big

The original goal was to stay under 4 MiB, and at the time it was a hard target. It later became “keep it under control, features first”: to make an image viewer good enough for designers and graphics professionals, it has to carry formats such as vector graphics, PDF and OpenEXR, whose decoders are not small themselves, and holding on to 4 MiB would only mean cutting them all. The budget has been raised one step at a time since, and the reason for each step is under [The size gate](#the-size-gate).

The size splits roughly into three parts:

- **The skeleton, about 2.1 MiB**: the window and interface (drawn by Pikna itself, with no UI framework), decoding and encoding of PNG and JPEG, editing and filters, batch conversion, ZIP and TAR archives, and reading and writing EXIF. Select no format at build time and this is what you get (see [How to get a smaller build](#how-to-get-a-smaller-build)).
- **A few big pieces**: PDF, SVG, JPEG XL and OpenEXR are the bulk of the full build: taking each of them out of the full build saves 3.60, 1.71, 0.93 and 0.48 MiB respectively. When added alone to the smallest build, they cost even more (PDF 4.07 MiB, SVG with text 2.05 MiB), because they share some code with other formats.
- **A large number of small pieces**: ten to a few hundred KiB per format, mostly image libraries and decoders written in-house.

HEIC and AVIF do not count toward this size: they are handed to the system’s decoder (WIC on Windows, libheif on Linux, ImageIO on macOS), and so are other formats that the system recognizes on Windows (such as JPEG XR).

## What each format costs

The table below was measured with [`tools/size-matrix.ps1`](../../tools/size-matrix.ps1). Each row is an independent release build (fat LTO) that starts from the smallest build (only PNG and JPEG, 2.09 MiB) and turns on just this one feature, to see how much the finished program grows. Windows, GNU toolchain. These builds do not remap source paths, so the result is somewhat larger than what the size gate measures (the full build is 52 KiB larger on this machine, and the longer the paths, the bigger the difference); what to look at is the difference between rows. Both tables were measured in late November; a few features have been added since, so the full build is already larger than the 10.58 MiB written below; the differences between rows are not affected.

| Feature | What is in it | Adds | Notes |
| --- | --- | --- | --- |
| `pdf` | PDF, and Illustrator AI files that are PDF-compatible | 4.07 MiB | The biggest piece |
| `svg-text` | Text in SVG (layout, font tables, system fonts) | 2.05 MiB | Includes `svg` from the next row; the text itself adds 0.95 MiB net |
| `svg` | SVG / SVGZ vector graphics (cannot draw `<text>`) | 1.10 MiB | |
| `jxl` | JPEG XL | 967 KiB | |
| `exr` | OpenEXR | 499 KiB | |
| `eps` | EPS, and the PostScript-type old AI files (preview only) | 267 KiB | Includes `tiff`; adds 7 KiB net by itself |
| `tiff` | TIFF (multi-page, palette, LZW, Deflate, JPEG, fax compression) | 260 KiB | |
| `ktx` | KTX, KTX2, ASTC, PKM, PVR, CCZ, Basis Universal | 237 KiB | Includes `dds` and `zstd`; adds 113 KiB net by itself |
| `jp2` | JPEG 2000 | 237 KiB | |
| `projects` | Previews of design-software project files (Krita, Procreate, Sketch, Clip Studio and others) | 179 KiB | Includes `legacy`; adds 32 KiB net by itself |
| `webp` | WebP (including animated) | 148 KiB | |
| `legacy` | BMP, ICO, CUR, TGA, PNM, QOI, ICNS, ANI | 147 KiB | |
| `blend` | Blender thumbnails | 114 KiB | Includes `zstd`; adds 43 KiB net by itself |
| `retro` | PCX, SGI, Sun Raster, XBM, XPM, XWD, TIM, MSP, MacPaint, Amiga IFF, PICT, Photo CD, FLIC, Quake II WAL and other old formats | 92 KiB | |
| `rar` | RAR / CBR | 82.5 KiB | |
| `xcf` | GIMP’s XCF, with its brushes and patterns | 71 KiB | Composites the layers itself |
| `zstd` | Zstandard decompression | 70.5 KiB | Shared by `.tar.zst`, Blender and KTX2 |
| `sevenz` | 7z / CB7, `.tar.xz` | 67.5 KiB | |
| `metafile` | EMF / WMF metafiles | 66 KiB | Can only be drawn on Windows; includes the mechanism for rendering in another process, which SVG and PDF use too |
| `dds` | DDS, with Valve’s VTF and Blizzard’s BLP | 54 KiB | |
| `gif` | GIF (including animated) | 38.5 KiB | |
| `aseprite` | Aseprite | 33.5 KiB | |
| `fits` | FITS astronomical images | 20.5 KiB | |
| `hdr` | Radiance HDR and PFM | 18 KiB | |
| `psd` | Photoshop’s PSD / PSB | 17 KiB | |
| `raw` | Camera raw files (the embedded preview is used) | 14 KiB | |
| `film` | DPX and Cineon | 11 KiB | |

The single items add up to more than the full build, because formats share code. A truer picture comes from measuring the other way around: take one item out of the full build (10.58 MiB, likewise without remapping) and see how much smaller it gets.

| Removed | Saves | Notes |
| --- | --- | --- |
| `pdf` | 3.60 MiB | The full build drops to 6.98 MiB |
| `svg` (and with it `svg-text`) | 1.71 MiB | Less than the 2.05 MiB measured alone: PDF and other formats share some code with it |
| `svg-text` | 762 KiB | Only the text in SVG is removed; SVG itself stays |
| `jxl` | 957 KiB | |
| `exr` | 493 KiB | |
| `jp2` | 14 KiB | Barely saves anything: the JPEG 2000 images embedded in PDFs use the same decoder |

In the full build the four big pieces (PDF, SVG, JPEG XL, OpenEXR) add up to 6.72 MiB, a little over sixty percent of the full build.

## How to get a smaller build

Each format is a Cargo feature (the names are in the table above, and all of them are listed in [`crates/pikna/Cargo.toml`](../../crates/pikna/Cargo.toml)), and all are on by default. To trim, turn off the defaults and pick the ones you want:

```text
# Smallest: only PNG and JPEG (about 2.1 MiB on Windows)
cargo build --release --no-default-features

# Common formats: add GIF, WebP, BMP/ICO/TGA and the like, and TIFF (about 2.7 MiB)
cargo build --release --no-default-features --features "gif,webp,legacy,tiff"

# The full build without PDF (about 6.9 MiB)
cargo build --release --no-default-features --features "gif,webp,legacy,tiff,jxl,psd,hdr,dds,jp2,svg,svg-text,eps,projects,exr,film,fits,retro,raw,metafile,xcf,aseprite,blend,ktx,zstd,rar,sevenz,shaping"
```

Cargo has no way to say “the defaults minus a few”, so the third command lists the default features and deletes the ones that are not wanted. The full list of default features is: `gif`, `webp`, `legacy`, `tiff`, `jxl`, `psd`, `hdr`, `dds`, `jp2`, `svg`, `svg-text`, `pdf`, `eps`, `projects`, `exr`, `film`, `fits`, `retro`, `raw`, `metafile`, `xcf`, `aseprite`, `blend`, `ktx`, `zstd`, `rar`, `sevenz`, `shaping`.

A format that is cut out is simply unknown to Pikna: opening one gives “Unrecognized image format”. Formats that go through a system decoder, such as HEIC and AVIF, are not affected, and neither are the interface, editing and conversion.

The kind of release build the size gate uses (with source paths remapped: panic messages carry the source path of every dependency, and without remapping the finished program would embed the builder’s home directory and be several dozen KB larger) is built with `powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1`, which also compares the result with the budget.

Pikna has no run-time plug-in mechanism: formats are chosen at compile time, and the ones that were not chosen do not go into the finished program, so they cost nothing at run time.

## The size gate

On every push, CI builds a release on three platforms and measures it; going over the budget fails the build. The budgets are written in [`tools/size-gate.ps1`](../../tools/size-gate.ps1) and are currently:

| Platform | Budget |
| --- | --- |
| Windows | 12 MiB |
| Linux | 14 MiB |
| macOS | 9.5 MiB |
| `pikna.com` | 400 KB |

It is a tripwire, not a target: its job is to make every increase a conscious decision. When a feature needs more room, the budget is raised in the same commit, and the commit message says what the measured cost was and what it buys. The times it has been raised (each pair of numbers is the Windows and the Linux budget, in that order):

- 4 MiB (the original hard target) → 6, 8 MiB: SVG; at the same time size went from a hard target to a soft one.
- → 10, 12 MiB: PDF and AI (on Windows 5.85 → 9.29 MiB, 3.45 MiB more).
- → 11, 13 MiB: OpenEXR (on Windows 9.44 → 9.90 MiB, 0.46 MiB more; the old budget had only 0.10 MiB left).
- macOS was set separately, to 9 MiB: when CI first measured it, it was 7.68 MiB, which left about 1.3 MiB of room, like the other two platforms.
- → 12, 14 MiB: the settings panel, edit view, text recognition, one-click default app and pinned images together (on Windows 10.52 → 10.77 MiB, 0.25 MiB more, leaving only 0.23 MiB; on Linux x86_64 measured locally 12.79 → 13.03 MiB, 28 KB over the old budget). The coming character-by-character text selection and the rest of the pin feature will need room too; the gate was already red or nearly red, and would only have been in the way.
- macOS 9 → 9.5 MiB: the on-disk thumbnail cache (#28, slice 2; measured cost on Windows 23,552 bytes; after the thumbnail badges macOS had only 23 KiB of headroom left, so the same code would have turned its gate red). Raised following the #30 policy: leave room for platform noise instead of shaving bytes off features.

## Why the platforms differ in size

With the same code, a Linux executable is naturally more than 2 MiB larger than the Windows one:

- ELF’s stack-unwinding information (`.eh_frame` and the like) is about 0.8 MiB, while PE’s is only about 0.25 MiB.
- The relocation table for position-independent code is about 0.25 MiB, and PE’s is much more compact.
- Linux carries both the X11 and the Wayland window backends (the libraries are loaded only at run time, so it does not depend on which one is installed), which adds about 0.5 MiB more.

macOS is the smallest: HEIC and AVIF go through the system’s ImageIO, and there are no two window backends either. Each platform therefore has its own budget, so that the room on one platform does not hide the growth on another.

## What was tried to save space

The release profile is in the root [`Cargo.toml`](../../Cargo.toml): `opt-level = "z"`, fat LTO, a single code-generation unit, and `strip`. The other trade-offs are written in the comments there; a few of them:

- Hot libraries are optimized for speed and the rest are still optimized for size: pixel operations, decoding of common formats, rasterizing SVG and PDF, LZMA, JPEG 2000 and OpenEXR. Measured: decoding is 2 to 3 times faster and rasterizing SVG and PDF about 3 times faster, for about 0.6 MiB more in total; this is why opening a picture can take several seconds. JPEG XL was also tried: about 27% faster but 0.5 MiB more, and such files are far rarer than JPEG and PNG, so it was left alone.
- `panic = "abort"` would save about 350 KB, but it is not used: third-party decoding libraries occasionally panic on a damaged file, and today that only makes that one file fail to open; with abort, preloading one bad image would make the whole program exit.
- `opt-level = "s"` is about 270 KB larger than `"z"`, and compiling the logging macros out saves only 1 KB. Neither is worth it.
- Third-party libraries use the trimmed versions in `vendor/`: JPEG XL without the extra boxes and JPEG reconstruction (about 250 KB), and Basis Universal without the part that transcodes to the various GPU formats (about 0.9 MiB); what was changed is written in each one’s `README.md`.
- Dependencies use `default-features = false` wherever possible, enabling only the features that are needed.

When you add a new format to Pikna, add a row to `tools/size-matrix.ps1` and write the measured cost into the tables above and into the commit message; see [Contributing](../../CONTRIBUTING.md#adding-an-image-format).

<!-- translated-from: 937493dac7e9 -->
