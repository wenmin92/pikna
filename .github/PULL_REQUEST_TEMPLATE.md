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
- [ ] Changed commands, keys, settings or the command-line help: regenerated the matching sections of the usage guide (see [Contributing](../CONTRIBUTING.md))
- [ ] Changed anything that affects binary size: stated the measured change (`tools/size-matrix.ps1`); if the budget has to go up, said what it buys
- [ ] New dependency: its license is on the allow-list (`python tools/gen-notices.py`) and only the features you need are enabled
