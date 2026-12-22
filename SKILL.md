---
name: welink
description: "微令 · WeLink — 从本地微信数据库查询聊天记录、联系人、会话、收藏等。用户提到微信聊天记录、联系人、消息历史、群成员、收藏内容，或要求安装 / 更新 WeLink 时，使用此 skill 安装并调用 welink。"
---

# 微令 · WeLink

> **环境隔离**。只调用 `welink`，不要调用 `wx` 或读写 `~/.wx-cli/`。当前工作目录和程序所在目录中的 `config.json` 优先于 `~/.welink/config.json`。若发现来源不明或属于其他工具的同名配置，停止查询并提醒用户，不要输出配置内容。

## Triggers

- 查微信聊天记录
- 微信消息历史
- 微信联系人
- 微信群成员
- 微信群昵称 / 群名片
- 微信收藏
- wechat history / messages / contacts
- welink
- 安装 / 更新 welink
- 帮我看看微信里
- 搜索微信消息

## Prerequisites

- macOS（Apple Silicon / Intel）、Linux 或 Windows
- 微信桌面版 4.x 已安装并**登录**
- 当前项目没有公开 npm 发行包，运行原生程序不依赖 Node.js。
- 首次 `welink init` 需要提升权限（macOS/Linux: `sudo`；Windows: 管理员）

### macOS 新用户注意（常见误区）

- **不需要关闭 SIP**
- **不需要**预先 `codesign` / ad-hoc 重签 WeChat（默认路径不改 WeChat.app）
- **需要**本机 **GUI Terminal**（Terminal.app / iTerm 等），不要用 SSH 做首次 init
- 系统若弹出「开发者工具」权限，请允许；也可到「系统设置 → 隐私与安全性 → 开发者工具」勾选终端

---

## 安装

