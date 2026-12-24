# Roadmap

This page answers three questions: what Pikna is meant to become, in what order to get there, and how far it has to go to count as 0.1.0.

- The concrete to-dos live in GitHub [milestones](https://github.com/wenmin92/pikna/milestones) and [issues](https://github.com/wenmin92/pikna/issues). This page only records direction, order and trade-offs, and does not list tasks again, so that the two places do not each keep a copy and slowly drift apart.
- Things that need the maintainer’s decision carry the [`needs-decision`](https://github.com/wenmin92/pikna/issues?q=label%3Aneeds-decision) label.
- Status: draft, written on 2026-12-01; the progress of the English work and the language policy were updated on 2026-12-04, the progress of the v0.1.0-rc.1 pre-release on 2026-12-09, and the language policy for newly written code comments on 2026-12-17 following the devcon decision. Come back and revise it at the end of each milestone.

- [Positioning](#positioning)
- [Where things stand](#where-things-stand)
- [Milestones](#milestones)
- [Open decisions](#open-decisions)
- [Principles](#principles)

## Positioning

Pikna is a small, fast image viewer and format converter that stays out of your way, and it is the same experience on Windows, Linux and macOS.

**Audience: a global public release** (decided 2026-12-01). That means the English interface and English documentation are not a nice extra but a gate for 0.1.0.

**How the English work is done** (decided 2026-12-01; the data behind the validation is in Issue #7, progress in #8 and #9): the Chinese original text is the key, and `tr("…")` fetches the text in the current language; the English lives in one language pack, compressed and embedded in the finished program, and when an entry is missing it falls back to Chinese. The interface language follows the system, and can also be set in Settings or with the environment variable `PIKNA_LANG`. String literals containing Chinese characters in the source (excluding tests and comments) came to about 3,000, or about 2,400 original texts once de-duplicated, with about 95% rewritten automatically by scripts and the rest by hand; all of it has now been migrated, and the language pack has 2,530 entries. CI’s `migrate.py check` examines the whole of `crates`: entries that are not wrapped in `tr()`, that have no English translation, or that are in the language pack but used by nobody all fail the build. Size (local Windows machine, same method as the size gate): the finished program went from 11.13 to 11.27 MiB, 140 KiB more, of which the English language pack is 54.3 KiB compressed (measured; now 2,530 entries, 55.6 KiB) and the rest is the code at the call sites that fetches the text; it is unpacked only the first time English is used, and the Chinese interface never touches it. The real margins that CI measured after the push (2026-12-04, commit `e0f2ac4`): Windows 0.67 MiB, Linux x86_64 0.37 MiB, macOS 0.18 MiB (the thinnest), so each additional language adds about 56 KiB again; whether to move the language pack out of the program is to be decided when a second interface language is actually going to be added.

What it will not do stays the same: gallery and album management, AI retouching, a built-in player; for the reasons see [Known limitations](limitations.md#what-pikna-will-not-do).

## Where things stand

- **Features**: viewing, browsing (thumbnail strip, gallery), editing, saving and batch conversion, text recognition, pinning, batch rename, and more than forty kinds of formats. Measured against Vieas’s feature list, everything is covered except the Susie plug-ins, which were left out on purpose.
- **Quality**: more than four thousand tests, fuzzing, and CI on four platforms (all running on our own machines), all green.
- **Experience**: on Windows it feels clean and consistent; nobody has used Pikna’s interface on a real macOS or Linux desktop; the Linux builds are made with zig for glibc 2.28, with a check in CI (Issue #14; both Linux jobs passed on 2026-12-07), instead of following the build machine; the x86_64 build has passed the smoke tests (window included) in minimal root file systems of Debian 10 and Rocky Linux 8 (both glibc 2.28), but nobody has used it on a real machine that old, and the ARM64 build has never run on glibc 2.28.
- **GitHub pages**: label descriptions, milestones and issue titles are written in both languages, English first and Chinese after a slash; issues, pull requests and discussions are welcome in English or Chinese. The call for native speakers to proofread the English is in the [discussions](https://github.com/wenmin92/pikna/discussions/53).
- **What is missing**: a stable release and installers (the 0.1.0-rc.1 pre-release is published), and a written release standard. English interface: the interface, the command line and the decoders’ messages all have English now, the language is chosen in Settings and also follows the system (Issue #9), and the English errors of third-party decoding libraries and of the system’s `io::Error` are also reported in the interface language. The English documentation (`docs/en/`) has eleven pages: the documentation home, quick start, installation, how to…, troubleshooting, privacy and security, quality and robustness, the usage reference, known limitations, size and this roadmap, and the screenshots in it show the English interface; the repository’s README and the contribution guide are in English too (the Chinese versions are `README.zh-CN.md` and `CONTRIBUTING.zh-CN.md`). The structure of the Chinese and English pages (headings, numbering, tables, lists, images) is checked item by item by `tools/site/build.py`, and the wording of the English is governed by the glossary `tools/i18n/glossary.tsv`; both run in CI. “The English interface shows no Chinese characters” has no single overall test; it is several layers of checks together: the static `migrate.py check` (every literal shown to people is wrapped in `tr()`, and every entry has an English text with no Chinese characters), plus the dynamic tests (`every_panel_reads_in_english_without_chinese_left_over` draws every panel in English and scans it for Chinese characters, and the messages of the command line, the decoders and the archives each have English tests too); on Windows the screenshot script in `tools/shots/` also swept the interface once in each language (26 screens) looking for leftovers, and the screenshots in the English documentation come from the same script. None of the English has been proofread by a native speaker; the translations have not been checked entry by entry in the graphical interface, and the English interface on macOS and Linux has not been verified.

## Milestones

The order is: first make it usable by strangers (0.1.0), then add expressiveness (0.2.0), then enter the software sources (0.3.0). There are no dates between versions; once the gate is met, it ships.

### 0.1.0: strangers can download it, use it, understand it and give feedback

The goal is not more features, but that when what already exists is put in the hands of users around the world, they do not get stuck at the first step. Five tracks:

1. **First-use experience**: the empty window and the first-launch screen must not cover each other; a friendlier welcome page; the Windows context menu consistent with the dark interface (decided: draw it ourselves, see Open decisions); Settings and the command palette showing fewer technical terms; whether the default keyboard and mouse actions are friendly to new users (see Open decisions).
2. **English interface and documentation**: the interface text, the command-line help and all the documentation (README included) have an English version, and a native speaker proofreads it once. For how it is done, see “How the English work is done” under [Positioning](#positioning).
3. **Release pipeline**: tag a version and the pipeline automatically produces packages for Windows, Linux (x86_64 and ARM64) and macOS, with checksums and the third-party license notices, published to a GitHub Release; there is a changelog. The Linux packages must start on mainstream, not-too-new distributions: the CI builds are already made with zig for glibc 2.28, with a check so that an upgrade of the build machine does not push it up again (Issue #14, done); the release pipeline does the same. The pipeline (`release.yml`, which runs entirely on GitHub-hosted runners) really ran with `v0.1.0-rc.1` on 2026-12-09: the tag-only checks in `plan`, the four platform builds and `publish` all succeeded, the Release was created as a pre-release, and the four packages and `SHA256SUMS` are there (Issue #13, closed). What remains unverified is only the first-run system prompt on real devices (SmartScreen on Windows, Gatekeeper on macOS) and the path of re-running the same tag.
4. **Security and governance before going public**: external pull requests must not run on the self-hosted runners; a security policy and a code of conduct; issue and pull request templates in English; a trademark check; a privacy statement (no network access, no telemetry).
5. **Real-device verification**: macOS, Linux (X11 and Wayland) and Windows 11 each go through a smoke checklist, with the results and known problems on record.

**The gate for releasing 0.1.0** (all of it must be met before release):

- When the interface is set to English, no Chinese characters appear on screen (the static checks and the per-panel English tests mentioned above are in place; before release it still has to be looked through screen by screen on real devices); the README, quick start and installation guide have English versions; `pikna --help` is in English.
- Tagging a version makes the pipeline produce the packages, checksums and Release for every platform; the packages contain the LICENSE and the third-party notices.
- The Linux packages start on Ubuntu 22.04, Ubuntu 24.04 and Debian 12 (the glibc that the build requires is no higher than the chosen floor, and the pipeline has a check for it).
- After going public, external pull requests cannot reach the self-hosted runners.
- The smoke checklists for all three systems have been completed, with no known problems of the “will not open, crashes, loses data” kind; the remaining known problems are written into [Known limitations](limitations.md).
- The first-launch screen (both the empty window and the one with an image) has nothing covering anything else, and the question of the menu style has been settled and implemented.
- The size of all four platforms is within budget, and the numbers in the documentation agree with CI.
- The trademark check is done.

### 0.2.0: can save more formats and express more

- Output formats: lossy WebP and AVIF have landed (evaluation and decision in #24/#30; JPEG XL was evaluated and dropped — jixel costs about +4.55 MiB, which conflicts with the positioning).
- Annotation: pen, arrows, text, mosaic, watermark; pinned images can be annotated too.
- A light theme, which follows the system.
- Gallery: rename, multi-select batch operations, undo delete; compare 2 to 4 images side by side; thumbnails cached on disk.
- Key presets: classic (carried over from Vieas) and modern, selectable on first launch.
- **Settle the size policy** (see the open decisions): this must happen before 0.2.0 starts.

### 0.3.0: into the software sources

- Package managers: winget, scoop, Homebrew, AUR, and Flatpak and AppImage as the situation allows.
- macOS signing and notarization, and Windows code signing (subject to the open decisions).
- Update check (off by default, triggered manually).
- Accessibility (screen readers, full keyboard reachability, contrast), and touch gestures (the first finger acting as the mouse is already in 0.1.0; pinching, two-finger panning and a long press for the menu are not done, see Issue #36).

### 1.0

No content is preset. The conditions are: all the package managers of 0.3.0 are on board, there are no known “data loss or crash” problems, and two versions in a row have had no breaking changes (configuration file, command line, shortcuts).

## Open decisions

These things must be decided by someone and will change what is written above; each one has a matching issue on GitHub.

1. **Size policy**. The hard target at the start was 4 MiB; the budget now is 9.5 to 14.5 MiB (see [Size](size.md)). The working policy is set (2026-12-23, #30): when it does not fit, raise the budget moderately rather than shaving bytes off features — the Windows leg has already risen from 12 to 12.5 MiB on these terms; the structural questions (tiered releases, external components) are left for the eve of 0.2.0, whose encoders make them unavoidable.
2. **The Windows context menu**. Decided (2026-12-07): draw it ourselves, as on Linux and macOS, so that the style matches the dark interface. The contents have already been grouped by purpose (the main menu is a dozen or so lines and fits in the default window, no longer a long list of more than thirty items). The price is the system menu’s accessibility support (screen readers cannot read the self-drawn menu; accessibility as a whole is planned for 0.3.0). The code for the system’s own menu is still there for now, and on Windows the environment variable `PIKNA_MENU=native` switches back to it. See Issue #3.
3. **Default keyboard and mouse actions**. They follow Vieas today (left-drag moves the window, right-drag pans, double-click quits), which feels natural to old users and strange to new ones. Should there be a “modern” preset to choose on first launch, and which one is the default?
4. **Language of code and documentation**. Decided (2026-12-04; partly revised on 2026-12-17): commit messages and `AGENTS.md` stay in Chinese; code comments were originally designated Chinese on 2026-12-04, but since 2026-12-17 newly written comments use English under the trial in devcon `decisions/0001`, while existing Chinese comments are neither rewritten nor machine-translated (translating the comments in 200,000 lines of code into English is not realistic, and translation easily loses the “why”); the repository’s README and the contribution guide are mainly in English, with Chinese versions alongside (`README.zh-CN.md`, `CONTRIBUTING.zh-CN.md`), and `docs/` has one copy in each language; issues, pull requests and discussions accept both Chinese and English. See Issue #12.
5. **Signing**. Decided (2026-12-07): 0.1.0 is neither signed nor notarized. Windows gets a portable zip only, built on a GitHub-hosted runner so that applying for SignPath’s free open-source signing later does not mean redoing the pipeline; macOS is Apple silicon only, without notarization; the installation guide and the Release notes explain how to get past SmartScreen and Gatekeeper (neither workaround has been tried on a real machine; see Issue #21). A Windows code-signing certificate and an Apple developer account (for notarization) both cost money; whether to get them before 0.3.0 is still open, see Issue #33. Without them, the first impression for users around the world is the SmartScreen and Gatekeeper blocks.
6. **When to go public**. Decided (2026-12-03): make the repository public first, without waiting for 0.1.0; publishing a release is a separate matter and still follows the gate above.
7. **Trademark**. The check of the name “Pikna” is done by the maintainer personally.

## Principles

- Small and focused: features that are out of scope stay out of scope.
- Size is a soft target, but every increase is a conscious decision (CI has a size gate).
- Files are treated as untrusted data: measure first, then use, and a bad file must not drag the program down.
- The same experience on all three systems; what one system cannot do is written into the known limitations and not quietly left out.
- Every feature states how far it has been verified; what nobody has used on a real device is said to be unverified.

<!-- translated-from: 0069cceee761 -->
