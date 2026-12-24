English | [简体中文](CONTRIBUTING.zh-CN.md) <!-- i18n: keep --> <!-- github-only -->

# Contributing

Thank you for wanting to help make Pikna better. You do not have to write code: saying where it feels awkward, trying it on your own computer, or fixing something the documentation gets wrong are all real contributions.

## What help is needed most

- **Use it on your own computer**: on macOS, CI only compiles it, checks it and runs the tests, and nobody has actually used its window; Linux desktops (X11 and Wayland) have not had enough real use either, and Windows 11 has not been verified on a real machine. Where it stalls or feels awkward, please tell us.
- **Provide samples**: real files in all kinds of formats (with clear copyright; files that may be published are better) are the best material for verifying decoders.
- **Improve the documentation**: where the usage reference or the installation steps are unclear or wrong, just fix them.
- **Fix bugs, add features**: look at [Issues](https://github.com/wenmin92/pikna/issues) and pick up one you like.

## Before you start

- Small changes (typos, documentation, obvious bugs) can go straight into a pull request.
- For bigger changes (a new feature, a new format, a change to the interface or the keys), please talk it over in [Discussions](https://github.com/wenmin92/pikna/discussions) or an issue first, so that you do not finish the work only to find that the direction does not fit.
- Pikna wants to stay “small and focused”: gallery and album management, AI retouching and a built-in player are out of scope (for the reasons, see [Known limitations](docs/en/limitations.md#what-pikna-will-not-do)). Size is a constraint too; see [Size](#size) below.

## Development environment

You only need Rust 1.92 or newer.

| System | Notes |
| --- | --- |
| Windows | CI and the size gate use the GNU toolchain: `rustup toolchain install stable-x86_64-pc-windows-gnu`, then install MinGW-w64’s `gcc` and `windres` (`mingw-w64-x86_64-gcc` in MSYS2). On x86_64 you also need `nasm` (`mingw-w64-x86_64-nasm` in MSYS2): rav1e’s assembly for AVIF output is built with it. The MSVC toolchain has not been verified. |
| Linux | No development packages are needed; the windowing-system and keyboard libraries are loaded at run time. On x86_64, building needs `nasm` (rav1e’s assembly for AVIF output; aarch64 uses the gas assembler that comes with gcc). To run it on your machine you need `libxkbcommon` (plus `libxkbcommon-x11` on X11 desktops) and a font that covers Chinese. |
| macOS | Only Rust. |

## Code layout

```text
crates/pikna          the main program: window and interaction, decoding, editing, saving, command line, settings
crates/pikna-raster   pixel hot loops: scaling, drawing, filters, quantizing; no dependency on the windowing system
crates/pikna-com      the Windows console entry pikna.com: waits in the terminal for pikna.exe to finish
vendor/               patched third-party libraries (jpeg-encoder, jxl-oxide, rar-codec, exr, hayro-jpeg2000, basisu), each with its license
tools/                size gate, smoke tests, third-party license check and notice generation, icon generation, site generation (tools/site), language-pack migration and glossary (tools/i18n), screenshot script (tools/shots, runs on Windows only)
docs/                 documentation (quick start, usage reference, how-to, troubleshooting, privacy, size, quality, known limitations, roadmap; Chinese in docs/, English in docs/en/)
```

## Build and test

```text
cargo build --release                          the result is in target/release/
cargo test --locked --workspace                all the tests (slow: about ten minutes on Windows)
cargo test -p pikna --bins -- name_fragment    only the tests whose names match
```

Before you commit, please run the items that CI runs, locally:

```text
cargo fmt --all -- --check
python tools/i18n/migrate.py selftest
python tools/i18n/migrate.py check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings
cargo test --locked --workspace
```

- Clippy has to pass both with the default features and with `--no-default-features`; the latter exists to catch “does not compile once some format is turned off”.
- Text shown to users (interface, messages, command-line output) comes in two languages: write the original in Chinese and wrap it in `tr("…")` (`tr_fmt!` when it has arguments, `trn!` when it changes with a count, and in a `const` table write `n_("…")` and call `.tr()` where it is used), and put the English in `crates/pikna/i18n/en.tsv` (one line: the original, a tab, the translation; American spelling). `migrate.py check` verifies this: entries that are not wrapped, have no English, or are used by nobody make it fail. It also checks the wording against the glossary `tools/i18n/glossary.tsv`, where one concept may be said only one way (for example Expand canvas, Fullscreen, default app). Text that is deliberately left untranslated gets `// i18n: keep` at the end of the same line. If you do not write Chinese, give the English text in your pull request and a maintainer will add the Chinese original.
- When you change commands, keys, settings or the command-line help: the usage reference has four generated sections (the command table, the command-line help, the settings table and the default-app group table), and tests check both the Chinese and the English file. If they are out of date, regenerate them with `PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- docs_tests` (in PowerShell, first `$env:PIKNA_UPDATE_DOCS = 1`), then look at the diff.
- When you change the interface: please attach a screenshot to the pull request.
- When you change the documentation: the site is generated from the documents in `docs/`, with no second copy. After `pip install markdown-it-py`, run `python tools/site/build.py --selftest` and `python tools/site/build.py`; the latter checks the links, anchors and images inside the site and exits with an error if any is broken. The generated site is in `target/site/`; to look at it on your machine, run `python -m http.server 8000 --directory target/site` and open `http://127.0.0.1:8000/`. Chinese and English pages come in pairs: when you change a page in `docs/`, change the matching page in `docs/en/` too; in the repository root, `README.zh-CN.md` with `README.md` and `CONTRIBUTING.zh-CN.md` with `CONTRIBUTING.md` are pairs as well (the number of headings, tables, code blocks, images and list items has to match; a missing English page or a structure that does not match makes the site build fail). The `<!-- translated-from: … -->` at the end of an English page records which version of the Chinese it was translated from; when the Chinese changes and the English has not caught up, the build warns, and once you have updated the English, run `python tools/site/build.py --stamp` to restamp it. English uses American spelling, and the wording follows the glossary `tools/i18n/glossary.tsv`; English pages may not contain Chinese characters (a link to a Chinese page counts too; a line that is meant to keep them, such as the language switch link, ends with `<!-- i18n: keep -->`). `python tools/i18n/migrate.py check` checks both.

## Code style

- **Format and static checks**: `cargo fmt` (`rustfmt.toml` holds only `newline_style = "Unix"`), and clippy warnings are treated as errors. The minimum supported Rust is 1.92, so do not use let-chains; write nested `if let`.
- **Comments are in Chinese**: a comment says “why” rather than repeating what the code does; an error message shown to users has to give the reason, and the way out where there is one (for how to wrap the text and where the English goes, see “Build and test” above). If you do not write Chinese, that is fine: write the comments in English and say so in the pull request, and a maintainer will translate them during review.
- **Avoid `unsafe` where you can**: the little that exists is where we deal with the operating system (Win32 and COM, macOS’s ImageIO, dynamically loaded libraries, memory-mapped files), wrapped in a safe interface with a note on why it is safe; decoding, editing and the interface logic are written in safe code.
- **Files come from other people, so treat them as untrusted data**: check lengths and sizes first, then allocate memory (estimate it with the `memory` module); never let a damaged file cause a panic or an endless loop, or run the machine out of memory. A new decoder has to be hooked into fuzzing (`codec/fuzz_tests.rs`; for usage, see the start of `crates/pikna/src/fuzz.rs`).
- **Tests go with the code**: unit tests live in `tests.rs` next to the module; sample files go in `crates/pikna/tests/fixtures/`, and each one needs a license note (`LICENSE-*.txt`); what cannot go into the repository is made by the test code itself.
- **Do not add dependencies you do not need**: every dependency goes into the finished program. If the standard library or a few dozen lines of code can do the job, do not bring in a new library; if you must, use `default-features = false` and enable only the features you need. The license of every third-party library linked into the finished program has to be on the allowlist (`python tools/gen-notices.py` checks it).
- **`vendor/` holds modified third-party code**: write down the changes in each one’s `README.md` or at the start of the source, and keep the original license.

## Size

The finished program is a single executable, and size is a soft target: features come first, but every increase should be a conscious decision.

- CI has a size gate: Windows 12 MiB, Linux 14 MiB, macOS 9 MiB, and going over fails the build. The budgets are in [`tools/size-gate.ps1`](tools/size-gate.ps1).
- Each heavyweight decoder is an optional Cargo feature, and [`tools/size-matrix.ps1`](tools/size-matrix.ps1) can measure how much each format costs.
- When the budget has to go up, change the number in the same commit, and say in the commit message what the measured cost was and what it buys.

For details, see [Size](docs/en/size.md).

## Adding an image format

Follow the commits of the formats added most recently (such as Mac PICT or Basis Universal). It usually means touching these places:

1. `crates/pikna/Cargo.toml`: add an optional feature (or fold it into an existing feature if that has room), and put it in `default`; add a row to `tools/size-matrix.ps1` to measure the size cost.
2. `crates/pikna/src/codec/`: write the decoder and its tests, make `sniff` in `codec/kind.rs` recognize it from the file header (the extension is only a hint), and then hook it into the decode dispatch in `codec/mod.rs`.
3. `crates/pikna/src/platform/assoc.rs`: register the extension and MIME type in `FAMILIES`. An extension that clashes with files of other software, or a format that has its own dedicated software, goes into `OPEN_WITH_ONLY`, so that it shows only in “Open With” and does not grab the default app. The macOS app bundle’s `crates/pikna/resources/macos/Info.plist` (type names in English) and `zh-Hans.lproj/InfoPlist.strings` (the matching Chinese names) are generated from this table: after changing the table (including a category’s `label`, whose English translation has to go into `crates/pikna/i18n/en.tsv` first), run `PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle` to regenerate them and commit them together (in PowerShell, first `$env:PIKNA_UPDATE_DOCS = "1"`); when they disagree, the test fails.
4. Put the samples and their license notes in `crates/pikna/tests/fixtures/`; mark binary samples as binary in `.gitattributes`.
5. Documentation (both the Chinese and the English file): the format table in section 12 of the [usage reference](docs/en/usage.md#12-supported-formats), trade-offs in [Known limitations](docs/en/limitations.md), and the size cost in [Size](docs/en/size.md).
6. The smoke scripts `tools/smoke-windows.ps1` and `tools/smoke-linux.sh`: add a block to each, written like the neighboring formats, which opens the sample with the packaged executable, compares it with a reference image, and then tries a truncated file to see that it is rejected with a reason.

## Commits and pull requests

- **Commit messages** use the conventional style: `feat:`, `fix:`, `perf:`, `docs:`, `test:`, `refactor:`, `chore:`, optionally with a scope, such as `feat(assoc): …`. The description is best written in Chinese, and English is fine too; one commit does one thing, and the body says clearly “why it was changed this way”.
- **Pull requests** should be small and focused, and the description says the motivation and how it was verified; attach a screenshot if you changed the interface, and the source and license of the samples if you added a format; ask for a review once CI is all green.
- Ask in the pull request whenever you have a question; nobody gets a hard time for “submitting for the first time”.

## Version numbers and the changelog

- **Version numbers** are `MAJOR.MINOR.PATCH`, set in one place: `workspace.package` in the root `Cargo.toml`. While the major version is still 0, a minor version (0.1 → 0.2) may contain incompatible changes: command-line options, configuration keys, key bindings, anything in the state file. A patch version (0.1.0 → 0.1.1) only fixes bugs and does not change how anything is used. A pre-release is written like `0.1.0-rc.1`, and a release is a git tag on `main` made of `v` plus the version, for example `v0.1.0`.
- **Configuration and state files**: from 0.1.0 on, renaming or removing a key in `config.toml` or `state.toml` needs a migration (the old key can still be read) and a line in the changelog, so that an upgrade never leaves someone with settings that silently stopped working.
- **The changelog** is `CHANGELOG.md`: one section per version, grouped as Added, Changed, Fixed and Known issues, and written for the people who use Pikna rather than copied from commit messages (those are long and in Chinese). It is tidied up before each release, and the notes of a release are taken from that version’s section. A change that users will notice (a new option, a changed key, a bug they could have run into) is worth a line there; a refactoring is not.
- **The commit that changes the version** changes it in `Cargo.toml` (and `Cargo.lock`), and is the one that gets tagged. For a stable release it also replaces the “unreleased” mark on the top section of `CHANGELOG.md` with the new version and its date; a pre-release leaves that mark alone, because its notes come from the section of the base version (such as `0.1.0`), which has not been released yet.
- **Making a release**: push the commit that changes the version to `main` and wait until its CI run is green, then tag it (`git tag v0.1.0`, `git push origin v0.1.0`). The `Release` workflow (`.github/workflows/release.yml`) does the rest on GitHub-hosted runners: it checks that the tag matches the version in `Cargo.toml`, that the commit is on `main` and has passed CI, and that `CHANGELOG.md` has the section; it builds the packages for Windows, Linux (x86_64 and ARM64) and macOS with the same gates as CI; and it publishes them as a GitHub Release, with a `SHA256SUMS` file and the notes from the changelog (a pre-release for versions like `0.1.0-rc.1`). “Run workflow” on the Actions page is a dry run: it builds and checks everything but publishes nothing.

## Reporting problems

- Issues, pull requests and Discussions can be written in Chinese or English.
- For bugs and feature suggestions, please use the templates in [Issues](https://github.com/wenmin92/pikna/issues/new/choose). For a file that will not open, please attach (or say where to find) a sample that reproduces it.
- Questions, discussion and ideas go to [Discussions](https://github.com/wenmin92/pikna/discussions).
- For security problems (for example making the program crash or run out of memory with a specially crafted file): **do not** open a public issue; report it privately following the [security policy](SECURITY.md).

## Code of conduct

In issues, pull requests and Discussions, please follow the [code of conduct](CODE_OF_CONDUCT.md) (Contributor Covenant 2.1, in English). If you meet behavior that is not appropriate, tell the maintainers the way it describes.

## License

By submitting a contribution you agree that your code is released under [MPL-2.0](LICENSE). Keep the original license and the attribution for other people’s code.

<!-- translated-from: ece4aa2a5737 -->
