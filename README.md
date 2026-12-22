<div align="center">

# 微令 · WeLink

**把微信接入你的 AI Agent**

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey.svg)](#安装)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)](https://www.rust-lang.org)

会话 · 聊天记录 · 搜索 · 联系人 · 群成员 · 群昵称 · 收藏 · 统计 · 导出

</div>

---

> [!TIP]
> **🤖 不想自己敲命令？把下面这段话发给你的 AI Agent（Claude Code、Codex、Cursor 等），让它替你安装。**
>
> ```text
> 请帮我在这台电脑上安装「微令 · WeLink」（GitHub 仓库 https://github.com/lichen-zeng/welink）。
> 1. 阅读安装说明：https://raw.githubusercontent.com/lichen-zeng/welink/main/SKILL.md
> 2. 按其中「安装」一节，为我的系统安装最新正式版 welink，并运行 welink --version 确认。
> 3. 运行 npx skills add lichen-zeng/welink -g -y 把 WeLink Skill 装给你自己，以后我问微信相关的问题时直接调用 welink。
> 4. 首次初始化需要管理员权限，还需要我登录微信：请把需要我亲自执行的命令和操作告诉我，不要替我输入密码。
> 5. 我完成初始化后，运行 welink doctor 和 welink sessions -n 5 检查是否正常。
> ```
>
> 无需 GitHub 账号。第 3 步需要电脑上装有 [Node.js](https://nodejs.org/)（提供 `npx`）。

---

## 微令是做什么的

你的工作安排、家人叮嘱、朋友推荐的餐厅、客户发来的报价单，大多躺在微信里，而 AI 助手却看不见它们。每次想让 AI 帮忙，你只能把聊天记录一段段截图、复制、粘贴，信息越积越多，这样做越来越费劲。

**微令（WeLink）就是这扇门**。它在你自己的电脑上读取微信 4.x 的本地加密数据库，把会话、聊天记录、联系人、群成员、收藏和朋友圈整理成结构化的 JSON / YAML，交给 Claude Code、Codex、Cursor 这样的 AI Agent 使用。装好之后，你可以直接对 Agent 说：

- 「这周工作群里有谁 @ 我？有没有我还没回复的事情？」
- 「把我和张三上个月聊过的报价整理成一张表格。」
- 「家族群今天在聊什么？用三句话告诉我。」
- 「帮我找出去年有人推荐过的那本书。」

Agent 会自己调用 `welink` 查询、筛选、汇总，再把结果告诉你。微令**只读、完全本地**：它不会替你发消息，数据库也不会上传到任何服务器。名字里的「微」指微信，「令」指命令行，意思是给微信配一条 AI 能听懂的命令行。

---

## 特性

- **开箱即用**：单一 Rust 二进制，一行命令安装，`welink update` 一行命令升级
- **毫秒级响应**：后台 daemon 持久缓存解密数据库，mtime 不变则复用
- **AI 友好**：`history` / `search` / `sessions` / `new-messages` / `stats` / `media list` 默认返回 `{..., meta}` wrapper，agent 能直接读取 freshness / source 信息
- **完全本地**：数据不出本机，实时解密，无需全量预解密

---

## 安装

### 方式一：让 AI Agent 安装（推荐）

把[页首的提示词](#微令--welink)发给你的 Agent 即可。Agent 会读取 [`SKILL.md`](SKILL.md)，按下面的步骤完成安装，并在需要你操作的时候停下来。

### 方式二：一行命令安装

**macOS / Linux**：安装到 `~/.local/bin`，不需要 sudo。

```bash
curl -fsSL https://raw.githubusercontent.com/lichen-zeng/welink/main/install.sh | bash
```

**Windows（PowerShell）**：安装到 `%LOCALAPPDATA%\welink` 并自动加入用户 PATH。

```powershell
irm https://raw.githubusercontent.com/lichen-zeng/welink/main/install.ps1 | iex
```

脚本会自动识别平台，下载最新正式版，确认程序能运行后再安装。若提示 `~/.local/bin` 不在 PATH 中，按提示把它加入 `~/.zshrc` 或 `~/.bashrc`。想装到其他目录时，设置 `WELINK_INSTALL_DIR`，例如 `WELINK_INSTALL_DIR=/usr/local/bin`。

<details>
<summary>手动下载发布包</summary>

从 [Releases](https://github.com/lichen-zeng/welink/releases/latest) 下载对应平台的文件：

| 平台 | 文件 |
|------|------|
| macOS Apple Silicon | `welink-macos-arm64` |
| macOS Intel | `welink-macos-x86_64` |
| Linux x86_64 | `welink-linux-x86_64` |
| Linux arm64 | `welink-linux-arm64` |
| Windows x86_64 | `welink-windows-x86_64.exe` |

```bash
# 以 Apple Silicon Mac 为例
mkdir -p ~/.local/bin
curl -fL -o ~/.local/bin/welink https://github.com/lichen-zeng/welink/releases/latest/download/welink-macos-arm64
chmod +x ~/.local/bin/welink
welink --version
```

</details>

<details>
<summary>从源码构建</summary>

需要 Rust 工具链（[rustup](https://rustup.rs)）。

```bash
git clone https://github.com/lichen-zeng/welink.git && cd welink
cargo build --release
mkdir -p ~/.local/bin
cp target/release/welink ~/.local/bin/welink
welink --version
```

Windows 构建后，把 `target\release\welink.exe` 放到 PATH 中的目录。源码构建的程序请用 `git pull && cargo build --release` 升级。

</details>

### 更新

从 `v0.2.1` 起，一行命令即可升级到 GitHub 上发布的最新正式版：

```bash
welink update            # 下载并替换为最新正式版
welink update --check    # 只检查有没有新版本
```

- 无需 GitHub 账号。如果设置了 `GH_TOKEN` / `GITHUB_TOKEN` 或已登录 GitHub CLI，会优先使用它们（可避开匿名访问每小时 60 次的频率限制），失败时自动改为匿名访问。
- 下载后会核对文件大小、GitHub 提供的 SHA-256 摘要，并运行新程序确认版本号，全部通过才替换。替换前会尝试停止旧版 daemon。普通查询无需 daemon 即可直接执行，显式选择 daemon 时会按需启动。
- 程序装在需要管理员权限的目录（如 `/usr/local/bin`）时，替换这一步会调用 `sudo`。Windows 上旧文件会改名为 `welink.exe.old`，下次运行更新命令时清理。
- 开发版（如 `0.2.1-dev.5`）的版本号高于上一个正式版，因此会提示「无需更新」。加 `--force` 可强制重装最新正式版。

`v0.2.0` 及更早版本还没有 `update` 命令，请用上面的一行命令重新安装一次。

### AI Agent Skill

用 npm 自带的 `npx` 运行 [skills CLI](https://github.com/vercel-labs/skills)，即可把 WeLink Skill 安装到 Claude Code、Cursor、Codex 等 agent（需要 [Node.js](https://nodejs.org/)）：

```bash
npx skills add lichen-zeng/welink        # 安装到当前项目
npx skills add lichen-zeng/welink -g     # 安装到用户全局，所有项目可用
```

安装后 agent 会自动读取 [`SKILL.md`](SKILL.md)，了解如何安装、初始化和调用 welink。之后要同步最新版 Skill，重新运行同一条命令即可。

不用 Node.js 时，也可以直接下载 Skill 文件放进 agent 的 skills 目录，例如 Claude Code：

```bash
mkdir -p ~/.claude/skills/welink
curl -fsSL https://raw.githubusercontent.com/lichen-zeng/welink/main/SKILL.md -o ~/.claude/skills/welink/SKILL.md
```

---

## 快速开始

### 新用户要做什么 / 不要做什么

| | macOS 新用户 |
|--|--|
| **需要** | 微信 4.x 已安装并**登录**；从**本机 GUI Terminal**（Terminal.app / iTerm 等，不要用 SSH）执行 `sudo welink init` |
| **不需要** | **关闭 SIP** |
| **不需要** | 预先 `codesign` / ad-hoc **重签微信**（默认路径不会改 WeChat.app） |
| **init 之后** | 日常 `welink sessions` / `history` 等**无需 sudo**，也**不要求微信一直开着** |

### 初始化（只需一次）

保持微信运行并已登录，然后：

**macOS**

```bash
# 必须：本机 GUI Terminal + sudo（系统可能提示授予「开发者工具」权限，请允许）
sudo welink init

# 若提示缺分片密钥 / meta.unknown_shards 非空：加长 hook，等待期间在微信里点开相关聊天
sudo welink key extract --hook-seconds 90
```

`welink init` 两阶段取密钥（**都不依赖关 SIP**）：

1. 进程内存扫描（`x'key+salt'` + salt 邻接）
2. LLDB hook `CCCryptorCreate`，补齐尚未加载进内存的 per-DB AES key

说明：

- 官方 **Hardened Runtime** 包：本机 Terminal + `sudo` 即可；若失败，到「系统设置 → 隐私与安全性 → 开发者工具」里勾选你的终端。
- 部分官网 4.x 本身已是 **ad-hoc**：用户态 LLDB 往往也能工作。
- **不要**默认对 WeChat 做 ad-hoc 重签：会打乱 TCC 权限、公众号/截图可能异常。仅当 SSH 等无 GUI 场景下 `task_for_pid` 仍失败时，才考虑有副作用的重签；详见 [macOS 权限指南](docs/macos-permission-guide.md)。

**Linux**

```bash
# Linux 的 sudo 通常会重置 PATH，用绝对路径调用最稳妥
sudo "$(command -v welink)" init
```

**Windows**（以管理员身份运行 PowerShell）

```powershell
welink init
```

### 验证

```bash
welink --version
welink doctor          # 密钥 / 分片 / SQLCipher 健康检查
welink sessions
```

能看到最近会话且 `welink doctor` 关键项通过即表示正常。从 v0.2.2 起，没有可用的 daemon 时，普通查询会直接在当前进程内只读执行，无需后台服务。

若 `doctor` 提示关键分片缺密钥，或 `meta.unknown_shards` 非空：

```bash
sudo welink key extract --hook-seconds 90
# 等待期间在微信里打开相关聊天（冷分片可能需触发加载）
welink doctor
```

---

## 命令

### 诊断与密钥

```bash
welink doctor                                 # 环境 / 密钥 / 分片检查
welink doctor --fix --json                   # JSON + 修复建议
welink key list                               # 已有密钥与缺失覆盖
welink key extract --hook-seconds 90          # 建议：sudo welink key extract --hook-seconds 90
welink key set message/message_1.db <64hex>   # 手动写入并校验
```

补密钥统一用 **`sudo welink key extract --hook-seconds 90`**（不要用裸的 `welink init --force` 当主路径）。  
取钥**不需要关闭 SIP**；需本机 GUI Terminal +（Hardened Runtime 包）sudo。

### 消息

以下示例适用于 `v0.2.2`。Agent 沙箱拒绝 IPC 时，查询默认切换到进程内只读执行。升级后若有旧版 daemon 仍在运行，先运行 `welink daemon stop`，或用 `--backend direct` 跳过它。请从第一页开始查询。

```bash
welink capabilities --json
welink --backend direct sessions -n 5 --json
welink timeline --full -n 10 --json --with-meta
welink new-messages --no-save --json
```

`new-messages` 和 `watch` 可以用 `--state-file` 指定工作区内的私有进度文件，也可用 `--no-save` 跳过写回。详见[沙箱查询与验证](docs/sandbox-readonly-v0.2.2.md)。

```bash
welink sessions                                      # 最近 20 个会话
welink unread                                        # 有未读消息的会话
welink unread --chat-type private,group                 # 只看真人未读（过滤公众号/折叠入口）
welink new-messages                                  # 上次检查后的新消息（增量）
welink history "张三"                                # 最近 50 条记录
welink history "张三" -n 2000                        # 拉更多历史消息
welink history "AI群" --since 2026-04-01 --until 2026-04-15
welink search "关键词"                               # 搜索普通消息
welink search "关键词" -n 500                        # 放宽搜索结果条数
welink search "会议" --in "工作群" --since 2026-01-01
welink search "预算" "审批" --match all --type file,quote --json
welink history "工作群" --since 7d --fields time,sender,content,message_id --json
welink timeline --in "工作群" --in "项目组" --since today --json
welink timeline --full -n 50 --json
welink timeline --full -n 50 --cursor "上一页的next_cursor" --json
welink watch --jsonl --interval-ms 1500
```

多关键词默认匹配任意一个，用 `--match all` 要求同一条消息包含全部关键词。需要核对索引外的普通消息或获取可定位的 `message_id` 时，请用 `search --full`。索引结果的 `message_id` 和 `server_id` 为 `null`。

- `history`、`timeline`、`search` 默认最新在前。`--fields` 只改变消息字段，所选字段缺失时返回 `null`。读取锚点上下文和增量消息时，默认最早在前。
- 普通 `timeline` 在近期会话中选最新消息，不限制每个会话所占的比例。超出会话窗口时 `meta.partial` 为真。连续翻页请从第一页就用 `--full`。显式 `--offset`（包括 0）也会查询全部已知普通消息分片。
- 已识别的会话在时间段内没有匹配记录时，查询成功并返回空数组。名称不明确、锚点无效或无法读取已知消息分片时，命令以非零状态退出。

`new-messages` 首次读取最近 24 小时，后续按进度读取。`has_more` 为真时继续运行。`watch` 首次只建立快照。两者分别记录进度，遇到同秒消息时一批可能超过指定条数。需要核对迟到的记录时，用 `history` 按时间复查。

`history` / `search` / `export` 都支持 `-n` / `--limit` 指定条数。默认值只是为了避免一次性输出过多消息，不是硬上限。

会话/消息输出里都带 `chat_type` 字段，取值为 `private` / `group` / `official` / `folded`。`official` 涵盖公众号、订阅号、服务号及 `mphelper` / `qqsafe` 等系统通知；`folded` 对应微信里的"订阅号折叠"和"折叠群聊"两个聚合入口。

群聊里的 `last_sender`、`sender` 和 `stats` 的 `top_senders` 会优先使用群昵称（群名片）。如果本地数据库里没有对应群昵称，则回退到联系人备注、微信昵称或 username。

`history` / `timeline` / `search` / `new-messages` / `media list` 以及 `stats.top_senders`，在群聊上下文里还会附带稳定身份三件套：

- `sender_username`：稳定 wxid，用来区分两个昵称同名的成员
- `sender_contact_display`：通讯录里的显示名（备注 > 昵称 > wxid 兜底）
- `sender_group_nickname`：群名片本身（同 `sender` 的来源，方便机器读取时不必再解析）

消息的发送者无法识别时，`sender_username` 为 `null`，联系人显示名和群昵称可省略。检查 `meta.partial` 和 `meta.scope` 后再解释空结果。

`history` / `search` / `sessions` / `unread` / `new-messages` / `stats` / `media list` 现在都会附带 `meta`：

- `status`: `ok` / `possibly_stale` / `possibly_stale_unknown_shards` / `windowed`
- `unknown_shards`: 磁盘上存在、但 daemon 当前没有 key 的 `message_N.db` 分片；非空时应先跑 `sudo welink key extract --hook-seconds 90`
- `chat_latest_timestamp` / `chat_latest_db`: 当前命中数据里最新一条消息的时间和分片来源
- `session_last_timestamp`: `session.db` 里 WeChat 自己记录的最新时间；如果明显领先于 `chat_latest_timestamp`，说明结果可能漏了消息

默认情况下，人类用户会在 stderr 看到可执行的 warning；agent / 脚本可直接读 stdout 里的 `meta`。传 `--with-meta` 会额外返回 `per_shard_latest` / `cache_mode_per_shard`，传隐藏 flag `--debug-source` 还会带真实 `shard_paths`。

引用消息会在 `history` / `search` / `new-messages` 输出中显示当前回复和被引用原文：

```text
[引用] 当前回复
  ↳ 发送者: 被引用内容
```

用 `--type link,file,quote,forward` 选择链接、文件、引用和合并转发，单独的 `--type file` 只匹配文件。完整查询可在消息中返回 `file`、`quote` 和 `forward`。转发摘要最多展示第一层的 10 条，查看 `forward.truncated` 判断是否省略。

### 朋友圈（Moments）

`feed` 和 `search` 返回 `posts`，`notifications` 返回 `notifications`。若 `meta.scan_limit_reached` 为真，当前结果只覆盖部分缓存，不能推断总数。

三个独立命令，区分"通知"和"帖子"：

```bash
welink moments notifications                             # 点赞/评论通知（默认仅未读）
welink moments notifications --include-read -n 100       # 含已读

welink moments feed                                      # 近 20 条朋友圈（时间线）
welink moments feed --author "张三"                        # 限定作者
welink moments feed --since 2026-04-01 -n 100            # 按时间

welink moments search "关键词"                           # 全文搜索朋友圈正文
welink moments search "婚礼" --author "李四" --since 2023-01-01
```

- **moments notifications** 返回互动通知：`type`（`like`/`comment`）、`from_nickname`、`content`（评论正文）、`feed_preview` + `feed_author`（对应原帖）
- **moments feed** / **moments search** 返回朋友圈帖子：`author`、`content`（正文）、`media`、`media_count`、`location`、`timestamp`；`media` 字段含每张图的 url/thumb/key/token/md5/enc_idx/size，供下游做图片代理或离线渲染。`media_count = media.len()`，按 DOM 解析的合法 `<media>` 子节点计数（malformed XML 返回 0）

朋友圈数据只覆盖你本地刷到过的帖子（微信 app 按需下载）。

### 公众号文章

公众号文章推送存在独立的 `biz_message_*.db` 分片，用 `articles` 单独查：

```bash
welink articles                                   # 最近 50 篇
welink articles -n 200                            # 更多
welink articles --account "返朴"                  # 限定公众号（名称模糊匹配）
welink articles --since 2026-05-01 --until 2026-05-10
welink articles --unread                          # 仅有未读的公众号，每号取最新 1 篇
welink articles --json | jq '.articles[].url'             # 下游消费 URL
```

每条返回：`account` / `account_username` / `title` / `url` / `digest` / `cover_url` / `time` / `timestamp` / `recv_time_str`。多图文推送会展开成多行。

### 附件提取（图片）

聊天里的附件本体存在 `xwechat_files/<wxid>/msg/attach/...` 下的 `.dat` 文件，需要按消息所在 `message_resource.db` 的 md5 + 平台相关 image key 解码才能拿到原图。

```bash
# 1) 列出会话里的图片附件，先拿到不透明的 attachment_id
welink media list "张三"
welink media list "AI群" --type image -n 100
welink media list "AI群" --since 2026-04-01 --until 2026-04-15

# 2) 把单个 attachment_id 解密写出去（扩展名建议保留 .jpg / .mp4 等）
welink media export "$ATTACHMENT_ID" -o ~/Desktop/photo.jpg
welink media export "$ATTACHMENT_ID" -o /tmp/x.jpg --overwrite
```

`media list` 输出每条带：`attachment_id` / `kind` / `type` / `local_id` / `timestamp` / `time`，群聊里还有 `sender` 以及稳定身份三件套 `sender_username` / `sender_contact_display` / `sender_group_nickname`（语义同 `history` / `search` / `new-messages`：`sender_username` 是 wxid，用于两个同名成员之间的稳定区分；解析不到 wxid 时这三字段不输出）。当前 `kind` 固定为 `image`。

`media export` 输出报告里带：`md5` / `dat_path` / `dat_size` / `output` / `output_size` / `format`（实际识别出的图片格式：jpg / png / gif / webp / hevc 等）/ `decoder`（实际选用的解码器：`legacy_xor` / `v1_aes` / `v2`）。

支持的解码档位：
- **legacy XOR**：早期单字节 XOR，无 magic（按文件首字节探测格式自动反推）
- **V1 fixed-AES**（`07 08 V1 08 07`）：AES-128-ECB + 固定 key `cfcd208495d565ef`
- **V2 AES + XOR**（`07 08 V2 08 07`）：AES-128-ECB + raw + XOR；AES key 平台派生

V2 image key 提取：
- **macOS**：`kvcomm` cache（`key_<uin>_*.statistic` 文件名取 uin → `md5(str(uin) + wxid)[:16]`）+ brute-force fallback（`md5(str(uin))[:4] == wxid_suffix` 枚举 2^24）；xor_key = `uin & 0xff`，**不是硬编码 0x88**
- **Windows**：扫 `Weixin.exe` 内存匹配 `[A-Za-z0-9]{32|16}` 候选，按 V2 template ciphertext-block 反验
- **Linux**：上游空白，遇到 V2 .dat 会报 unsupported

### 联系人 & 群组

```bash
welink contacts                  # 联系人列表
welink contacts -q "项目" --chat-type group --json
welink contacts --query "李"     # 按名字搜索
welink members "AI交流群"        # 群成员列表
```

`contacts` 默认包含全部会话类型。昵称、备注或显示名重名时，从 `contacts` 结果中选取准确的 `username` 再查询。只查个人联系人用 `--chat-type private`。

`welink members "AI交流群" --json` 返回的成员字段包括：

- `username`：微信内部 username
- `display`：用于展示的名称，优先使用群昵称
- `contact_display`：联系人备注或微信昵称
- `group_nickname`：群昵称；本地没有记录时为空字符串
- `is_owner`：是否群主

### 收藏 & 统计

```bash
welink favorites                          # 全部收藏
welink favorites --type image             # 按类型筛选（text/image/article/card/video）
welink favorites --query "关键词"         # 搜索收藏内容
welink stats "AI群"                       # 聊天统计
welink stats --since 30d --bucket week --with-meta --json
welink stats "AI群" --since 2026-01-01   # 指定时间范围
```

### 导出

```bash
welink export "张三" --format markdown -o chat.md
welink export "张三" -n 2000 --format markdown -o chat.md
welink export "工作群" --since 30d --all -f csv -o chat.csv
welink export "工作群" --all -f jsonl --fields time,sender,content -o chat.jsonl
welink export "AI群" --since 2026-01-01 --format json
```

更多示例、分页规则和覆盖范围见[查询、统计与导出](docs/queries-v0.2.1.md)。

### 输出格式

默认输出 YAML；`--json` 可切换为 JSON。对 agent 而言，`history` / `search` / `sessions` / `new-messages` / `stats` / `media list` 的 stdout 现在是 wrapper，而不是裸数组：

```bash
welink sessions --json | jq '.sessions[].username'
welink contacts -q "项目" --json | jq '.contacts[].username'
welink moments feed --json | jq '.posts[].content'
welink search "关键词" --json | jq '.results[0].content'
welink new-messages --json
welink history "张三" --json | jq '.meta'
welink history "张三" --json --with-meta | jq '.meta.cache_mode_per_shard'
```

列表结果包含 `count` 和对应的数组。`sessions` 和 `unread` 用 `sessions`，`contacts` 用 `contacts`，`members` 用 `members`，`favorites` 用 `items`，`articles` 用 `articles`，`media list` 用 `attachments`。

### Daemon 管理

```bash
welink daemon status
welink daemon stop
welink daemon logs --follow
```

---

## 架构

```
welink CLI
  ├─ direct ──────────────────────────┐
  └─ daemon（Unix Socket / 命名管道）──┤
                                     ▼
                              共享查询与筛选逻辑
                                     │
                        SQLCipher 只读连接 / daemon 缓存
```

默认 `auto` 复用可达的 daemon。端点缺失、连接被拒、权限不足或 Ping 超时时使用 direct。协议错误与业务错误会直接报告。可通过 `--backend auto|direct|daemon` 或 `WELINK_BACKEND` 显式指定。需要启动后台服务时运行 `welink --backend daemon sessions -n 1`。

daemon 首次解密后将数据库和 mtime 持久化到 `~/.welink/cache/`。重启后 mtime 未变则直接复用，无需重解密。

```
~/.welink/
├── config.json       # 配置
├── all_keys.json     # 数据库密钥
├── daemon.sock       # Unix socket
├── daemon.pid / .log
└── cache/
    ├── _mtimes.json  # mtime 索引
    └── *.db          # 解密后的数据库
```

---

## 原理

微信 4.x 使用 SQLCipher 4 加密本地数据库（AES-256-CBC + HMAC-SHA512，页级 raw key）。每个 DB 有独立的 32-byte AES key；密钥在微信进程打开 DB 时出现在内存中。

- **首次**：`sudo welink init` — 内存扫描（`x'key+salt'` + salt 邻接）+ 可选 LLDB hook，写入 `~/.welink/all_keys.json`
- **补齐 / 新分片**：`sudo welink key extract --hook-seconds 90`（与 `init --force` 等价，是产品推荐命令）

之后 daemon **优先 SQLCipher 在线打开**加密库（无需全量预解密）；必要时才解密到 `~/.welink/cache/` 并按 mtime / WAL 增量更新。

macOS 取钥依赖本机 Terminal 的 `task_for_pid` / 调试能力，**与是否关闭 SIP 无关**（SIP 保护的是系统组件，不是「能不能读微信内存」的开关）。

---

## 常见问题

| 问题 | 处理 |
|------|------|
| `meta.unknown_shards` / doctor 缺关键分片 | `sudo welink key extract --hook-seconds 90`，等待时打开相关聊天 |
| `welink --version` 偏旧 | `welink update`；源码构建的程序用 `git pull && cargo build --release` |
| `welink update` 提示 HTTP 403 / 429 | 匿名访问超出 GitHub 频率限制：稍后重试，或设置 `GH_TOKEN` |
| `sudo welink` 提示找不到命令（Linux） | 改用 `sudo "$(command -v welink)" ...` |
| 是否必须关 SIP？ | **否** |
| 是否必须 ad-hoc 重签微信？ | **默认否**；仅 SSH/无 GUI 且 attach 失败时考虑 |
| daemon 无响应或 IPC 权限受限 | 用 `welink capabilities --json` 区分连接状态和文件访问能力，可用 `--backend direct` 执行查询 |

---

## 从 v0.1.x 升级与发行说明

- **版本规划**：`v0.1.0` / `v0.1.1` 为旧架构正式版本（已归档至 `legacy/v0.1` 分支）；`v0.2.0-dev.1` 为新架构品牌迁移开发版本；`v0.2.0` 为新架构初始基线；`v0.2.1` 增加精确查询、筛选导出与 `welink update` 自更新。`v0.2.2` 增加沙箱友好的进程内只读查询（`--backend`）、`welink capabilities` 能力探测，以及 `--state-file` / `--no-save` 增量进度控制。
- **自动更新**：新架构从 `v0.2.1` 起提供 `welink update`，直接下载 Release 中的裸二进制（`welink-macos-arm64`、`welink-windows-x86_64.exe` 等）并校验 SHA-256。旧版 `v0.1.1` 的 `welink update` 只识别带版本号的压缩包（如 `welink-v0.2.0-macos-arm64.tar.gz`），`v0.2.0` 没有 `update` 命令，因此从这两个版本升级时，需要用[一行命令安装](#方式二一行命令安装)重新安装一次，之后即可使用 `welink update`。
- **配置文件优先级**。WeLink 依次查找当前工作目录、可执行文件所在目录和 `~/.welink/` 中的 `config.json`，使用第一份存在的文件。虽然用户目录和后台服务名称与 `wx-cli-again` 分开，前两个目录中的同名配置仍可能被两者共用。请勿在不可信的项目目录中运行查询。
- **npm**：WeLink 程序本身不通过 npm 分发，请用上面的安装脚本或 Release 安装；npm 只用于通过 `npx skills` 安装 Skill。CI 中的 npm 发布任务已停用，`npm/` 下的包元数据均标记为 `"private": true`。

---

## 贡献者

微令由以下三位共同完成：

- **Luke**（[lichen-zeng](https://github.com/lichen-zeng)）：项目发起人与维护者，负责产品方向、测试与发布
- **Claude**（Anthropic）：参与开发，包括 `welink update` 自更新、安装脚本与中文文档
- **Codex**（OpenAI）：参与开发，包括新架构迁移、查询与导出能力、沙箱只读查询

---

## 致谢与许可证

本项目 `v0.2.0` 新架构基于 [jackwener/wx-cli-again](https://github.com/jackwener/wx-cli-again)（`v0.6.4`，提交 `8999a6d624404c6870294446a31f3a44f991d23c`）在 Apache-2.0 许可证下迁移品牌而来，原始版权归上游作者所有，详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。

上游项目同时受 [ylytdeng/wechat-decrypt](https://github.com/ylytdeng/wechat-decrypt) 启发，感谢原作者的研究与探索。

---

## 免责声明

本工具仅用于学习和研究目的，用于解密**自己的**微信数据。请遵守相关法律法规，不得用于未经授权的数据访问。
