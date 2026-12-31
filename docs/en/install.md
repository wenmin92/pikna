# Installation

Pikna has no stable release yet. The current pre-release is published on GitHub Releases; there is no installer. You can [download the pre-release](#download-a-pre-release) or [build it yourself](#build-it-yourself). For the newest development build, [download a build from CI](#download-a-build-from-ci).

- [Download a pre-release](#download-a-pre-release)
    - [Opening it the first time on macOS](#opening-it-the-first-time-on-macos)
- [Download a build from CI](#download-a-build-from-ci)
- [Build it yourself](#build-it-yourself)
- [System requirements](#system-requirements)
- [What text recognition (OCR) needs](#what-text-recognition-ocr-needs)
- [Where to put it, and how to use it in a terminal](#where-to-put-it-and-how-to-use-it-in-a-terminal)
- [Set it as the default image viewer](#set-it-as-the-default-image-viewer)
- [Check that it works](#check-that-it-works)
- [Uninstall](#uninstall)

## Download a pre-release

1. Open the repository’s [Releases page](https://github.com/wenmin92/pikna/releases) and download the file that matches your system:

   | System | File | What is inside |
   | --- | --- | --- |
   | Windows, 64-bit | `pikna-0.1.0-rc.2-windows-x86_64.zip` | `pikna.exe`, `pikna.com`, `README.txt`, `LICENSE`, `THIRD-PARTY-NOTICES.txt` |
   | Linux, 64-bit (x86_64) | `pikna-0.1.0-rc.2-linux-x86_64.tar.gz` | `pikna`, `README.txt`, `pikna.desktop`, `pikna.png`, `LICENSE`, `THIRD-PARTY-NOTICES.txt` |
   | Linux ARM64 | `pikna-0.1.0-rc.2-linux-aarch64.tar.gz` | `pikna`, `README.txt`, `pikna.desktop`, `pikna.png`, `LICENSE`, `THIRD-PARTY-NOTICES.txt` |
   | macOS (Apple silicon) | `pikna-0.1.0-rc.2-macos-aarch64.zip` | the app bundle `Pikna.app` |

2. Unpack it into a folder you will keep. The Windows zip has the files at its root; each Linux archive has one folder inside; the macOS zip contains the app bundle `Pikna.app`.
3. To check the download, download `SHA256SUMS` too and compare the checksum of your file with `Get-FileHash <file>` (PowerShell / `pwsh`), `sha256sum <file>` (Linux) or `shasum -a 256 <file>` (macOS).

Notes:

- **macOS**: there is a build for Apple silicon (M-series) only, not for Intel Macs. On an Intel Mac, please [build it yourself](#build-it-yourself).
- **Linux**: the builds are made for glibc 2.28 (they are built with zig, which pins the glibc symbol versions the binary asks for at 2.28, and the pipeline has a check for it), so any system whose glibc is 2.28 or newer meets the requirement: Debian 10, Ubuntu 18.10, RHEL 8 and everything newer. Older systems (Ubuntu 18.04, Debian 9, CentOS 7) stop at startup with something like ``version `GLIBC_2.28' not found``; please [build it yourself](#build-it-yourself) there. `ldd --version` shows the glibc version of your system. **Verified**: the x86_64 CI build passed the smoke tests, window and pin included (the window opened on Xvfb), in minimal root file systems (set up with `chroot`) of Debian 10 and Rocky Linux 8 (both glibc 2.28), Debian 12 and Ubuntu 20.04; on Ubuntu 22.04 only the command-line part was run, and on 24.04 it was only confirmed to start. **Not verified**: a real machine that old (inside the `chroot` the kernel is WSL’s, not the distribution’s own), the ARM64 build on glibc 2.28 (the ARM64 CI machine runs a recent system), and a real desktop (Wayland, GNOME, KDE).
- The builds are not code-signed. On Windows, SmartScreen may show “Windows protected your PC” the first time you run it: click “More info”, then “Run anyway”. For macOS, see the next section.

### Opening it the first time on macOS

1. Double-click `pikna-0.1.0-rc.2-macos-aarch64.zip` to get `Pikna.app`, and drag it into the “Applications” folder.
2. Double-click it to open. The build has no Apple developer certificate and has not been notarized; it only carries an ad-hoc signature (which lets the system verify that the bundle has not been altered, but does not say who the developer is). So the system blocks it because it cannot verify the developer. Follow [Apple’s instructions](https://support.apple.com/guide/mac-help/open-a-mac-app-from-an-unidentified-developer-mh40616/mac): go to “System Settings → Privacy & Security”, scroll to the “Security” section, click “Open Anyway”, and enter your login password. That button is only there for about an hour after the app has just been blocked, and you only need to do this once. Apple warns that bypassing the security settings is the most common way a Mac gets infected, so only do it for a build whose origin you are sure about (for example one you downloaded from this repository’s Releases page yourself, or built yourself).
3. If the Settings page is too much trouble, you can instead remove the quarantine flag that the system put on the downloaded file, in a terminal: `xattr -dr com.apple.quarantine /Applications/Pikna.app`. This has not been tried on a real Mac.

## Download a build from CI

Every push is built by CI. These are development builds, not releases, and they are kept for **one day only** (see the notes below).

1. Open the repository’s [Actions page](https://github.com/wenmin92/pikna/actions/workflows/ci.yml) and click the latest successful run (green check mark).
2. Scroll to **Artifacts** at the bottom of the page and download the archive that matches your system:

   | System | Artifact | What is inside |
   | --- | --- | --- |
   | Windows, 64-bit | `pikna-windows-x86_64` | `pikna.exe`, `pikna.com`, `LICENSE`, `THIRD-PARTY-NOTICES.txt` |
   | Linux, 64-bit (x86_64) | `pikna-linux-x86_64` | `pikna`, `LICENSE`, `THIRD-PARTY-NOTICES.txt` |
   | Linux ARM64 | `pikna-linux-aarch64` | `pikna`, `LICENSE`, `THIRD-PARTY-NOTICES.txt` |
   | macOS (Apple silicon) | `pikna-macos-aarch64` | `Pikna-macos-aarch64.zip` (it contains the app bundle `Pikna.app`), `LICENSE`, `THIRD-PARTY-NOTICES.txt` |

3. Unpack it into a folder you will keep. On macOS you unpack twice: GitHub wraps the artifact in a zip, and the `Pikna-macos-aarch64.zip` inside has to be unpacked once more to get the app bundle (the bundle has to travel inside a zip so that the program in it keeps its executable permission).

Notes:

- Downloading artifacts requires a GitHub login; if you have no account, please [build it yourself](#build-it-yourself).
- Artifacts are kept for **one day only**, because a free GitHub account has only 500 MB of storage and storing every build would fill it quickly. Once they expire, the run page no longer has an Artifacts section: click “Run workflow” on the Actions page to start a new run (the Linux ARM64 build takes more than twenty minutes), or [build it yourself](#build-it-yourself).
- The system-specific notes and the first-run warnings are the same as for the release builds; see [Download a pre-release](#download-a-pre-release).

## Build it yourself

You only need Rust 1.92 or newer (install it from [rustup.rs](https://rustup.rs)).

1. Get the source:

   ```text
   git clone https://github.com/wenmin92/pikna.git
   cd pikna
   ```

2. Build:

   ```text
   cargo build --release
   ```

3. The result is in `target/release/`: `pikna.exe` on Windows, `pikna` on Linux and macOS.

Details for each system:

- **Windows**: CI and the size gate use the GNU toolchain (`x86_64-pc-windows-gnu`). The result depends only on DLLs that ship with the system, so no VC++ runtime is needed. The MSVC toolchain has not been verified.
  1. `rustup toolchain install stable-x86_64-pc-windows-gnu`, then `rustup default stable-x86_64-pc-windows-gnu`.
  2. Install MinGW-w64’s `gcc` and `windres`: with [MSYS2](https://www.msys2.org), run `pacman -S mingw-w64-x86_64-gcc`, then add `C:\msys64\mingw64\bin` to `PATH`.
  3. Also build the launcher for terminals: `cargo build --release -p pikna-com`, rename `target\release\pikna-com.exe` to `pikna.com`, and put it in the same folder as `pikna.exe`. See [Known limitations → Terminals and scripts (Windows)](limitations.md#terminals-and-scripts-windows) for why it is needed.
- **Linux**: no development packages are needed; the libraries for the windowing system and the keyboard are loaded at run time.
- **macOS**: you only need Rust, plus the system’s own `plutil`, `codesign` and `ditto` (used to make the app bundle). After `cargo build --release`, `bash tools/make-macos-app.sh` packs the result into `target/macos/Pikna.app` (with an Info.plist, an icon and an ad-hoc signature) and a `Pikna-macos-<arch>.zip` in the same folder; `bash tools/smoke-macos.sh` then checks the bundle’s structure. A bundle you build yourself has no quarantine flag from a download, so the system normally does not block it. You can also use the bare `target/release/pikna` executable, but it will not appear in the Finder’s “Open With” list.

If you want a smaller build, you can leave out the formats you do not need at build time, for example `cargo build --release --no-default-features --features "gif,webp,legacy,tiff"`; see [Size](size.md#how-to-get-a-smaller-build).

## System requirements

| System | What you need |
| --- | --- |
| Windows | Nothing to install. For HEIC, install “HEIF Image Extensions” and “HEVC Video Extensions” from the Microsoft Store; for AVIF, install “HEIF Image Extensions” and “AV1 Video Extension”. If something is missing, the error message shown when opening fails says which one. |
| Linux | The keyboard library `libxkbcommon` (plus `libxkbcommon-x11` on X11 desktops, and the window libraries `libx11-6`, `libx11-xcb1`, `libxcursor1`, `libxi6` and `libxrandr2`: desktop systems usually have them, minimal installs may not, and without them it stops with `Failed to load one of xlib's shared libraries` and says which packages to install); a font that covers Chinese, otherwise Chinese characters in file names and in the Chinese interface show up as boxes; for HEIC and AVIF, `libheif` and the HEVC and AV1 decoder plug-ins; for the clipboard, `wl-copy` (Wayland) or `xclip` (X11); to make pinned images translucent on X11, `xprop` as well. |
| macOS | Nothing extra. HEIC and AVIF are decoded by the system’s ImageIO. |

On Debian or Ubuntu:

```text
sudo apt install libxkbcommon0 libxkbcommon-x11-0 fonts-noto-cjk
sudo apt install libx11-6 libx11-xcb1 libxcursor1 libxi6 libxrandr2        # on a minimal install, the window libraries an X11 desktop needs
sudo apt install libheif1 libheif-plugin-libde265 libheif-plugin-aomdec    # when you need HEIC and AVIF
sudo apt install xclip                                                    # when you need the clipboard on an X11 desktop
sudo apt install x11-utils                                                # when you need translucent pins on an X11 desktop (includes xprop)
```

On Fedora and Arch, install `libxkbcommon` and `libxkbcommon-x11`. A minimal RHEL-family install (tried on Rocky Linux 8) also needs `libX11`, `libX11-xcb`, `libXcursor`, `libXi` and `libXrandr`; the package names of the window libraries on Fedora and Arch have not been verified. For the limits of pinning, see [Known limitations → Pinning](limitations.md#pin-image).

## What text recognition (OCR) needs

Recognizing text (“Recognize text…” in the window, and `pikna ocr` on the command line; see [How to… → Recognize the text in an image](howto.md#recognize-the-text-in-an-image)) uses the engines each system already has. Pikna ships no recognition models of its own, so not installing anything does not affect the other features.

- **Windows**: it uses the system’s own recognition, and for each language you want recognized you need that language’s “Optical character recognition” (OCR) feature. Go to “Settings → Time & language → Language & region”, click “Add a language” next to “Preferred languages”, pick the language (for example “Chinese (Simplified, China)”), make sure “Optical character recognition” is checked on the “Install language features” page, and click “Install”. You do not have to make it the display language. Alternatively, open PowerShell (`pwsh`) as administrator: `Get-WindowsCapability -Online | Where-Object { $_.Name -Like 'Language.OCR*' }` lists what exists, and `Get-WindowsCapability -Online | Where-Object { $_.Name -Like 'Language.OCR*zh-CN*' } | Add-WindowsCapability -Online` installs one (replace `zh-CN` with the language you want; it can take a few minutes). If a language is not in the list, Windows has no recognition for it. Once it is installed, `pikna ocr --list-languages` shows it.
- **macOS**: it uses the system’s Vision framework; nothing to install. Which languages it can read depends on the macOS version; `pikna ocr --list-languages` lists them.
- **Linux**: there is no engine built in; install tesseract and the data for the languages you need. On Debian and Ubuntu: `sudo apt install tesseract-ocr tesseract-ocr-chi-sim` (the language data packages are named `tesseract-ocr-<language>`); on other distributions, install their `tesseract` packages.
- **On any system you can install tesseract yourself**: on Windows, `winget install UB-Mannheim.TesseractOCR` (check the languages you want in the installer), on macOS, `brew install tesseract tesseract-lang`. Pikna first looks at the location written in the setting `ocr.tesseract`, then at `PATH`, then at the usual install locations (`C:\Program Files\Tesseract-OCR\` on Windows, Homebrew’s folder on macOS), so after installing you normally do not need to configure anything. When the system’s engine is not usable, or you prefer tesseract, set `ocr.engine` to `tesseract`.

## Where to put it, and how to use it in a terminal

- **Windows**: put `pikna.exe` and `pikna.com` in the same folder, for example `C:\Tools\pikna\`. To type `pikna` in a terminal anywhere, add that folder to `PATH` (“Settings → System → About → Advanced system settings → Environment Variables”). `pikna.com` must sit next to `pikna.exe`.
- **Linux**: put `pikna` in a directory on your `PATH`, for example `~/.local/bin/`, and make sure it is executable: `chmod +x ~/.local/bin/pikna`.
- **macOS**: drag `Pikna.app` into “Applications”. To type `pikna` in a terminal, make a link to the program inside the bundle: `sudo ln -s /Applications/Pikna.app/Contents/MacOS/pikna /usr/local/bin/pikna` (`/usr/local/bin` is on the default `PATH`; if the folder does not exist, run `sudo mkdir -p /usr/local/bin` first). The link points at the same program inside the bundle, so the command line works the same way.
- **Portable mode**: put a `pikna.toml` next to the executable and Pikna uses it as its configuration file and keeps its state in `pikna-state.toml` next to it. Copy the whole folder wherever you like. See the [usage reference](usage.md#where-the-configuration-file-is) and [Troubleshooting → Where the configuration files are](troubleshooting.md#where-the-configuration-files-are).

## Set it as the default image viewer

The command `pikna register` and “More → Set as default viewer…” in the right-click menu do the same thing. They only change the current user’s settings and need no administrator rights.

**Windows**: try the easy way first. “More → Set as default viewer…” in the right-click menu opens the “Default app” page of the settings window; check the formats you want (groups such as common pictures and camera raw files, or write your own) and click “Set as default (experimental)”. Pikna writes the entry in which the system records “who the user chose” and immediately asks the system whether it accepts it; if not, Pikna takes it back, says why on the page, and falls back to the approach below. “Restore the previous” (or `pikna set-default --undo`) switches back to the previous default app. Newer versions of Windows 11 ignore the way “Set as default (experimental)” writes the setting; in that case use the manual approach below. The details and the safeguards are in the [usage reference](usage.md#one-click-default-on-windows-experimental).

The manual approach: after registering, one more step is left, which you do yourself in the system settings. Neither Windows 10 nor Windows 11 allows a program to make itself the default (the system validates the user’s choice). What Pikna can do is register itself as a “possible default app” and open the settings page for you. How to click through it most easily depends on the version:

- **Windows 10**: click “Photo viewer” on the settings page and choose Pikna. Common formats such as JPG, PNG, BMP, GIF and TIFF are usually switched in one go; for any that are not, choose them one by one under “Choose default apps by file type” at the bottom of the same page.
- **Windows 11**: the settings page jumps straight to Pikna, with one row for each type under its name: click a row, choose Pikna, and confirm. Windows 11 has no “set all” button (only browsers have one), so you go one by one; the common ones (JPG, PNG, WebP, GIF…) are enough, and for the rest you can still use “Open with” in the right-click menu when you need it.

**Linux**: `pikna register` writes three files, all under your own home directory: `~/.local/share/applications/pikna.desktop`, the icon, and `~/.config/mimeapps.list`. It puts Pikna first for each image type and leaves the previous default apps behind it as alternatives. When it has finished, the default is set.

**macOS**: default apps are managed by the Finder, and Pikna cannot choose for you. Use the app bundle (the bare executable is not in the Finder’s “Open With” list), then follow [Apple’s instructions](https://support.apple.com/guide/mac-help/choose-an-app-to-open-a-file-on-mac-mh35597/mac): in the Finder, select a picture, press `⌘I` (File → Get Info), set “Open with” to Pikna, and click “Change All…”; from then on, files of that type open in Pikna. Do the same for the other formats. `pikna register` and “More → Set as default viewer…” in the right-click menu only describe these steps. Every readable format is declared in the app bundle, but with the rank of “alternate”, so installing it does not push out the previous default such as Preview. This has not been tried on a real desktop; see [Known limitations → Default app and the app bundle (macOS)](limitations.md#default-app-and-the-app-bundle-macos).

The “Default apps” list only offers picture formats. PDF, Illustrator and EPS, and the project files of design software have default apps of their own and are not listed there, so that their default is not replaced by Pikna by mistake; those formats still show Pikna under “Open with”. For more, see the [usage reference](usage.md#11-registering-as-the-default-image-viewer).

## Check that it works

```text
pikna --version
pikna photo.jpg
```

The first command prints the version number. The second opens a picture; the first time you start it, a page of controls pops up. Press `Esc` to close it, and press `F1` whenever you want it back. Then continue with the [quick start](quickstart.md).

## Uninstall

1. If you registered Pikna as the default image viewer, undo that first: `pikna unregister` removes everything the registration wrote and restores the previous default app. On macOS nothing was registered; to get the previous default app back, choose it again in the Finder.
2. Delete the executable (on Windows `pikna.exe` and `pikna.com`; on macOS, drag `Pikna.app` to the Trash, and delete the link if you made one).
3. To clear the settings as well, delete the configuration folder: `%APPDATA%\pikna\` on Windows, `~/Library/Application Support/pikna/` on macOS, `~/.config/pikna/` on Linux.

<!-- translated-from: 4c47cc373a18 -->
