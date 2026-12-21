# Troubleshooting

When something goes wrong, do not worry yet. When Pikna cannot do something, the window or the info bar usually says why. Below, the usual situations are listed by “what you see”, with the likely causes and what you can do. If your problem is not here, go to the last section and tell us about it.

- [Try these three things first](#try-these-three-things-first)
- [Cannot open it, or it looks wrong](#cannot-open-it-or-it-looks-wrong)
- [Interface and controls](#interface-and-controls)
- [Global hotkeys of other programs do not respond](#global-hotkeys-of-other-programs-do-not-respond)
- [Saving, converting and deleting](#saving-converting-and-deleting)
- [Text recognition](#text-recognition)
- [Installing and starting](#installing-and-starting)
- [Settings and configuration files](#settings-and-configuration-files)
- [How to write a useful problem report](#how-to-write-a-useful-problem-report)

## Try these three things first

1. **Read the message.** A file that cannot be opened comes with a reason, a missing system component is named, and when memory runs short the message says how much is needed and how much is left. Doing what it says often solves the problem.
2. **Press `F1`.** A list appears at the top-left of the picture with the mouse actions and shortcuts that are in effect right now. If you cannot remember where a command is, press `Ctrl+Shift+P` (`Cmd+Shift+P` on macOS) to open the command palette and type a few letters to find it.
3. **Try a clean configuration.** Many “something is off” cases are caused by one setting. In a terminal, point Pikna at an empty folder as its configuration folder to see how it looks on a fresh install, without touching your own configuration:

   ```text
   # Windows PowerShell
   $env:PIKNA_CONFIG_DIR = "$env:TEMP\pikna-try"; pikna picture.jpg

   # Linux and macOS
   PIKNA_CONFIG_DIR=/tmp/pikna-try pikna picture.jpg
   ```

   If everything is fine when started like this, the problem is in your settings; go to [Settings and configuration files](#settings-and-configuration-files). In PowerShell the environment variable stays in the current window, so when you are done, remove it with `Remove-Item Env:PIKNA_CONFIG_DIR`, or simply close the window.

## Cannot open it, or it looks wrong

### One picture will not open

The reason is shown in the window. The usual ones:

- **The file itself is broken**, or only half of it was downloaded. Pikna confines decoding to that one file, so it only says “this one file cannot be opened”; it does not affect other pictures and does not crash the window.
- **The format is not supported.** The full list is in the [usage reference: supported formats](usage.md#12-supported-formats); some formats can be read but not written, see [Known limitations](limitations.md#formats-and-saving).
- **The picture is too large.** A picture can have at most about 270 million pixels (exactly 16384×16384); larger ones are refused.
- **Not enough memory.** Before opening, Pikna estimates how much memory decoding needs and compares it with the memory available right now. If it is not enough, it says “Out of memory” and tells you how much is needed and how much is left, instead of letting the system end the whole program and lose your unsaved changes with it. Close some programs and try again. For more, see the [usage reference: memory and large files](usage.md#13-memory-and-large-files).
- **A password-protected archive**, or a TAR compressed with bzip2, is not supported yet, and the message says so when you open it.

### HEIC or AVIF will not open

These two formats rely on the system’s decoders. When a component is missing, the message about the failed opening says which one.

- **Windows**: install “HEIF Image Extensions” from the Microsoft Store; HEIC also needs “HEVC Video Extensions”, and AVIF also needs “AV1 Video Extension”.
- **macOS**: decoded by the system’s own ImageIO; nothing to install.
- **Linux**: install `libheif` and the HEVC and AV1 decoder plug-ins; for the commands, see the [installation guide: system requirements](install.md#system-requirements).

### Opening is slow

- **A picture far into an archive**: 7z and RAR archives are often “solid”: to see a picture near the end, everything before it has to be unpacked first, which for an archive of several hundred MiB can take tens of seconds. The interface does not freeze while you wait.
- **JPEG 2000**: the decoder is pure Rust and single-threaded, so it is much slower than the other formats; a lossy 6000×4000 picture takes a few seconds.
- **SVG, PDF and EMF/WMF**: they are rendered in another process, with a one-minute time limit; one that takes too long is abandoned, with an explanation. When you page to another picture, one that is still being drawn is abandoned at once and does not hold you up.
- **Very large pictures**: decoding itself takes time. To make paging faster, keep the setting `browse.preload` (decode the neighboring pictures ahead of time) switched on; when the machine is short of memory, switch it off instead.

### The colors or the transparency look wrong

Look at the info bar and the details panel (`E`) first: they show the picture’s format, size and color profile. For formats that Pikna reads but with trade-offs, the info bar says what was taken; the trade-offs of every kind are listed in [Known limitations: formats that can be read, with trade-offs](limitations.md#formats-that-can-be-read-with-trade-offs). Multi-page documents (PDF, multi-page TIFF) and animations show one page or one frame at a time, by design.

## Interface and controls

### The window has no title bar. How do I close or move it?

No title bar is by design: the whole window is left to the picture. Dragging the picture with the left button moves the window; a double-click or `Esc` quits; a right-click or the Menu key opens the menu; the file’s information is in the info bar (`I`) and the details panel (`E`). The window still carries a title with the file name, which you can see in the taskbar and when switching windows.

### The toolbar has disappeared

The toolbar is hidden most of the time; move the pointer to the top edge of the window and it appears. To keep it from ever popping up, set `ui.toolbar` to `false` and use the shortcuts and the right-click menu instead. The toolbar in the edit view (`Tab`) is always there.

### I cannot find a command in the right-click menu

The main menu holds only the most common items; the rest are grouped into submenus by purpose: “Navigation”, “File”, “Edit”, “View”, “Image”, “Tools” and “More”. For example, sorting is in “Navigation → Sort”, the compare reference is in “Image → Compare reference”, and batch convert is under “Tools”. If you really cannot find it, press `Ctrl+Shift+P` to open the command palette and type a few letters: every command can be found there, with its shortcut written on the right.

### A shortcut does nothing

- Press `F1` and check that the list shows the key you think it does. Keys may have been changed, and the list always shows the keys that are in effect now.
- In a terminal, run `pikna keys` to list the keys and mouse actions every command is bound to right now.
- On the “Shortcuts” page of the settings window (`Ctrl+,`), select the command to see all of its keys, and capture new ones.
- On macOS, a shortcut that the documentation writes with `Ctrl` is normally `Cmd`; see the [conventions in the documentation](README.md#conventions-used-in-the-documentation).
- While the focus is in the settings window, a text box or a panel, some keys belong to them; for example `Esc` closes the panel first, and only the next press quits.

### The text and icons are too small, or too large

The size of the interface text is set by `ui.font_size`, in pixels at 100% scaling (10 to 24); on a high-resolution screen it is multiplied by the system’s scale factor as well. Menus, panels and messages all follow.

### The interface language is wrong

Use the setting `ui.language`: `zh` is Chinese and `en` is English, and a change takes effect at once; `auto` (including when it is unset) uses a valid `PIKNA_LANG` first and otherwise follows the system’s language (the first language in the system’s preference list that Pikna supports; English if none is supported). In other words, setting `PIKNA_LANG` to `zh` or `en` overrides the system language but not a language fixed in the setting. On Windows, the few messages printed by the `pikna.com` launcher itself do not read the configuration and still follow `PIKNA_LANG` and then the system language; everything displayed or printed by `pikna.exe` follows the order above.

### On Linux, Chinese characters show up as boxes

Pikna draws its text with the fonts installed on the system, so for Chinese characters (in file names, or when the interface is set to Chinese) you need a font that covers Chinese, such as `fonts-noto-cjk` or `fonts-wqy-microhei`.

### On Linux, it complains about a missing keyboard library at startup

Install `libxkbcommon0` (plus `libxkbcommon-x11-0` on X11 desktops); on Fedora and Arch, install `libxkbcommon` and `libxkbcommon-x11`. The libraries for the windowing system are loaded at run time, which is why a missing one is only found at startup.

## Global hotkeys of other programs do not respond

For example, after opening Pikna, the hotkey of a screenshot tool cannot be triggered. First, what Pikna does and does not do, stated plainly; then how to look into it.

**Pikna registers no global hotkeys, and it installs no keyboard hook to intercept keys.** A global hotkey belongs to the program that registered it and to the system; even when a window is in the foreground, the system hands the key to the program that registered it first and does not ask Pikna. Pikna only handles keys sent to its own windows.

We tried this on Windows: with the system’s own screenshot (`Win+Shift+S`) and with Snipaste, while Pikna was in all sorts of states (an empty window, viewing, fullscreen, the right-click menu open, the settings window, a pinned image, the edit view, the gallery, and after starting a second Pikna that handed its file to the first), pressing their hotkeys triggered them as usual. That was only an experiment on one of our computers. It did not cover every screenshot tool, every system version or every keyboard hook, and it has not been verified on macOS or Linux. So if you run into this, we very much want to know about your case.

### Check these things first

1. **Is Pikna really involved?** Press the same hotkey while a window such as Notepad is in the foreground, and then again after closing Pikna. Only if it fails when Pikna alone is in the foreground does Pikna have anything to do with it.
2. **Have you bound a bare `Alt` in Pikna?** Binding “a single press of `Alt`” to a command (written `"Alt" = "menu"` in the configuration) is not set by default. Many screenshot tools use hotkeys that contain `Alt` (a common one is `Alt+A`): the system hands the letter key straight to that program, while Pikna only sees `Alt` pressed and released, cannot tell that it was part of a combination, and the menu it opens also steals the focus that program has just taken. If you want to use this binding, first make sure none of your global hotkeys contain `Alt`.
3. **Is Pikna running as administrator?** Some tools implement global hotkeys with a keyboard hook, and for security Windows does not let a program with normal rights see the keys that go to a window with administrator rights. Start Pikna with normal rights, or run that tool as administrator too.
4. **Are two programs fighting over the same keys?** A global hotkey can be held by only one program, and the first to register gets it. Restart that tool, or give one of them a different key.

### If it is none of these

Please tell us in [Issues](https://github.com/wenmin92/pikna/issues/new/choose), and include:

- The system and its version, and the Pikna version (`pikna --version`).
- Which program and which hotkey.
- How you started Pikna: by double-clicking a picture, from a terminal, or after setting it as the default app.
- What state Pikna was in when it failed: an empty window, viewing, fullscreen, a menu open, or something else.
- Whether Pikna runs as administrator, and whether the same hotkey works while Notepad is in the foreground.

## Saving, converting and deleting

### “Overwrite file” is grayed out, or was refused

Overwrite file (`Ctrl+Alt+S`) is grayed out in these cases: there is nothing changed to save, an edit panel is open, the picture is a page inside an archive, or the picture was pasted (so there is no file yet). Clicking the grayed-out menu item or pressing its key makes the info bar say why.

In the following cases, writing back would quietly lose something, so Pikna refuses; please use Save as (`Ctrl+S`) instead: the original file’s format cannot be written (HEIC, camera raw files, PDF, SVG and the like); an animation whose format cannot hold animations (only GIF can); and a multi-page TIFF, where writing back would leave only the page in front of you.

### I want to save in a certain format, but it is not offered

The formats Pikna can write are PNG, JPEG, WebP, GIF, TIFF and BMP. HEIC, camera raw files, PDF and SVG can only be read, and in batch convert, “Original format” saves them as PNG instead. Only GIF can save a multi-frame animation; for one file per frame, use “Image → Export all frames…”.

### The WebP I saved is larger than the original

Pikna writes lossless WebP by default, so a file that was lossy WebP can get larger after “Overwrite file”. For a small one, uncheck “Lossless WebP” in Save as (later “Overwrite file” follows that choice) and control the quality with “Quality”; alternatively, save as JPEG and control the size with “Size limit”.

### Converting a PDF produces only one page

Batch convert and the command line convert only the first page of a document by default. For other pages or all pages: add `--page` on the command line (`3`, `2-5`, `4-`, `all`, `1,3,5-8`); the batch convert panel in the window has a “Pages” box that takes the same notation.

### Where do deleted files go?

`Delete` puts the file in the Recycle Bin (the Trash on macOS and Linux); it is not deleted outright, so restore it from there. When an existing file is overwritten, the old file also goes to the Recycle Bin first, leaving you a way back. When Overwrite file (`Ctrl+Alt+S`) meets a location with no Recycle Bin, it does not overwrite quietly: on Windows, for a USB stick or a network drive, the system asks whether to delete the old file permanently, and choosing “No” means it does not save; on Linux, for a read-only external disk or a network share, it simply does not save and the info bar explains, and the original file is left as it was.

### In a terminal, `pikna convert` returns at once and I cannot get an exit code (Windows)

The release `pikna.exe` is a graphical program, and cmd and PowerShell do not wait for it to finish. The `pikna.com` shipped alongside is a console program; it has to be in the same folder as `pikna.exe`, and it is what you reach by typing `pikna` in a terminal. If you only have `pikna.exe` (when you build from source, it has to be built separately), see the [usage reference: the command line](usage.md#8-command-line) and [Known limitations: terminals and scripts](limitations.md#terminals-and-scripts-windows).

## Text recognition

### “Recognize text” does not work, or cannot read Chinese

Pikna ships no recognition models of its own; it uses the engine in the system. When an engine or a language is missing, the panel says so.

- **Windows**: for each language you want recognized, the “Optical character recognition” feature of that language has to be installed. Go to “Settings → Time & language → Language & region”, add the language, and make sure “Optical character recognition” is checked on the “Install language features” page.
- **macOS**: uses the system’s own Vision framework; nothing to install.
- **Linux**: install tesseract and the data for the languages you need; on Debian and Ubuntu that is `sudo apt install tesseract-ocr tesseract-ocr-chi-sim`.

Once it is installed, run `pikna ocr --list-languages` to see which languages can be recognized now. For detailed steps, see the [installation guide: what text recognition needs](install.md#what-text-recognition-ocr-needs).

### Characters are wrong, or missing

The result will not be perfect. Clear pictures with strong contrast and text that is not too small are recognized accurately; busy backgrounds, tiny text, handwriting and decorative fonts come out poorly. Trying another language or engine in the recognition panel often helps. Please glance over the result before you copy it.

## Installing and starting

### Windows says “Windows protected your PC”

The program is not code-signed yet, so Windows SmartScreen may warn about it the first time you run it. Click “More info”, then “Run anyway”. Please do this only for a program whose origin you are sure about, such as one you downloaded from this repository yourself, or built yourself.

### macOS says the developer cannot be verified

Pikna’s bundle has no Apple developer certificate and has not been notarized, so the system blocks it. Go to “System Settings → Privacy & Security”, scroll to the “Security” section, click “Open Anyway”, and enter your login password. The button is only there for about an hour after the app has just been blocked, and you only need to do this once. For the full steps, see the [installation guide: opening it the first time on macOS](install.md#opening-it-the-first-time-on-macos). Nobody has tried this on a real Mac so far; whether you got through or not, please tell us.

### On Linux it stops at startup with ``version `GLIBC_2.28' not found``

The Linux builds are made for glibc 2.28, so the system’s glibc has to be 2.28 or newer: Debian 10, Ubuntu 18.10, RHEL 8 and everything newer are fine; older systems such as Ubuntu 18.04, Debian 9 and CentOS 7 are not (the version named in the message may be 2.28 or a lower one). `ldd --version` shows the glibc version of your system. On an older system, please [build it yourself](install.md#build-it-yourself).

### After setting it as the default viewer, double-clicking a picture still opens another program

- **Windows 10 and 11** both refuse to let a program make itself the default. What Pikna can do is register itself as a “possible default app” and take you to the system settings for one click, and on Windows 11 you have to set the default separately for each file type. Newer versions of Windows 11 ignore the way “Set as default (experimental)” writes the setting, in which case use the manual approach. For the steps, see the [installation guide: set it as the default image viewer](install.md#set-it-as-the-default-image-viewer).
- To switch back to the previous default app, run `pikna set-default --undo`; to undo all the registration, run `pikna unregister`.
- On **macOS**, default apps are managed by the Finder and Pikna cannot choose for you: select a picture in the Finder, press `⌘I`, change “Open with” to Pikna, and click “Change All…”.

## Settings and configuration files

### Where the configuration files are

| System | The folder holding the configuration file `config.toml` and the state file `state.toml` |
| --- | --- |
| Windows | `%APPDATA%\pikna\` |
| macOS | `~/Library/Application Support/pikna/` |
| Linux | `$XDG_CONFIG_HOME/pikna/`, or `~/.config/pikna/` when that variable is not set |

Put a `pikna.toml` next to the executable and it is used as the configuration file instead (portable mode), with the state kept in `pikna-state.toml` next to it. The environment variable `PIKNA_CONFIG_DIR` can name a folder, and it takes precedence over all of the above. `pikna config path` tells you directly which one is in use.

### Restore settings to the defaults

- One setting: every item in the settings window has “Restore default”; on the command line it is `pikna config unset <name>`; or delete that line in the configuration file.
- All of them: rename the configuration folder (for example to `pikna.bak`), and Pikna starts next time as if freshly installed; to get it back, rename it back. In portable mode, what you rename are `pikna.toml` and `pikna-state.toml` next to the executable.

### There is a mistake in the configuration file

Lines that cannot be understood are skipped and the rest take effect as usual, so one wrong line does not invalidate the whole file. `pikna config`, `pikna keys` and the settings window all point out which line and what the problem is.

### I want it to open only one window

Set `single_instance` to `true`. When you start Pikna again, the file is handed to the window that is already open; it takes effect from the next start.

## How to write a useful problem report

Please open one in [Issues](https://github.com/wenmin92/pikna/issues/new/choose). Problems and suggestions are both welcome. The following information helps us work out what happened more quickly:

1. **The version and the system**: the output of `pikna --version` (it says which commit this version was built from), and the operating system and its version.
2. **What you did, what you saw, and what you expected**: step by step, without leaving out the steps you think are obvious.
3. **A file that reproduces it**: if a picture will not open or is shown wrongly and you can share it, please attach it; for a private picture, please substitute one of the same format that shows the same behavior.
4. **The text of the message or error**: copy the message in the window as it is, or take a screenshot.
5. **The configuration**: if you suspect a setting, attach the output of `pikna config list`, and read through it before pasting, as it may contain your user name and folder names.

The graphical interface on macOS and Linux has so far not been used end to end by anyone on a real desktop, so a problem you meet on these two systems is very likely one we have not found. Please do tell us.

<!-- translated-from: bba8799a56ba -->
