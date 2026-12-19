# 开发与发布

## 两台电脑如何协作

`main` 是共同的稳定基线。Mac 在 `macos` 上开发，Windows 在 `windows` 上开发。两端使用同一份 Cargo.lock 和工作区版本。首次克隆可指定 `--branch macos` 或 `--branch windows`。本地编译产物保存在已忽略的 target 目录。

工作区干净时，从自己的平台分支执行以下命令。先快进同步远程平台分支，再合入稳定分支已接受的变更。遇到分叉先审查双方提交，避免覆盖同事或另一台电脑的工作。

```sh
git status -sb
git fetch origin
git pull --ff-only
git merge origin/main
```

完成一项可验证的改动后，检查 `git diff --check`，按文件提交，再用 `git push origin HEAD` 同步当前开发分支。通过 PR 从平台分支合入 main，注明兼容性、测试和未覆盖的环境。长期分支优先用保留提交历史的合并方式。共享修复通过 main 进入另一端，避免分别重写。涉及两个平台时先合入独立、向后兼容的通用部分。

## 代码边界

| 位置 | 维护原则 |
| --- | --- |
| crates/welink | 共享 CLI、JSON、REST、SSE 和参数校验，系统进程与更新操作按目标实现 |
| wx-db、wx-context | 共用查询、分页、上下文和缓存逻辑，平台数据差异用测试样本描述 |
| wx-paths | AppPaths 提供统一接口，platform 下分别实现系统目录，应用目录与微信数据目录分开处理 |
| wx-monitor、wx-media | 共用事件和媒体接口，分别验证文件通知、锁、原生依赖和外部工具 |
| wx-decrypt、wx-keychain | 保留既有实现和访问边界 |
| SKILL.md | 根目录仅一份，保持发行包与 CLI 内置内容一致 |

## 检查与版本

Rust 1.97.1。三条长期分支上的推送及面向它们的 PR 都执行 Mac 全量检查和 Windows 路径模块检查。具体命令见 [macOS](macos.md) 和 [Windows](windows.md)。Windows 工作区可编译后将其 CI 扩展为完整测试，保留 Mac 检查。

当前版本来自根 Cargo.toml 的 workspace.package.version。不要为分支派生独立版本。现有 v0.1.x 稳定标签保留 Mac 维护发布；手动运行 Release 工作流只验证 Windows 预览包，不创建 GitHub Release。未完成移植时预览构建可能失败。

目标为 v0.2.0 首次双平台发布。**当前工作流不会自动发布 v0.2.0**。开放新版标签前应完成以下工作。

1. 两端通过完整 CI 以及各自的真机验收。核对根版本、Cargo.lock、两份 CHANGELOG 和 Skill 中的平台说明。
2. 在同一提交构建两个包，验证版本、内容和摘要，分别命名为 `welink-v0.2.0-macos-arm64.tar.gz` 和 `welink-v0.2.0-windows-x64.zip`。每包根目录含程序和 SKILL.md。
3. 让一个发布任务等待两个构建均成功，生成 SHA256SUMS，上传到同一 Release。预发布标记为 prerelease，保留最新稳定版给旧客户端。验证 Mac 原名下载、Windows 更新回滚和任一平台缺包时停止发布。
