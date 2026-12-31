# Privacy and security

What you open with Pikna is often a private photo and often a file of unknown origin. This page explains two things: what Pikna touches that is yours, and how it treats untrusted files.

Every statement here can be checked in the source code. Where we cannot do something, we say so plainly.

- [The short version](#the-short-version)
- [Network](#network)
- [Which files it reads and writes](#which-files-it-reads-and-writes)
- [Which other programs it starts](#which-other-programs-it-starts)
- [The clipboard](#the-clipboard)
- [Untrusted files](#untrusted-files)
- [How to check for yourself](#how-to-check-for-yourself)
- [What we cannot guarantee](#what-we-cannot-guarantee)

## The short version

- **It does not go online on its own.** There is no code in the program that reaches the internet: no statistics, no accounts, no automatic updates, and no crash reports are uploaded. The single connection happens only after you click “Check for updates…”, and even then it is the system’s own curl that goes online, not Pikna (see below). When an internal error really happens, it only shows a dialog (on Windows) or prints a line in the terminal, telling you what happened.
- **It uploads nothing.** Your pictures, file names, paths and habits never leave your computer.
- **It does not touch your files unless you tell it to.** Saving, overwriting, renaming, deleting and batch converting happen only when you click them; before a file is overwritten or deleted, the old file goes to the Recycle Bin (the Trash on macOS and Linux) first.

## Network

Pikna has no code that reaches the internet: there is no HTTP client among its dependencies, no TLS library, and no automatic update mechanism.

The only exception is the update check you ask for. When you click “Check for updates…” in the menu or the command palette, Pikna asks the curl bundled with the system to send one GET request to GitHub for the latest release’s version tag, and compares it with its own: if you are already up to date it says so; if a newer version exists it tells you the tag, and pressing Enter opens the download page (then it is the browser that goes online); if the check fails it still offers the Releases page as a fallback. This happens only when you click—there is no automatic checking and nothing in the background; nothing is uploaded beyond that one request itself, though as with any connection, GitHub’s servers see where it came from and when. curl ships with Windows, macOS and desktop Linux; if a computer does not have it, the check simply reports that it cannot run. Note that curl does not honor the Windows system proxy settings (only environment variables), so people who can only reach the internet through a proxy may not be able to check—the fallback to the Releases page is always there.

The only network socket belongs to the “single instance” feature. It is off by default. When you turn on the setting `single_instance`, the Pikna that is already running listens on a random port on this machine’s loopback address (`127.0.0.1`) and writes the port and a random token into a small file in the configuration folder. When Pikna is started again, the newcomer reads that file, connects, says “open this file”, and exits. It listens on this machine only, so other computers cannot connect; the token keeps other programs on this machine from sending random requests (on Linux and macOS the small file can be read only by the current user). It deletes the small file when it quits.

Files you open cannot make Pikna go online either. Take SVG and PDF as examples: the external files and web addresses mentioned inside them are never read (so for an SVG that links to other picture files, those pictures are not shown), scripts are not run, and links are not followed.

## Which files it reads and writes

| What | When | Where |
| --- | --- | --- |
| The pictures, folders and archives you want to open | When you open them. When you open a picture, the other pictures in the same folder are also listed for paging, and a few neighboring ones are decoded ahead of time in the background | The place you specified, read only |
| The configuration file `config.toml` | Read at startup, and read again when you return to the window and it has changed | Windows `%APPDATA%\pikna\`, macOS `~/Library/Application Support/pikna/`, Linux `~/.config/pikna/` |
| The state file `state.toml` | Remembers the small choices made in the interface: whether the info bar is on, the paging order, the commands most recently used in the command palette, the options last used in the convert panel, and the “Recent” list on the welcome page | The same folder |
| The pictures you ask it to save | When you save as, overwrite, batch convert, export all frames or convert on the command line | The place you choose; when none is given, next to the original, never overwriting an existing file |
| Temporary files | When recognizing text, the picture is cut into a few tiles saved as temporary pictures for the recognition engine and deleted as soon as it is done; any left behind when a run was killed are cleaned up by the next recognition after 24 hours. When an external tool needs a picture from an archive, one is exported to a temporary file first | The system’s temporary folder |
| Registering as the default viewer | When you run `pikna register` or `pikna set-default`, or click the matching menu item | Only the current user’s settings are changed, with no administrator rights; `pikna unregister` can undo it |
| The single instance registration file | Exists only when `single_instance` is on, see the previous section | The configuration folder |

About “Recent”: the welcome page lists the **paths** of up to five files or folders you opened most recently, and nothing about their contents. If you do not want this record, turn off the setting `ui.recent_files`, and what was already recorded is cleared with it.

`config.toml` is your file: the program only reads it and never changes the comments and layout you wrote in it; the settings window and `pikna config set` are the exception, and they only change the few lines you ask them to. If you want Pikna to leave no trace at all in the system’s configuration folder, use portable mode: put a `pikna.toml` next to the executable, the state is kept in `pikna-state.toml` next to it, and you can copy the whole folder away.

## Which other programs it starts

What Pikna cannot do itself, it hands to programs the system already has. Every one of these happens only when you ask for it:

| What for | What is started | System |
| --- | --- | --- |
| Recognizing text in a picture | `osascript` (to call macOS’s own Vision), or `tesseract` if you installed it; Windows calls `Windows.Media.Ocr` directly in-process without starting a separate program | macOS, any system |
| Rendering SVG, PDF and metafiles, and pinning | Another instance of Pikna itself (a hidden argument, not a command for people to type) | Every system |
| Copying and pasting pictures and files on the clipboard | `wl-copy` and `wl-paste` (Wayland) or `xclip` (X11); on macOS `osascript` | Linux, macOS |
| Showing file dialogs | `zenity` or `kdialog` | Linux |
| Printing | `lp` | Linux, macOS |
| Setting the desktop wallpaper, showing in the file manager, showing properties | The desktop environment’s own commands; on macOS `osascript` and `open` | Linux, macOS |
| The external tools you configure | The command you wrote | Every system |
| Checking for updates | `curl` (bundled with the system) | Every system |
| Opening the download page and other links | The default browser | Every system |

An external tool is a command you wrote yourself. Pikna only starts it for you and hands it the path of the current picture; what it does is up to it.

## The clipboard

Pikna touches the clipboard only when you ask it to: when you paste (`Ctrl+V`), pin the picture from the clipboard (`Shift+F3`), copy the image, copy the file or copy the path. It does not watch the clipboard, does not read it without your knowledge, and certainly does not send what is in it anywhere else.

## Untrusted files

A picture file can be carefully crafted to make a viewer misbehave. Pikna treats the files it opens as untrusted data, and has these lines of defense:

- **Measure first, then ask for memory.** Before opening, editing or saving, it estimates from the size claimed in the file header how much memory will be needed and compares it with the memory available right now; a file whose header claims an absurdly large size is refused outright, and Pikna does not actually try to allocate it.
- **A bad file only affects itself.** Decoding libraries occasionally fail on bad data, and every decoding job has a safety net, so a bad picture is only “this one file cannot be opened”, and does not crash the window.
- **Formats that need “executing” are handled in another process.** SVG, PDF and metafiles can eat tens of GB of memory or compute for minutes when rendered, so they are rendered in another process that has limits on memory and time; when something goes wrong, only that process is gone.
- **Fuzzing.** Every decoder, archive reader, metadata parser, and the parsing of configuration files and of the command line has been tested over and over with mutated bad data, and is required only to return an error, never to crash, hang, or use a disproportionate amount of memory.

For what each line of defense does, what each can stop, and which problems fuzzing has dug up, see [Quality and robustness](quality.md).

## How to check for yourself

- **No network**: while it runs, look at Pikna’s process with the system’s network monitoring tools; you should see no outgoing connection (with single instance turned on, you will see a listener on the loopback address of this machine only). The source has no HTTP or TLS dependency, which you can check in `Cargo.toml` and `Cargo.lock`.
- **Third-party code**: every dependency linked into the build and its license is listed in the `THIRD-PARTY-NOTICES.txt` that ships with the build; continuous integration checks that the license of every dependency is on the allowlist.
- **Source**: the whole project is on [GitHub](https://github.com/wenmin92/pikna), under the MPL-2.0 license.

## What we cannot guarantee

- **It has not been through a third-party security audit.** What is written above is what we did, not a promise that there are no vulnerabilities. Decoders are a huge area of code. If you find a security problem, please report it privately as described in the [security policy](../../SECURITY.md), and do not open a public Issue.
- **An isolated process is not a security sandbox.** It limits memory and time, so that a rendering mishap does not drag down the main window; it is not restricted to reading only certain files.
- **Other programs you start are not ours to answer for.** Recognition engines, external tools, the system’s dialogs and the print service treat your data according to their own privacy policies.
- **The graphical interface on macOS and Linux has so far not been used end to end by anyone on a real desktop.** What is written above about files, the network and temporary files comes from the code and automated tests; some system-specific details have not been verified on a real device.

<!-- translated-from: 96cb7a9faf4f -->
