# 微令 · WeLink Agent Rules

## 每次改完代码后必须做的事

1. **`cargo check`** — 改任何 `.rs` 文件后立刻运行，不通过不提交
2. **改了跨平台代码时加运行跨平台 check：**
   ```bash
   cargo check --target x86_64-unknown-linux-gnu
   cargo check --target x86_64-pc-windows-msvc
   ```
3. **改了 `Cargo.toml` 版本号时：** `cargo update --workspace`

## 禁止行为

- 不能在 `cargo check` 失败的情况下 commit
- 不能只在 macOS 本地 check 就认为跨平台没问题
- 不能改完 `Cargo.toml` 不更新 `Cargo.lock` 就打 tag

## 常见陷阱

| 陷阱 | 正确做法 |
|------|----------|
| `libc::__error()` 在 `#[cfg(unix)]` 里 | 用 `std::io::Error::last_os_error()` |
| 把通用 dep 放到 `[target.cfg(windows).dependencies]` 后面 | TOML section 是贪婪的，通用 dep 必须在 target section 之前 |
| 改版本号忘更新 Cargo.lock | `cargo update --workspace` |
| Windows 代码用 trait method 忘 import trait | `use std::os::windows::process::CommandExt` 等 |
| `#[cfg(windows)]` 里引用了未定义的函数 | 跨平台 check 会发现 |

## 分支与版本管理

- 所有操作系统共享一套源码和统一版本号。
- `main` 为唯一长期稳定主线；日常开发在临时功能分支上进行，通过审阅后合入 `main`。
- `legacy/v0.1` 保留为旧架构（`v0.1.0` / `v0.1.1`）归档，不强制推送、不重写历史。
- 版本线：`v0.1.0` → `v0.1.1`（旧架构）→ `v0.2.0-dev.1`（品牌迁移开发版）→ `v0.2.0`（新架构初始正式版）→ `v0.2.1`+（功能增强）。
- remote 名称：`origin` → `git@github.com:lichen-zeng/welink.git`（SSH）
- 不要使用已 DMCA 的 `jackwener/wx-cli`
- 仓库已公开：正式版通过 GitHub Release 发布；未经明确授权，不发布 npm 包（Skill 通过 `npx skills add lichen-zeng/welink` 直接从 GitHub 安装）
- 打 tag 用 `git tag vX.Y.Z && git push origin vX.Y.Z`（须先完成确认与检查）
