# Changelog

All notable changes to Pikna are recorded here, one section per version, newest first, grouped as Added, Changed, Fixed and Known issues. The version numbers and the rules for keeping this file are in [Contributing](CONTRIBUTING.md#version-numbers-and-the-changelog).

## 0.1.0 (unreleased)

The first public preview. There is nothing earlier to change or fix, so this section only has what is new and what is known to be missing. For how each feature works, see the [usage reference](docs/en/usage.md).

### Added

- **Small and self-contained**: one executable on each system (about 11 MiB on Windows). Nothing else has to be installed on Windows or macOS; on Linux it uses the keyboard and window libraries that a desktop system already has, which a minimal install may lack (see [Install](docs/en/install.md)); when one is missing, the error says which packages to install.
- **A short note in the Windows zip**: `README.txt` explains, in English and Chinese, how to start the portable program, what SmartScreen shows for an unsigned build, how to use it in a terminal, and where settings are stored.
- **Older Linux systems**: the Linux builds ask for no more than glibc 2.28, which is the level of Debian 10, Ubuntu 18.10 and RHEL 8, and CI checks this on every build.
- **Viewing**: the whole window is the picture, with no title bar and no permanent toolbar. Open a file, folder or archive from the command line, by dragging it onto the window, or with `O`, and the other pictures next to it can be paged through. The wheel zooms around the pointer, dragging with the right button scrolls the picture, and dragging with the left button moves the window. Decoding happens on background threads, the old picture stays until the next one is ready, and the neighbors are decoded ahead of time.
- **Many formats**: more than forty kinds and more than a hundred and sixty extensions, from PNG, JPEG, WebP, HEIC, AVIF and JPEG XL to PSD, camera raw files, SVG and PDF, and ZIP, RAR, 7z and TAR archives that are paged through like folders ([the full list](README.md#supported-formats)). SVG, PDF and AI are re-rendered at the zoom you are looking at, so lines and text stay sharp.
- **Browsing**: a thumbnail strip (`Shift+T`); a gallery that turns the window into a wall of thumbnails (`Shift+G`), where `Delete` puts the selected picture into the Recycle Bin (the Trash on macOS and Linux); a file list (`G`) that filters as you type.
- **Editing**: rotate (also by drawing a line to straighten), crop, perspective correction, color adjustment including levels, and filters, all with undo, in an edit view whose toolbar and panels do not cover the picture (`Tab`); compare with the original at any time (edited, original, or a left/right split). Rotating and flipping a JPEG changes the compressed data directly, so nothing is lost.
- **A closer look**: a color picker (`K`; HEX, RGB, HSL, HSV or CMYK), one red, green or blue channel at a time (`X`), a reference picture to keep comparing against while you page, with a pixel-by-pixel difference (`Shift+D`), and EXIF, a histogram and the color profile (`E`).
- **Converting**: save as PNG, JPEG, WebP (lossless only), GIF, TIFF or BMP; convert a whole folder from the window (`T`) or on the command line (`pikna convert`); save every frame of an animation as its own file (`pikna frames`).
- **Organizing**: batch rename with templates, sequence numbers and find and replace, with a preview and undo (`Shift+F2`, `pikna rename`); cut files and paste them in the file manager; open the system’s file properties; sort by date taken; jump to the previous and next folder.
- **Text recognition**: find the text in a picture, select it character by character, and copy it or save it as text (`Ctrl+Shift+T`, `pikna ocr`). It uses the engine the system already has on Windows and macOS, or Tesseract, which you install yourself (on Linux it is the only choice); it runs on your machine and ships no models.
- **Pinning**: keep a picture, the boxed part while cropping, or the screenshot on the clipboard above all other windows, where it can be zoomed, made translucent or shrunk to a thumbnail (`F3`, `Shift+F3`, `pikna pin`).
- **Touch**: on a touch screen the first finger acts as the mouse. A tap is a click, a drag is a drag, and dragging the viewer window or a pin window moves it with your finger. Pinching and the other gestures are not done yet.
- **Keys, commands and settings**: every key and mouse action can be rebound; `F1` lists what is in effect right now, and the command palette (`Ctrl+Shift+P`) finds a command from a few letters. The Settings window (`Ctrl+,`), the command line (`pikna config`) and `config.toml` all change the same settings.
- **Default app**: `pikna set-default` (experimental) and `pikna register` on Windows, `pikna register` on Linux, and “Open With” in the Finder on macOS.
- **Care with untrusted files**: fuzz tests for the decoders, memory estimates before large allocations, and isolated processes; see [Quality and robustness](docs/en/quality.md).
- **Two languages**: the interface, the command-line help and the documentation come in English and Chinese; the language follows the system, and can be set in Settings or with `PIKNA_LANG`.
- **Text as sharp as the system’s**: on Windows the interface text is drawn by the system’s own text engine, with the font’s hinting and your ClearType settings, so it looks the same as in other Windows programs. `PIKNA_TEXT=gray` forces grayscale, and `PIKNA_TEXT=builtin` goes back to Pikna’s own drawing. The right-click menu is about as compact as the system’s, too.

### Known issues

The full list is in [Known limitations](docs/en/limitations.md); these are the ones you are most likely to meet.

- **Nobody has used the macOS window.** CI builds `Pikna.app` on a real Mac and runs all the tests, but opening files from the Finder and the Dock, “Open With”, and the window itself have not been tried on a real Mac. The package is Apple silicon only, with no developer certificate and no notarization, so the first launch needs “Open Anyway” in System Settings.
- **Linux has had little real use.** CI starts it in a virtual display on x86_64 and ARM64, and the window, clipboard and text input were tried in WSLg; both X11 and Wayland compile, but there has not been enough use on real desktops. The glibc 2.28 floor rests on a check of the binary’s symbols, and the x86_64 build has passed the smoke tests (window included) in Debian 10 and Rocky Linux 8 environments, both glibc 2.28, set up with `chroot`; nobody has run it on a real machine that old, and the ARM64 build has not run on glibc 2.28 at all.
- **The Windows build is not code-signed**, so SmartScreen may warn the first time you run it. The experimental one-click default app is ignored by newer versions of Windows 11; `pikna register` then opens the system settings so that you can pick Pikna yourself.
- **Text on Linux and macOS is softer than the system’s own.** There Pikna draws the glyphs itself, without hinting, so small text looks less crisp than in other programs; Windows uses the system’s text engine and does not have this problem.
- **The right-click menu is drawn inside the window**, the same dark menu on all three systems. Screen readers cannot read it, and in a very small window its rows scroll instead of reaching outside the window. On Windows, setting the environment variable `PIKNA_MENU=native` brings back the system’s menu.
- **Never tried on a real machine**: setting the wallpaper (on every system), a real touch screen (touch was tried on Windows only through the system’s touch injection), and printing on Linux and macOS (on Windows only the opening of the print wizard was confirmed).