源码仓库：[lichen-zeng/welink](https://github.com/lichen-zeng/welink)（公开，无需 GitHub 账号）。Agent 按以下步骤操作即可，每一步都可以直接执行。

### 第 1 步：检查是否已安装

```bash
welink --version
```

- 能输出版本号，且 `welink update --help` 可用：运行 `welink update` 升级到最新正式版，然后跳到「初始化」。
- 提示找不到命令，或版本为 `0.2.0` 及更早（没有 `update` 命令）：继续第 2 步。

### 第 2 步：运行安装脚本

**macOS / Linux**：默认安装到 `~/.local/bin/welink`，无需 sudo。

```bash
curl -fsSL https://raw.githubusercontent.com/lichen-zeng/welink/main/install.sh | bash
```

**Windows（PowerShell）**：安装到 `%LOCALAPPDATA%\welink\welink.exe`，并加入用户 PATH。

```powershell
irm https://raw.githubusercontent.com/lichen-zeng/welink/main/install.ps1 | iex
```

脚本会自动选择平台对应的发布包（macOS arm64 / x86_64、Linux x86_64 / arm64、Windows x86_64），确认程序能运行后再安装。需要装到其他目录时设置 `WELINK_INSTALL_DIR`。下载失败时多为网络问题，可设置 `HTTPS_PROXY` 后重试。

### 第 3 步：确认 PATH

```bash
welink --version
```

找不到命令时，若脚本提示 `~/.local/bin` 不在 PATH 中，把 `export PATH="$HOME/.local/bin:$PATH"` 追加到用户的 `~/.zshrc`（macOS 默认）或 `~/.bashrc`，并在当前会话里也执行一次。Windows 新开一个 PowerShell 窗口即可生效。

### 第 4 步：安装 Skill（可选）

用 npm 的 `npx` 运行 skills CLI（需要 Node.js）：

```bash
npx skills add lichen-zeng/welink -g -y
```

这样以后用户问到微信相关的问题时，Agent 会自动读取本文件。重新运行同一条命令即可同步最新版 Skill。没有 Node.js 时，可以直接下载本文件到 agent 的 skills 目录，例如 Claude Code：

```bash
mkdir -p ~/.claude/skills/welink && curl -fsSL https://raw.githubusercontent.com/lichen-zeng/welink/main/SKILL.md -o ~/.claude/skills/welink/SKILL.md
```

### 更新

```bash
welink update --check    # 只检查版本
welink update            # 升级到最新正式版
```

`welink update` 会校验 SHA-256 和版本号后再替换，并自动停止旧版 daemon。开发版（如 `0.2.1-dev.5`）高于上一个正式版时会提示无需更新。若提示 HTTP 403 / 429，是匿名访问超出了 GitHub 频率限制，稍后重试或设置 `GH_TOKEN` 即可。

### 其他安装方式

- 手动下载：`curl -fL -o ~/.local/bin/welink https://github.com/lichen-zeng/welink/releases/latest/download/welink-macos-arm64 && chmod +x ~/.local/bin/welink`（按平台替换文件名：`welink-macos-x86_64`、`welink-linux-x86_64`、`welink-linux-arm64`、`welink-windows-x86_64.exe`）。
- 从源码构建（需要 Rust）：`git clone https://github.com/lichen-zeng/welink.git && cd welink && cargo build --release`，再把 `target/release/welink` 复制到 PATH 中的目录。源码构建的程序用 `git pull && cargo build --release` 升级。
- `@jackwener/wx-cli` 属于上游项目，不能代替 WeLink。

---

## 初始化（首次使用，只需一次）

> **Agent 注意**：初始化需要管理员密码，macOS 还要求在本机 GUI 终端中运行，并可能弹出系统授权。把下面对应平台的命令交给用户亲自执行，不要尝试代为输入密码。用户完成后，再用 `welink doctor --json` 和 `welink sessions -n 5` 验证。

### macOS

1. 打开并登录微信  
2. 在**本机 GUI Terminal** 执行：

```bash
sudo welink init
```

3. 若缺分片密钥（`unknown_shards` / 匹配数过低），加长 LLDB hook，并在等待期间点开相关聊天：

```bash
sudo welink key extract --hook-seconds 90
```

`welink init` 会：检测数据目录 → 内存扫描 + LLDB hook 取 per-DB 密钥 → 写入 `~/.welink/config.json` 与 `all_keys.json`。

**不要**默认执行 `codesign --force --deep --sign - /Applications/WeChat.app`：会打乱 TCC，导致截图/公众号等权限异常。仅 SSH 等无 GUI 场景下 attach 失败时才考虑有副作用的重签。

### Linux

```bash
# Linux 的 sudo 通常会重置 PATH，用绝对路径调用
sudo "$(command -v welink)" init
```

### Windows（管理员 PowerShell）

```powershell
welink init
```

初始化完成后，后续查询**无需 sudo**，也**不要求微信进程一直运行**。查询默认自动选择后端：已有可用的 daemon 时复用它，否则直接在当前进程内只读查询（见下文「查询后端与沙箱」）。

预检：

```bash
welink doctor --json
welink key list --json
```

缺关键分片时**只**推荐：`sudo welink key extract --hook-seconds 90`（等待期间点开相关聊天）。不要循环 `init --force`。

---

## 命令速查

所有命令默认输出 YAML，更省 token & 易读；`--json` 可切换为 JSON（方便 `jq` 处理等）。

### 会话与消息

以下示例适用于 `v0.2.2`。升级后若有旧版 daemon 仍在运行，先运行 `welink daemon stop`，或用 `--backend direct` 跳过它。请从第一页开始查询。

```bash
# 最近 20 个会话
welink sessions

# 有未读消息的会话
welink unread

# 只看真人（私聊 + 群聊）的未读，过滤公众号与折叠入口
welink unread --chat-type private,group

# 上次检查后的新消息（增量）
welink new-messages
welink new-messages --json          # JSON 输出，适合 agent 解析

# 聊天记录（支持昵称/备注名）
welink history "张三"
welink history "张三" -n 2000
welink history "AI群" --since 2026-04-01 --until 2026-04-15 -n 100

# 搜索普通消息
welink search "关键词"
welink search "关键词" -n 500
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

`history` / `search` / `export` 都支持 `-n` / `--limit` 指定返回条数。默认值只是为了避免一次输出过多，不是硬上限。

`sessions` / `unread` / `history` / `new-messages` / `stats` 的输出都带 `chat_type` 字段，agent 可据此分流：

| 取值 | 含义 | username 特征 |
|------|------|--------------|
| `private` | 真人私聊 | `wxid_*` 或自定义短号 |
| `group` | 群聊 | `*@chatroom` |
| `official` | 公众号 / 订阅号 / 服务号 / 系统通知 | `gh_*`、`biz_*`、`mphelper`、`qqsafe`、`@opencustomerservicemsg` |
| `folded` | 折叠入口（订阅号折叠、折叠群聊的聚合条目） | `brandsessionholder`、`@placeholder_foldgroup` |

`welink unread --chat-type` 支持 `private` / `group` / `official` / `folded` / `all`，逗号分隔多选。默认 `all`。

群聊消息里的 `last_sender`、`sender` 和 `stats.top_senders` 会优先显示群昵称（群名片）。如果本地数据库没有群昵称，再回退到联系人备注、微信昵称或 username。

`history` / `timeline` / `search` / `new-messages` / `media list` 和 `stats.top_senders` 在群上下文里同时输出稳定身份三件套：`sender_username`（稳定 wxid，用来区分同名成员）/ `sender_contact_display`（备注 > 昵称 > wxid 兜底）/ `sender_group_nickname`（群名片，等价于 `sender` 的来源，免去再做字符串解析）。消息的发送者无法识别时，`sender_username` 为 `null`，不推测群昵称或联系人名。

`sessions` / `unread` / `history` / `search` / `new-messages` / `stats` / `media list` 的 stdout 现在统一是 wrapper：

```json
{
  "messages": [...],
  "meta": {
    "status": "ok",
    "unknown_shards": [],
    "chat_latest_timestamp": 1715750400,
    "chat_latest_db": "message/message_2.db",
    "session_last_timestamp": 1715760000
  }
}
```

其中：

- `status = possibly_stale_unknown_shards`：磁盘上出现 daemon 不认识的新 `message_N.db`，先跑 `sudo welink key extract --hook-seconds 90`
- `status = possibly_stale`：`session.db` 记录的最新时间明显领先于本次查到的最新消息，结果可能漏消息
- `status = windowed`：这次查询本来就是窗口化/过滤后的局部视图，不应把它当作"全量最新状态"
- `--with-meta`：额外返回 `per_shard_latest` / `cache_mode_per_shard`
- `--debug-source`：在 `--with-meta` 基础上再暴露真实 `shard_paths`

引用消息（appmsg `type=57`）在 `history` / `search` / `new-messages` 输出里会展开为两行：第一行是当前回复，第二行以 `↳` 开头显示被引用原文，例如：

```text
[引用] 当前回复
  ↳ 发送者: 被引用内容
```

用 `--type link,file,quote,forward` 选择链接、文件、引用和合并转发，单独的 `--type file` 只匹配文件。完整查询可在消息中返回 `file`、`quote` 和 `forward`。转发摘要最多展示第一层的 10 条，查看 `forward.truncated` 判断是否省略。

处理查询结果时，先检查退出状态，再检查 `meta.partial` 和 `meta.scope`。空数组只代表当前范围内没有命中。若近期时间线受限，改用 `--full` 复查。需要遍历全部结果时保留筛选和排序条件，逐页使用 `next_cursor`，直至 `has_more` 为假。不要按返回条数猜测是否还有下一页。

### 联系人与群组

```bash
# 联系人列表 / 搜索
welink contacts
welink contacts -q "项目" --chat-type group --json
welink contacts --query "李"

# 群成员列表
welink members "AI交流群"
```

`contacts` 默认包含全部会话类型。昵称、备注或显示名重名时，从 `contacts` 结果中选取准确的 `username` 再查询。只查个人联系人用 `--chat-type private`。

`welink members "AI交流群" --json` 每个成员包含：

- `username`：微信内部 username
- `display`：推荐展示名，优先使用群昵称
- `contact_display`：联系人备注或微信昵称
- `group_nickname`：群昵称；没有记录时为空字符串
- `is_owner`：是否群主

Agent 展示群成员时优先用 `display`。需要区分群昵称和联系人名时，再读取 `group_nickname` 与 `contact_display`。

### 朋友圈（Moments）

`feed` 和 `search` 返回 `posts`，`notifications` 返回 `notifications`。若 `meta.scan_limit_reached` 为真，当前结果只覆盖部分缓存，不能推断总数。

三个命令，作用各不同：

```bash
# 1) 互动通知（点赞 / 评论，默认仅未读）
welink moments notifications
welink moments notifications --include-read --since 2026-04-01 -n 100

# 2) 时间线：浏览本地缓存的朋友圈帖子
welink moments feed                                    # 近 20 条
welink moments feed --author "张三"                      # 只看某人
welink moments feed --since 2026-04-01 --until 2026-04-18 -n 100

# 3) 全文搜索：在正文里找关键词
welink moments search "关键词"
welink moments search "婚礼" --author "李四" --since 2023-01-01 -n 50
```

**字段区分**：

- `moments notifications` 返回"通知"条目：`type`（`like`/`comment`）、`from_nickname`、`content`（评论正文，点赞为空）、`feed_preview` + `feed_author`（对应的原帖）
- `moments feed` / `moments search` 返回"帖子"条目：`author`、`content`（朋友圈正文）、`media`、`media_count`（图片/视频数）、`location`、`timestamp`；`media` 字段含每张图的 url/thumb/key/token/md5/enc_idx/size，供下游做图片代理或离线渲染。`media_count = media.len()`，按 DOM 解析的合法 `<media>` 子节点计数（malformed XML 返回 0）

> 只保存你本地刷到过的朋友圈（微信 app 按需下载）。没刷到过的帖子不在本地，任何命令都拿不到。

### 公众号文章

公众号的文章推送存在独立的 `biz_message_*.db` 分片，与普通 `message_0.db` 分开：

```bash
# 最近 50 篇（默认）
welink articles

# 更多
welink articles -n 200

# 限定公众号（名称模糊匹配 display name / username）
welink articles --account "返朴"

# 时间范围（YYYY-MM-DD，发布时间，非接收时间）
welink articles --since 2026-05-01 --until 2026-05-10

# 仅有未读消息的公众号，每号取最新 1 篇（适合"今天有什么新推送"扫描）
welink articles --unread
welink articles --unread --account "Datawhale"   # 与 --account 取交集

# 下游消费：拿 URL 做内容抓取
welink articles --since 2026-05-10 --json | jq '.articles[].url'
```

每条返回的字段：`account` / `account_username`（`gh_*`）/ `title` / `url`（`mp.weixin.qq.com` 链接）/ `digest` / `cover_url` / `time` + `timestamp`（文章发布时间）/ `recv_time_str` + `recv_time`（微信接收推送的时间）。多图文推送会展开为多行。

### 附件提取（图片）

聊天里的图片本体在 `xwechat_files/<wxid>/msg/attach/...` 下加密存储（`.dat`），需要按消息所在 `message_resource.db` 的 md5 + 平台相关 image key 才能解码。两步走：

```bash
# 1) 先列出图片附件，拿到不透明的 attachment_id
welink media list "张三"
welink media list "AI群" --type image -n 100
welink media list "AI群" --since 2026-04-01 --until 2026-04-15

# 2) 用 attachment_id 把单个资源解密写到指定路径
welink media export "$ATTACHMENT_ID" -o ~/Desktop/photo.jpg
welink media export "$ATTACHMENT_ID" -o /tmp/x.jpg --overwrite
```

`media list` 输出每条带：`attachment_id` / `kind`（当前固定 `image`）/ `type` / `local_id` / `timestamp` / `time`，群聊里另带 `sender` 和稳定身份三件套（同上文）。

`media export` 报告里带：`md5` / `dat_path` / `dat_size` / `output` / `output_size` / `format`（实际识别出的图片格式：jpg / png / gif / webp / hevc 等）/ `decoder`（实际选用的解码器：`legacy_xor` / `v1_aes` / `v2`）。

支持的解码档位：
- **legacy XOR**：早期单字节 XOR，无 magic（按文件首字节探测格式自动反推）
- **V1 fixed-AES**（`07 08 V1 08 07`）：AES-128-ECB + 固定 key `cfcd208495d565ef`
- **V2 AES + XOR**（`07 08 V2 08 07`）：AES-128-ECB + raw + XOR；AES key 平台派生

V2 image key 提取（macOS / Windows 自动；Linux 暂不支持）：
- macOS：`kvcomm` cache（`key_<uin>_*.statistic` 文件名取 uin → `md5(str(uin) + wxid)[:16]`）+ brute-force fallback；`xor_key = uin & 0xff`
- Windows：扫 `Weixin.exe` 内存匹配 `[A-Za-z0-9]{32|16}` 候选，按 V2 template ciphertext-block 反验

### 收藏与统计

```bash
# 全部收藏
welink favorites

# 按类型筛选：text / image / article / card / video
welink favorites --type image

# 搜索收藏内容
welink favorites --query "关键词"

# 聊天统计（发言人、消息类型、活跃时段）
welink stats "AI群"
welink stats --since 30d --bucket week --with-meta --json
welink stats "AI群" --since 2026-01-01
```

### 导出

```bash
# 导出为 Markdown（默认）
welink export "张三" --format markdown -o chat.md
welink export "张三" -n 2000 --format markdown -o chat.md
welink export "工作群" --since 30d --all -f csv -o chat.csv
welink export "工作群" --all -f jsonl --fields time,sender,content -o chat.jsonl

# 导出为 JSON
welink export "AI群" --since 2026-01-01 --format json -o chat.json
```

### Daemon 管理与更新

```bash
welink daemon status
welink daemon stop
welink daemon logs --follow
welink update --check --json   # 检查是否有新版本
welink update                  # 升级到最新正式版
```

---

## 查询后端与沙箱

Agent 在沙箱中运行时，常常能读文件但不能连接本地 socket / 命名管道。WeLink 会自动处理这种情况：

- 默认 `--backend auto`：先 Ping 一次 daemon，可用就复用；端点缺失、连接被拒、权限受限或超时，就在当前进程内以只读方式查询。普通查询不会启动、清理或停止 daemon。
- `--backend direct`：完全不使用 IPC。只允许读文件的环境可以设置环境变量 `WELINK_BACKEND=direct`。
- `--backend daemon`：只用 daemon，必要时启动它（例如 `welink --backend daemon sessions -n 1`）。
- 优先级：`--backend` 参数 > `WELINK_BACKEND` 环境变量 > 默认 `auto`。

先运行能力探测，再决定怎么查。它只报告能力和错误类别，不返回姓名、账号、路径或正文：

```bash
welink capabilities --json
```

检查 `recommended_backend`（`daemon` / `direct` / `null`）、`capabilities.direct_query_verified`、`daemon.connection_state` 和 `daemon.errno`。`recommended_backend` 为 `null` 时说明配置、密钥或数据库不可读，先按「初始化」处理。

带 `meta` 的查询会返回 `execution_backend`（实际走的是 `direct` 还是 `daemon`）、`daemon_used` 和 `elapsed_ms`。

增量命令在沙箱中写不了用户目录时：

```bash
welink new-messages --no-save -n 20 --json                    # 读进度但不写回（重复运行可能返回相同消息）
welink new-messages --state-file ./private/inbox.json --json  # 进度写到工作区内的私有文件
welink watch --state-file ./private/watch.json --jsonl
```

进度文件含会话标识和时间，不要加入版本控制或分享。`export` 与 `media export` 仍需要对输出路径有写权限，可写到工作区内，或让 `export` 直接输出到 stdout。详见[沙箱查询与验收](docs/sandbox-readonly-v0.2.2.md)。

---

## Agent 使用建议

列表结果包含 `count` 和对应的数组。`sessions` 和 `unread` 用 `sessions`，`contacts` 用 `contacts`，`members` 用 `members`，`favorites` 用 `items`，`articles` 用 `articles`，`media list` 用 `attachments`。

查询结果需要程序处理时，统一加 `--json`：

```bash
welink sessions --json | jq '.sessions[].username'
welink contacts -q "项目" --json | jq '.contacts[].username'
welink moments feed --json | jq '.posts[].content'
welink new-messages --json
welink search "关键词" --json | jq '.results[0]'
welink history "张三" --json -n 50 | jq '.messages[0]'
welink history "张三" --json | jq '.meta'
welink history "张三" --json --with-meta | jq '.meta.cache_mode_per_shard'
```

CHAT 参数支持昵称、备注名、微信 ID，模糊匹配。不确定准确名称时，先用 `welink contacts --query` 搜索。

---

## 数据文件位置

```
~/.welink/
├── config.json       # 配置
├── all_keys.json     # 数据库密钥（敏感，勿分享）
├── daemon.sock       # Unix socket
├── daemon.pid / .log
└── cache/            # 解密后的数据库缓存
```

---

## 常见问题

**是不是必须关 SIP？**：不是。SIP 开着即可；init 用本机 Terminal + sudo。

**是不是必须 ad-hoc 重签微信？**：默认不需要。只有 SSH / 无 GUI 且 attach 失败时才考虑，且有副作用。

**微信重启后密钥失效 / 新分片没 key**：重新运行 `sudo welink key extract --hook-seconds 90`（微信必须正在运行；等待期间点开相关聊天）。

**`welink` 版本偏旧 / 缺少新命令**：运行 `welink update`。`v0.2.0` 及更早版本没有 `update` 命令，按「安装」第 2 步重新安装。

**`welink update` 提示 HTTP 403 / 429**：匿名访问超出 GitHub 频率限制，稍后重试，或设置 `GH_TOKEN`。

**daemon 无响应 / 沙箱里连不上 daemon**：运行 `welink capabilities --json` 区分 IPC 状态和文件读取能力；查询可加 `--backend direct`（或设置 `WELINK_BACKEND=direct`）绕过 daemon。需要重启 daemon 时，先 `welink daemon stop`，再 `welink --backend daemon sessions -n 1`。

**找不到聊天**：用 `welink contacts --query` 确认昵称/备注名，或用微信 ID 直接查询。

**如何导出超过 500 条消息？**：500 条是导出的默认条数，不是硬限制。显式传 `-n` 即可，例如 `welink history "张三" -n 2000` 或 `welink export "张三" -n 2000 -o chat.md`。