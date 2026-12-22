<p align="center">
  English · <a href="README.zh-CN.md">简体中文</a> <!-- i18n: keep -->
</p>

<p align="center">
  <img src="docs/images/logo.svg" width="120" alt="Pikna’s icon: a butterfly">
</p>

<h1 align="center">Pikna</h1>

<p align="center">
  A small, fast image viewer that stays out of your way. It converts formats too.<br>
  Windows · Linux · macOS. One executable — nothing to install on Windows or macOS.
</p>

<p align="center">
  <a href="https://github.com/wenmin92/pikna/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/wenmin92/pikna/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: MPL-2.0" src="https://img.shields.io/badge/license-MPL--2.0-blue"></a>
  <img alt="Status: 0.1.0-rc.2 pre-release" src="https://img.shields.io/badge/status-0.1.0--rc.2%20pre--release-orange">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/en/quickstart.md">Quick start</a> ·
  <a href="docs/en/README.md">Documentation</a> ·
  <a href="docs/en/usage.md">Usage reference</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="https://github.com/wenmin92/pikna/discussions">Discussions</a>
</p>

![Pikna viewing a landscape photo: the whole window is the picture, with no title bar and no permanent toolbar](docs/images/viewer.jpg)

## What it is

Pikna wants to bring “looking at a picture” back to what it should be: double-click, and the picture is there; the whole window is the picture, with no title bar and no toolbar taking up room.

It was inspired by Vieas, a free image viewer for Windows. Pikna aims to bring the feel of “right-click, wheel and drag do most of the job” to Windows, Linux and macOS, and to add newer formats (HEIC, AVIF, JPEG XL, camera raw files, animations) and color management.

It is an independent rewrite and has no connection with Vieas or its author.

