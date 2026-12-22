# WeLink v0.2.2-dev.1 · 沙箱查询与验收

## 使用

已初始化的用户可以继续执行原来的查询命令。默认 `auto` 先发送一次不含业务参数的 Ping。服务可用时复用它。端点缺失、拒绝连接、权限受限或 Ping 超时时，CLI 在当前进程内以 SQLCipher 只读打开微信源库。普通查询不会为此启动、清理或停止 daemon。

```sh
welink capabilities --json
welink sessions -n 5 --json
welink --backend direct timeline -n 10 --json --with-meta
welink --backend direct timeline --full -n 10 --json --with-meta
welink --backend daemon sessions -n 5 --json
```

优先级从高到低为全局参数 `--backend`、环境变量 `WELINK_BACKEND`、默认值 `auto`。Windows、macOS 和 Linux 的命令相同。只允许文件读取的 Agent 可以设置 `WELINK_BACKEND=direct`，使普通查询完全跳过 IPC。能力探测与 daemon 管理命令仍按各自职责检查服务。

| 情况 | auto | direct | daemon |
| --- | --- | --- | --- |
| Ping 可用 | 复用服务 | 进程内查询 | 复用服务 |
| 端点缺失或拒绝连接 | 进程内查询 | 进程内查询 | 尝试启动并等待就绪 |
| IPC 权限受限或 Ping 超时 | 进程内查询 | 进程内查询 | 报告阶段和可用的系统错误码 |
| Ping 响应损坏 | 报告协议错误 | 进程内查询 | 报告协议错误 |
| 已发送业务请求 | 错误原样返回，不重放 | 不使用 IPC | 错误原样返回，不重放 |

direct 使用现有配置查找顺序。当前目录、程序目录的 `config.json` 优先于用户目录配置。遇到来源不明的同名文件应停止并核对。已运行的 daemon 使用自身加载的配置，切换账号或在自定义目录工作时应固定后端并核实配置。direct 每次请求重新加载现有凭据、联系人和分片清单。它不调用初始化流程，不使用解密缓存，不写 daemon 文件或分片元数据。

## 支持范围

两种后端共用[业务分发](../src/daemon/execute.rs)和[消息筛选逻辑](../src/daemon/query/selection.rs)。覆盖会话、未读、联系人、群成员、历史、搜索、时间线、统计、增量读取、监听、收藏、朋友圈、公众号、消息导出、图片列表与导出。语音导出沿用独立的本地读取路径。媒体文件仍需本地存在且满足原有解码条件。管理、安装与更新命令不属于查询后端。

直接查询只读访问数据源，以下操作仍有明确的输出行为。

- `export` 与媒体导出需要对指定输出路径有写权限。可在工作区内选定路径，也可将支持标准输出的消息导出直接交给下游程序。
- `new-messages` 和 `watch` 默认沿用各自的用户目录进度。工作区可写时可分别指定不同的私有 `--state-file`。进度含会话标识和时间，不要加入版本控制或分享。
- `--no-save` 读取指定或默认进度，跳过写回。重复单次查询可能再次返回相同消息。监听在进程内推进，重启后不保留本轮进度。进度文件不存在时，增量查询沿用最近 24 小时的起点，监听从当前快照开始。

```sh
welink new-messages --no-save -n 20 --json
welink new-messages --state-file ./private/inbox.json --json
welink watch --state-file ./private/watch.json --jsonl
welink watch --no-save --jsonl
```

## 如何判断结果

`capabilities --json` 分别报告 IPC 状态和 direct 能力。命令成功表示探测完成。判断可用性时检查 `recommended_backend`、`daemon.connection_state`、`daemon.errno` 和 `capabilities.direct_query_verified`。权限被拒时进程状态为 `unknown`。探测对联系人、会话和每个已知普通消息分片执行轻量 SQL，不返回姓名、账号、路径、凭据或正文。它不证明所有聊天均已同步，也不检查每一种附属库。

带 `meta` 的查询返回 `execution_backend`、`daemon_used` 和 `elapsed_ms`。自动回退会附带 `daemon_probe`。可以用 `--with-meta` 查看更多信息。区分以下指标。

| 字段 | 含义 |
| --- | --- |
| `execution_backend` | 实际执行的进程路径，direct 或 daemon |
| `source` | 数据来源，例如 session、message_tables、message_fts |
| `cache_mode_per_shard` | 各分片实际打开方式，例如 online |
| `partial`、`scope`、`unknown_shards` | 结果覆盖范围。近期窗口达到上限时 `partial_reason=recent_sessions_window`，可改用 `timeline --full` |

`--full` 只涵盖已知普通消息分片，仍受筛选、分页和本机同步情况限制。已知必要分片无法打开时，完整扫描会返回错误。没有权限读取用户配置、数据库或所需 WAL/SHM 时不会通过提权或旧快照替代查询。SQLite 自身的锁和变化检测照常工作，不对活动数据库使用 immutable。

## 回归验证

在仓库中运行以下命令。前两条只使用合成数据。最后一条需已授权的本机环境，调用刚构建的版本，捕获业务输出并只显示诊断与统计，不调用 PATH 中的旧版本。

```sh
cargo test --locked --test backends
cargo test --locked --bin welink -- cli::ipc_client::
cargo build --release --locked
python3 -B scripts/verify-sandbox.py --full
```

[集成测试](../tests/backends.rs)使用单独的 SQLCipher 数据库和临时进度文件，验证 WAL 中的新提交、游标、隐私筛选、缺失分片、导出与监听。在 Unix 上另测临时 daemon 对照、无端点、协议损坏、业务错误和强制 direct 下无 IPC 连接。实际沙箱的 EPERM 由当前宿主验证，不通过放宽沙箱权限模拟。

## 调研记录

v0.1.1 在服务不可用时保留了本地查询入口。v0.2.1 的 `is_alive` 将 IPC 探测错误折叠为 false，导致 EPERM 触发自启和目录写入检查。Work Mode 在 macOS 上实际能读取本地配置和数据库，Unix Socket 与回环 TCP 探测均在 connect 阶段返回 EPERM。原型直接查询成功。dev.1 因此保留现有 IPC，不新增 HTTP 监听端口。

合成测试中，写端仍打开时，主库字节未变，读取端可见已提交的新 WAL 记录。写端关闭并移除辅助文件后，严格只读环境中曾出现 SQLITE_CANTOPEN（14）。现有版本区分数据库打开失败与格式校验异常。详见 SQLite 的[只读 WAL 条件](https://www.sqlite.org/wal.html#read_only_databases)和[不可变数据库参数说明](https://www.sqlite.org/uri.html)。
