<!-- 中文也欢迎 / Chinese is welcome too. -->

## What changed, and why

<!-- One or two sentences on the motivation. Link the issue as `Closes #123`. -->

## How you verified it

<!-- Which tests you ran, what you tried by hand. For a UI change, attach a screenshot; for a new format, give the source and license of the sample. -->

## Checklist before submitting

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --locked --workspace --all-targets -- -D warnings`
- [ ] `cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings`
- [ ] `cargo test --locked --workspace`
- [ ] `python tools/i18n/migrate.py selftest` and `python tools/i18n/migrate.py check` (every on-screen text has a Chinese original wrapped in `tr()` and an English line in `crates/pikna/i18n/en.tsv`; the same check keeps the wording consistent with `tools/i18n/glossary.tsv`)
- [ ] Changed commands, keys, settings or the command-line help: regenerated the matching sections of the usage guide (see [Contributing](../CONTRIBUTING.md))
- [ ] Changed a page under `docs/` (its twin is under `docs/en/`), or the root `README.md` / `CONTRIBUTING.md` (twins: `README.zh-CN.md`, `CONTRIBUTING.zh-CN.md`): changed the twin too (or said below why not), then ran `python tools/site/build.py` (and `--stamp` once the translation is up to date)
- [ ] Changed anything that affects binary size: stated the measured change (`tools/size-matrix.ps1`); if the budget has to go up, said what it buys
- [ ] New dependency: its license is on the allow-list (`python tools/gen-notices.py`) and only the features you need are enabled