> **Status**: 0.1.0-rc.2 (pre-release); no stable release has been published yet. The source is public, and you are welcome to try it and give feedback. To use it right now, see [Install](#install); for what comes next, see the [roadmap](docs/en/roadmap.md).

## Features

- **Small**: one executable, about 11 MiB on Windows, with nothing else to install on Windows or macOS (on Linux it uses the keyboard and window libraries that a desktop system already has); formats you do not need can be cut out at build time, down to a little over 2 MiB. See [Size](docs/en/size.md).
- **Fast**: all decoding happens on background threads; when you page, the old picture stays until the new one is ready; neighboring pictures are decoded ahead of time.
- **Handy**: the wheel zooms, dragging with the right button scrolls the image, dragging with the left button moves the window, and every key and mouse action can be rebound. Not sure what to do? Press `F1`. Cannot remember where a command is? Press `Ctrl+Shift+P` to open the command palette and type a few letters to filter.
- **Easy to browse**: `Shift+T` lays out a thumbnail strip along the bottom of the window, and clicking a thumbnail goes to that picture; `Shift+G` turns the whole window into a wall of thumbnails, where the arrow keys move, `Enter` opens, `Ctrl`+wheel changes the thumbnail size, and `Delete` puts the selected cell into the Recycle Bin (the Trash on macOS and Linux), so you can clear out what you do not want as you look; in the file list (`G`), type a few letters to filter. Thumbnails are made in the background and never stall the interface.
- **Many formats**: more than forty kinds and more than a hundred and sixty extensions: PNG, JPEG, WebP, HEIC, AVIF, JPEG XL, PSD, camera raw files, SVG, PDF… See [Supported formats](#supported-formats).
- **Vectors stay sharp**: SVG, PDF and AI are re-rendered at the zoom you are looking at, so lines and text stay crisp.
- **Editing**: rotate (draw a line on the picture to straighten it), crop, perspective correction, color adjustment (including levels) and filters, all with undo; press `Tab` for the edit view, with the editing toolbar on top, the status bar at the bottom and the parameter panels pinned in a column on the right, none of them covering the picture, and you can compare with the original at any time (edited, original, left/right split); rotating and flipping a JPEG changes the compressed data directly, so there is no quality loss at all.
- **A closer look**: `K` picks a color (HEX, RGB, HSL, HSV or CMYK, as you choose; one click copies it), `X` shows only one of the red, green and blue channels, and `Shift+D` sets a reference picture so you can keep paging and compare against it, and even see the pixel-by-pixel difference.
- **Converting**: save as PNG, JPEG, WebP, GIF, TIFF or BMP; batch-convert a whole folder, or do it from the command line; an animation can also save each frame as its own file (“Image → Export all frames…” in the right-click menu, or `pikna frames` on the command line).
- **Organizing**: `Shift+F2` batch rename (templates, sequence numbers, find and replace; preview first, undoable); `Ctrl+X` cuts files (they only move when you paste in the file manager; for how the systems differ, see the [usage reference](docs/en/usage.md#6-clipboard-wallpaper-printing-renaming-and-deleting)), `Alt+Enter` opens the system’s file properties window; you can sort by date taken, and `Ctrl+PgUp` `Ctrl+PgDn` jump to the previous and next folder.
- **Text recognition**: `Ctrl+Shift+T` finds the text in the picture and boxes every line on it; you can select it character by character as in a document, then copy it or save it as text. It uses the system’s own recognition (Windows, macOS) or Tesseract, which you install yourself; it runs on this machine and ships no models. On the command line it is `pikna ocr`.
- **Pinning**: `F3` pins the picture (the boxed part while cropping) above all other windows; it stays wherever you drag it, and can be zoomed, made translucent or shrunk to a thumbnail; `Shift+F3` pins the screenshot on the clipboard. Each pinned window is its own process, and the pins stay when the viewer window is closed. On the command line it is `pikna pin`.
- **Robust**: what gets opened is often a file of unknown origin, so Pikna has fuzzing, isolated processes and memory estimation. See [Quality and robustness](docs/en/quality.md).
- **Two languages**: the interface, the command-line help and the documentation come in both English and Chinese; the language follows the system, and you can choose it in Settings or with the environment variable `PIKNA_LANG`.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/images/en/gallery.jpg" alt="The gallery: the whole window is a wall of thumbnails, the selected cell has a bright frame, each cell has its file name below it, and the bottom bar shows the selected picture’s name, pixel size, file size, modified time and position in the list"><br><sub><b>Gallery</b>: <code>Shift+G</code>; the arrow keys move, <code>Enter</code> opens, and <code>Ctrl</code>+wheel changes the thumbnail size.</sub></td>
    <td width="50%"><img src="docs/images/en/strip.jpg" alt="The thumbnail strip: a row of thumbnails under the picture, the one being viewed in a bright frame"><br><sub><b>Thumbnail strip</b>: <code>Shift+T</code>; click a thumbnail to go there; it does not cover the picture.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/en/guide.jpg" alt="The controls page: all mouse actions and shortcuts, listed at the top-left"><br><sub><b>Controls page</b>: press <code>F1</code> any time; it also appears once on its own the first time you start with a picture.</sub></td>
    <td width="50%"><img src="docs/images/en/info.jpg" alt="The details panel: file, histogram, camera and shooting parameters"><br><sub><b>Details</b>: press <code>E</code> for EXIF, the histogram and the color profile.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/en/convert.jpg" alt="The batch convert panel: format, quality, subsampling, size limit and other options"><br><sub><b>Batch convert</b>: press <code>T</code> to convert a whole folder in one go.</sub></td>
    <td width="50%"><img src="docs/images/en/settings.jpg" alt="The settings window: a navigation tree on the left; with ctrl typed in the search box at the top, every page and group shows how many items matched; the list on the right is divided into groups, and each command shows the key it is bound to now"><br><sub><b>Settings</b>: <code>Ctrl+,</code>; a separate window with navigation on the left and search on top; the window, the command line and the configuration file all change the same thing.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/en/palette.jpg" alt="The command palette: typing rot leaves three commands, rotate left, rotate right and rotate by angle, each with its shortcut on the right"><br><sub><b>Command palette</b>: <code>Ctrl+Shift+P</code>; type a few letters to filter the commands, and press <code>Enter</code> to run one.</sub></td>
    <td width="50%"><img src="docs/images/en/edit-view.jpg" alt="The edit view: the editing toolbar at the top, a column of parameter panels on the right, and the status bar at the bottom"><br><sub><b>Edit view</b>: press <code>Tab</code>; the toolbar, panels and status bar do not cover the picture, and <code>D</code> compares with the original at any time.</sub></td>
  </tr>
</table>

![On the left the whole vector picture scaled down to 38%, on the right zoomed in to 612%, with the lines still sharp](docs/images/en/vector.jpg)

## Install

Pikna has no stable release yet. The current pre-release is 0.1.0-rc.2 on GitHub Releases; you can also build it yourself.

**Windows**

1. Download `pikna-0.1.0-rc.2-windows-x86_64.zip` from [GitHub Releases](https://github.com/wenmin92/pikna/releases) (or [build it yourself](docs/en/install.md#build-it-yourself)) and unpack it.
2. Keep `pikna.exe` and `pikna.com` in the same folder, for example `C:\Tools\pikna\`; double-click `pikna.exe`, or drag a picture onto it.
3. To make it the default image viewer: in the right-click menu choose “More → Set as default viewer…”, check the formats you want (a few common groups, or write your own), and click “Set as default (experimental)”; on the command line it is `pikna set-default`. If the system does not accept it (newer versions of Windows 11 ignore a default set this way), fall back to `pikna register` and pick Pikna yourself in the system settings that open next; here is [the easiest way to click through](docs/en/install.md#set-it-as-the-default-image-viewer).

**Linux**

1. Download the Linux package for your machine from [GitHub Releases](https://github.com/wenmin92/pikna/releases) (or [build it yourself](docs/en/install.md#build-it-yourself)), unpack it, put `pikna` in a directory on your `PATH`, for example `~/.local/bin/`, and make sure it is executable.
2. To show Chinese text you need a font that covers Chinese; `libxkbcommon` is required, [details](docs/en/install.md#system-requirements).
3. Run `pikna register` to register it as the default image viewer; no root is needed.

**macOS** (Apple silicon)

1. Download `pikna-0.1.0-rc.2-macos-aarch64.zip` from [GitHub Releases](https://github.com/wenmin92/pikna/releases) and unpack the app bundle `Pikna.app` (or [build it yourself](docs/en/install.md#build-it-yourself) and pack it with `bash tools/make-macos-app.sh`).
2. Drag it into “Applications”. The build has no Apple developer certificate, so the first time you open it you have to click “Open Anyway” in “System Settings → Privacy & Security”: [how](docs/en/install.md#opening-it-the-first-time-on-macos).
3. To make it the default image viewer: select a picture in the Finder, press `⌘I`, set “Open with” to Pikna, and click “Change All…”.
4. To use it in a terminal: `pikna photo.jpg` (make a link first, [see the installation guide](docs/en/install.md#where-to-put-it-and-how-to-use-it-in-a-terminal)).

Opening files through the Finder and the Dock has not been tried on a real Mac; [details](docs/en/limitations.md#default-app-and-the-app-bundle-macos).

For step-by-step instructions, system requirements and how to uninstall, see the **[installation guide](docs/en/install.md)**.

## Use

1. **Open**: `pikna photo.jpg`, or drag a file, folder or archive onto the window, or press `O`. The other pictures in the same folder can be paged through.
2. **Page**: `←` `→`, or the mouse’s back and forward buttons, or `PgUp` `PgDn`.
3. **Pick**: `Shift+T` toggles the thumbnail strip at the bottom and `Shift+G` toggles the wall of thumbnails (the gallery); `G` opens the file list: type a few letters to filter, and press `Enter` to go to that picture.
4. **Zoom**: the wheel, centered on the pointer; `F` switches between “fit to window” and “actual size”.
5. **Move and scroll**: a left-drag moves the window; when the picture is bigger than the window, **hold the right button and drag** to scroll it.
6. **Not sure what to do?** Press `F1`: the top-left lists every mouse action and shortcut that is in effect now. In the right-click menu the commands are grouped by purpose; the command palette (`Ctrl+Shift+P`) is faster: type a few letters to filter, and press `Enter` to run one.
7. **Edit and save**: `Tab` enters the edit view (`D` compares with the original); `L` `R` rotate, `C` crops, `A` adjusts color, `Ctrl+Z` undoes, `Ctrl+S` saves as.
8. **Batch convert and batch rename**: `T` converts formats and `Shift+F2` renames; on the command line they are `pikna convert album\ -o small\ --fit 1920 -f jpg` and `pikna rename`.
9. **Recognize text**: `Ctrl+Shift+T`; on the command line it is `pikna ocr screenshot.png` (for what to install, see the [installation guide](docs/en/install.md#what-text-recognition-ocr-needs)).
10. **Pin**: `F3` pins the current picture above all other windows and `Shift+F3` pins the picture on the clipboard; the wheel zooms, `Ctrl`+wheel changes the opacity, the middle button resets, `M` shrinks it to a thumbnail, and a double-click or `Esc` closes it; on the command line it is `pikna pin image.png`.
11. **Quit**: `Esc` or a double-click.

For a gentler start, see the **[quick start](docs/en/quickstart.md)**; for every feature, see the **[usage reference](docs/en/usage.md)**.

## Supported formats

| Category | Formats |
| --- | --- |
| Everyday images | PNG (including APNG), JPEG (including MPO), GIF, WebP, BMP, ICO / CUR / ANI, ICNS, TGA, PNM, QOI, TIFF (including multi-page) |
| Newer formats | JPEG XL, JPEG 2000, HEIC / AVIF (through the system’s decoder), JPEG XR (Windows only) |
| Vector and documents | SVG / SVGZ, PDF, Illustrator’s AI, EPS (preview image), EMF / WMF (Windows only) |
| Design software | PSD / PSB, GIMP’s XCF, Aseprite, OpenRaster, Krita, Procreate, Sketch, Adobe XD, Figma, CorelDRAW, Affinity, Paint.NET, Clip Studio, InDesign (for the last ones, the preview image stored in the file) |
| Camera and HDR | More than thirty kinds of camera raw files, Radiance HDR, PFM, OpenEXR |
| Games and 3D | DDS, Valve’s VTF, Blizzard’s BLP, Quake II’s WAL (needs the game’s palette next to it), KTX / KTX2, ASTC, PKM, PVR / CCZ, Basis Universal, Blender thumbnails |
| Film and science | DPX, Cineon, FITS |
| Legacy formats | PCX / DCX, SGI, Sun Raster, XBM, XPM, WBMP, XWD, PlayStation’s TIM, MSP, MacPaint, PICT, Amiga’s IFF, Kodak Photo CD, Autodesk’s FLI / FLC animations |
| Archives | ZIP / CBZ, RAR / CBR, 7z / CB7, TAR (including gzip-, xz- and zstd-compressed ones); the pictures inside are paged through like a folder |

For how far each format is read and what the trade-offs are, see [“Supported formats” in the usage reference](docs/en/usage.md#12-supported-formats) and [Known limitations](docs/en/limitations.md).

## Platforms and how far they have been verified

| Platform | How far it has been verified |
| --- | --- |
| Windows | The main platform. Besides the automated tests, scripts that drive the real window have checked panels, keys, text input through an input method, the clipboard, renaming, settings, default-app registration and so on. Nobody has used it day to day for a long time, so the “feel” of dragging and zooming still has to be tested; for the experimental one-click default, the check algorithm was compared with values the system wrote itself, but whether the system accepts a newly written value has not been tried on several Windows versions. |
| Linux | CI compiles it, runs all the tests, starts it in a virtual display, checks the window, and registers and undoes the default app (one self-hosted machine for each of x86_64 and ARM64, both running on every push); window, clipboard and text input were also tried in WSLg. Both X11 and Wayland compile, but there has not been enough use on a real desktop. |
| macOS | CI on a real Mac compiles it, runs the static checks and all the tests, then builds `Pikna.app` and checks its structure (Info.plist, icon, signature, and that the program in the bundle can convert a picture); but **nobody has actually used the graphical interface on it**: the window, opening files from the Finder and the Dock, and choosing Pikna under “Open With” have not been tried, and there is no smoke test that drives the window. It is Apple silicon only, with no developer certificate and no notarization. |

Nobody has actually set the wallpaper on any platform (the commands and paths are checked by unit tests); for printing, it was confirmed on Windows that the print wizard opens, and on Linux and macOS it has not been tried.

What is missing, and what has trade-offs, is collected in [Known limitations](docs/en/limitations.md).

## Documentation

Start from the [documentation home](docs/en/README.md), which points you to the right page for your situation. The documentation is also available in [Chinese](docs/README.md).

| Document | What is in it |
| --- | --- |
| [Quick start](docs/en/quickstart.md) | Your first time: open, page, zoom, pick, edit, convert, with screenshots |
| [Installation](docs/en/install.md) | Download or build, system requirements, setting it as the default image viewer, uninstalling |
| [How to…](docs/en/howto.md) | Find a way by “what I want to do”: convert formats, shrink a file, rename in bulk, recognize text… |
| [Usage reference](docs/en/usage.md) | Every feature, the key table, the command line, settings, supported formats |
| [Troubleshooting](docs/en/troubleshooting.md) | What to do when it will not open, does not respond or shows an error, and how to write a useful problem report |
| [Privacy and security](docs/en/privacy.md) | What it touches, and how it treats untrusted files |
| [Size](docs/en/size.md) | Why it is this big, what each format costs, how to trim it |
| [Quality and robustness](docs/en/quality.md) | Tests, fuzzing, memory, isolation |
| [Known limitations](docs/en/limitations.md) | What is missing, and what has trade-offs |
| [Roadmap](docs/en/roadmap.md) | What comes next, the gate for 0.1.0, open decisions |
| [Contributing](CONTRIBUTING.md) | Development environment, code style, commits and pull requests |

## Contributing

You are welcome to help make Pikna better, and you do not have to write code:

- **Try it on your own computer**: macOS and Linux desktops need this most; if something stalls or feels awkward, telling us is a big help.
- **Send samples**: real files in all kinds of formats (with clear copyright) are the best material for testing decoders.
- **Improve the docs**: if something is unclear or wrong, just fix it.
- **Fix bugs, add features**: pick up an [issue](https://github.com/wenmin92/pikna/issues), or first talk over your idea in [Discussions](https://github.com/wenmin92/pikna/discussions).

The development environment, build and test commands, code style, commit conventions and how to add a new format are all in **[Contributing](CONTRIBUTING.md)**.

## Talk to us

- **Questions and help**: [“Q&A” in Discussions](https://github.com/wenmin92/pikna/discussions/categories/q-a).
- **Ideas and suggestions**: [“Ideas” in Discussions](https://github.com/wenmin92/pikna/discussions/categories/ideas).
- **Show what you do with it**: [“Show and tell” in Discussions](https://github.com/wenmin92/pikna/discussions/categories/show-and-tell).
- **Report a bug or request a feature**: use the templates in [Issues](https://github.com/wenmin92/pikna/issues/new/choose). For a file that will not open, please attach a sample that reproduces it.

Issues, pull requests and Discussions can be written in English or Chinese.

## License

Pikna’s own code is released under [MPL-2.0](LICENSE). `vendor/` holds patched versions of third-party code, each keeping its original license; the licenses of the third-party libraries linked into the finished program are listed in `THIRD-PARTY-NOTICES.txt`, which ships with it.

<!-- translated-from: 2ee2a803f072 -->
