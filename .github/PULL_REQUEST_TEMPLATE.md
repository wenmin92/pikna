## 改了什么、为什么

<!-- 一两句话讲清楚动机；对应的 Issue 写成 `Closes #123`。 -->

## 怎么验证的

<!-- 跑了哪些测试、手动试了什么。改了界面请附截图；加了格式请写样本的来源与许可。 -->

## 提交前自查

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --locked --workspace --all-targets -- -D warnings`
- [ ] `cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings`
- [ ] `cargo test --locked --workspace`
- [ ] 改了命令、按键、设置或命令行帮助：已重新生成使用说明里的对应段落（见[参与贡献](../CONTRIBUTING.md)）
- [ ] 改了体积相关的东西：写明了量到的体积变化（`tools/size-matrix.ps1`），需要抬预算的话写明换来了什么
- [ ] 新的依赖：许可证在白名单里（`python tools/gen-notices.py`），并且只开了用得上的特性
