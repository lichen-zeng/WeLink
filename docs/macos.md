# macOS 开发与回归

在 Apple Silicon 上使用 `macos` 分支。开发环境需要 Xcode Command Line Tools 和 Rust 1.97.1，CI 使用 macos-latest。以下命令只构建和检查项目，不安装到用户 PATH。

```sh
git status -sb
rustc -V
cargo fmt --all --check
cargo clippy --locked -- -D warnings
cargo test --locked --workspace
cargo build --locked -p welink --release --target aarch64-apple-darwin
target/aarch64-apple-darwin/release/welink --version
```

部分集成测试需要本机回环端口。如果测试报 bind mock server 权限错误，先核对测试环境。不要把忽略的测试计入通过数。

保留 `wx-paths/src/platform/macos.rs` 定义的配置、状态、日志及缓存路径。升级回归需要验证安装包文件名、版本与摘要、用户自定义 Skill、托管服务恢复和失败回滚。用临时安装目录和模拟服务完成测试，避免对日常安装运行更新。

发布前在目标机器单独核对查询、搜索、上下文、增量订阅、导出和隐私过滤。仅记录版本、通过情况和脱敏错误。
