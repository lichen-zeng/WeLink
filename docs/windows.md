# Windows x64 开发交接

目标是在 Windows 原生 PowerShell 下实现与 Mac 相同的 CLI 和本地服务。开发分支为 `windows`，上游稳定分支为 `main`。目前仅路径模块纳入 Windows CI。完整 CLI、自动更新和真实微信兼容性等待验证。

## 首次配置

先用 `Get-Command git, gh, rustup, cargo, rustc` 检查已有工具，只安装缺项。使用 Windows 原生 Codex 和本地磁盘上的项目目录。安装 [Microsoft C++ Build Tools](https://learn.microsoft.com/en-us/windows/dev-environment/rust/setup)，选择“使用 C++ 的桌面开发”、MSVC x64 和 Windows SDK。语音相关依赖若报错，按构建日志检查 CMake、LLVM 或原生库。

```powershell
winget install --id Git.Git -e
winget install --id GitHub.cli -e
winget install --id Rustlang.Rustup -e
```

重新打开终端，运行 `gh auth status`。未登录时使用 `gh auth login --hostname github.com --git-protocol https --web`，由用户在浏览器授权，然后运行 `gh auth setup-git`。不索取或输出令牌。私有仓库需要读取权限，推送需要写权限。已有其他账号时先确认当前账号和 Git 凭据，避免替换其他项目的登录设置。

```powershell
gh repo view lichen-zeng/welink --json nameWithOwner,viewerPermission,defaultBranchRef
git ls-remote --heads https://github.com/lichen-zeng/welink.git main macos windows
```

确认两项均可访问。在未克隆过项目时执行以下步骤。已有工作区直接检查远程地址、分支和未提交改动。

```powershell
New-Item -ItemType Directory -Force "$HOME\Projects" | Out-Null
Set-Location "$HOME\Projects"
git clone --branch windows https://github.com/lichen-zeng/welink.git
Set-Location welink
git status -sb
rustup toolchain install 1.97.1-x86_64-pc-windows-msvc --profile minimal --component rustfmt,clippy
rustup override set 1.97.1-x86_64-pc-windows-msvc
rustc -vV
cargo metadata --locked --no-deps --format-version 1 | Out-Null
cargo clippy --locked -p wx-paths --all-targets -- -D warnings
cargo test --locked -p wx-paths
```

在桌面应用中打开该目录，确认终端也能读取仓库。若 gh 成功但 git 失败，检查 HTTPS 凭据助手。若系统终端成功但 Codex 失败，检查应用是否已重新启动、当前执行用户、网络审批和沙箱权限。

## 移植顺序

1. 先运行 `cargo check --locked -p welink --all-targets`，记录首批构建错误。保持默认功能，不能用关闭音频后的结果代替默认构建。
2. 审核 `crates/welink/src/cmd` 下的系统依赖。重点检查 serve/mod.rs 的 Unix 信号、server/runtime.rs 的进程识别与退出、server/manager.rs 的启动流程，以及 update.rs 的文件权限、包选择和可执行文件替换。保留 Mac 路径，Windows 暂不可用的能力应明确报错。
3. 核对 wx-paths 的配置和缓存位置、中文及空格目录、临时文件锁、wx-monitor 的事件与轮询、媒体依赖。用临时目录和合成数据验证输出与 Mac 一致。
4. 通过 `cargo fmt --all --check`、`cargo clippy --locked -- -D warnings`、`cargo test --locked --workspace` 和 `cargo build --locked -p welink --release --target x86_64-pc-windows-msvc`。运行生成的 welink.exe 的 --version 与 --help。把 Windows 全量测试纳入 CI。
5. 另行完成用户许可范围内的真机验收，记录 Windows 和微信版本、试验范围、失败项与回滚方式。依次验证会话、联系人、消息分页、搜索、导出、订阅、服务重启和更新回滚。不要上传原始输出。

手动触发 Release 工作流时选 windows 分支。预览任务需要全工作区测试成功，产物仅用于内部检查。正式发布条件见[开发流程](development.md)。
