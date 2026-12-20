# WeLink v0.2.1-dev.4 查询、统计与导出

适用于已配置的本地明文消息查询环境。以下会话、账号和消息均为虚构示例。CLI 和后台服务应使用同一版本。历史、时间线、搜索、统计和导出共用 `scan` 请求。

## dev.4 的查询约定

切换版本后先执行 `welink daemon stop`，再从第一页发起查询。新命令不保留旧别名。运行 `welink sessions` 列出近期会话，用 `welink contacts -q "项目" --chat-type group --json` 查找群聊 ID。显示名、昵称或备注无法唯一定位时，请使用结果中的 `username`。

```sh
welink search "预算" "审批" --match all --in "项目小组" --type file,quote --json
welink history "项目小组" --keyword "预算" --keyword "报价" --fields message_id,time,sender,content,file --json
welink timeline --since 7d --type link --type forward --json
welink stats --since 30d --with-meta --json
welink export "项目小组" --all -f jsonl --fields timestamp,sender_username,content -o project.jsonl
```

- 多个关键词默认匹配任意一个。`--match all` 要求同一条消息命中全部关键词。可重复指定 `--type` 或用逗号分隔，命中任意类型即可。`matched_in` 数组标识索引（`index`）、可见正文（`content`），或仅在原始内容中命中的关键词（`raw`）。索引命中不保证能在显示文本中找到该词。
- `--fields` 只选取消息字段，保留查询结果外层的分页与范围信息。可用于历史、搜索、时间线以及 JSON、JSONL、YAML 导出，不能配合 `--count-by-chat`。需要定位上下文时请保留 `message_id`。
- 文件可包含 `file.name`、`extension` 和 `size_bytes`。引用可包含 `quote.sender`、`server_id` 和 `content`。缺失信息可能为空。合并转发的 `forward.items` 保留首层最多 10 条，`parsed_count` 表示解析出的条数，`truncated` 表示摘要是否截断。
- 在 `stats --with-meta` 的结果中，若命中了应用消息，可用 `by_appmsg_type` 查看子类型分布。`by_type` 仍按主类型计数。
- 快速搜索指定会话时比较 `meta.sessions_requested` 和 `meta.sessions_covered`。近期时间线可查看 `meta.session_cap_reached`。若范围不完整，请用 `--full` 复查普通消息。朋友圈使用 `moments feed`、`moments search` 和 `moments notifications`。前两者解析最多 5 万条候选记录，达到上限且仍有候选时标记 `meta.partial` 和 `meta.scan_limit_reached`，省略总数。

### 如何判断结果是否完整

| 查询情况 | 如何处理 |
|---|---|
| 成功，`count` 为 0 | 结果数组为空。先核对查询范围、筛选条件和 `meta.partial` |
| 成功，`meta.partial` 为真 | 结果可能不完整。检查会话窗口、索引覆盖、未覆盖分片或数据延迟的提示 |
| 非零退出 | 先处理会话歧义、参数错误、无效锚点或读取失败。不要把失败解释为空结果 |

`meta.partial` 表示已发现的覆盖问题。即使它为假，查询范围仍受数据源和筛选条件限制。索引搜索匹配索引文本，完整搜索匹配原始内容和显示文本，命中集合可能不同。

`history`、`timeline`、`search`、`new-messages` 和 `watch --jsonl` 中，来自同一条普通消息记录的 `message_id` 一致。索引结果无法确定消息分片，`message_id`、`server_id` 均为 `null`。缺失的 `sort_seq` 或发送者 ID 也返回 `null`。选择 `--fields` 不改变查询来源、排序、总数或游标，指定但不可用的字段返回 `null`。

## dev.2 的取舍

本轮对照五个 GitHub 项目的实现。下表链接固定到调研时阅读的提交。

| 参考实现 | dev.1 的情况 | dev.2 的选择 |
|---|---|---|
| [wx-cli 的相对时间](https://github.com/pandorafuture/wx-cli/blob/6da4a37873186155ca1f20aeffbb3a54ff9e157c/crates/wx-cli/src/timespec.rs#L40-L129)和[按会话计数](https://github.com/pandorafuture/wx-cli/blob/6da4a37873186155ca1f20aeffbb3a54ff9e157c/crates/wx-cli/src/search_core.rs#L51-L83) | 已有按会话计数，日期参数只能用本地绝对时间 | 增加相对时间和时区输入，游标记住首屏的时间基准 |
| [wxq 的应用消息解析](https://github.com/vpcoderli/wxq/blob/ace5cc7cb7cccfd491bb90ec9eff298a08cf1afd/src/wxq/services/message_parser.py#L105-L133) | 文件和链接都按类型 49 匹配 | 优先识别外层消息类型，正文缺失时用已知的高位子类型 |
| [wechat-cli 的单会话统计](https://github.com/huohuoer/wechat-cli/blob/a3789232d4f79bf0b30634d9dadbce71e4acd601/wechat_cli/core/messages.py#L714-L791) | 已有类型、发送者和小时分布，但独立统计路径缺少查询筛选条件 | 删除重复的统计 SQL，复用完整查询中的筛选、时间边界和排除规则 |
| [WeFlow 的活动分布](https://github.com/hicccc77/WeFlow/blob/a7eebb3848fd22601bd3b0188103554679a48df2/apps/desktop/src/main/analysis-wire.ts#L69-L107) | 缺少跨会话日期趋势 | 输出日、周、月趋势和活跃天数。由调用方决定呈现方式 |
| [chatlog-session 的 CSV 格式](https://github.com/xlight/chatlog-session/blob/bd248cf0c39e80ab72d3aea8272115d480573637/src/utils/message-format.ts#L83-L119) | JSONL 已支持逐页写出，缺少表格格式 | 在同一分页流程中增加 CSV，所有文件格式共享失败保护 |

`stats` 的请求结构和分页游标已更新。使用同一版本的 CLI 和后台。从 dev.1 切换后请从第一页重新查询。已有的快速索引与近期时间线仍用于低延迟查询。需要核对覆盖范围时使用 `--full`。

## 跨会话统计

```sh
welink stats --since 30d --bucket week --top 5 --json
welink stats "项目小组" --since yesterday --until yesterday --json
welink stats --in "项目小组" --in "财务组" --keyword "预算" --type file --privacy-file rules.json --json
welink search "预算" --in "项目小组" --in "财务组" --type file --privacy-file rules.json --count-by-chat --json
```

`stats` 默认检查全部可见普通消息会话。可传单个会话，或用重复的 `--in` 限定多个会话。最后两条示例在同一数据集上的 `total` 应相等。统计只输出聚合数据，不输出消息正文。会话名、账号 ID 和昵称仍可能出现。

- `total`、`chat_count` 和 `sender_count` 分别统计匹配的消息数、会话数、可识别发送者数。身份缺失的消息另计入 `unknown_sender_count`。排行榜按账号 ID 区分同名人员。`--top` 只影响两个排行榜，范围 1–1000，默认 10。
- `--bucket day|week|month` 控制 `trend`。只输出有命中的日期或周期，按时间升序。周为 ISO 周，周一开始，跨年时周所属年份可能与日期年份不同。
- `by_hour` 为本地 0–23 时，`by_weekday` 为周一至周日的 1–7，均保留零值。`active_days`、`longest_streak_days` 依照本地自然日计算。`first_timestamp` 和 `last_timestamp` 为 Unix 秒，空结果为 null。`by_type` 按消息主类型汇总。

## 时间与消息类型

时间范围包含两个端点。可使用本地日期、本地日期时间、带偏移量的 RFC3339（如 `2026-12-01T09:00:00+08:00`）、Unix 秒、`today`、`yesterday` 或正整数加 `s/m/h/d/w`。`--since 7d` 表示向前 168 小时，`--since today` 表示本地当天零点起。只查昨天时起止都填 `yesterday`。相对时间会在首次查询时计算，后续使用同一条件及游标时沿用该基准。完整查询的 `meta.since` 和 `meta.until` 给出实际秒数边界。

`--type file`、`link`、`quote`、`forward`、`miniprogram` 分别筛选文件、链接、引用、合并转发和小程序。返回字段 `appmsg_type_id` 可用于下一次筛选。要查整个应用消息类别，请用 `--type appmsg` 或 `--type 49`。数字始终表示主类型。子类型不明的记录保留在大类中。消息类型筛选、相对时间查询、统计和导出会使用完整查询，扫描范围大时可能较慢。


## 从关键词找到上下文

```sh
welink search "预算" --in "项目小组" --in "财务组" --full --json
welink history "项目小组" --around-id "上一步返回的message_id" --context 4 --json
welink history "项目小组" --around-sort-seq 12345 --context 0 --json
welink history "项目小组" --around-server-id 9007199254740993 --context 2 --json
```

- 历史、搜索、统计和导出遇到重名会话时会要求提供准确 ID。
- 默认快速搜索优先查全文索引。索引结果提供 `local_id`、`sort_seq`、`sender_username`。按序号或服务器 ID 定位要求会话内唯一，遇到重复时可从 `--full` 结果中选择 `message_id`。
- `--context` 是每侧的匹配条数，默认 10，上限 10000，0 表示只看锚点。结果用 `is_anchor` 标出原消息。时间、类型和排除条件也作用于锚点。未命中时返回错误。
- 完整查询返回的 `server_id` 为十进制字符串或 null，避免大整数在 JavaScript 中失真。缺少序号或服务器 ID 列时，相应的定位方式会报错。

## 筛选、统计与翻页

```sh
welink search "预算" --sender wxid_a --chat-type group --type text --count-by-chat --json
welink search "预算" --from-me --since 2026-01-01 --order asc --limit 25 --json
welink history "项目小组" --after-sort-seq 12345 --before-sort-seq 12500 --json
welink timeline --full --since 2026-01-01 --until 2026-01-31 --order asc --limit 50 --json
welink timeline --full --since 2026-01-01 --until 2026-01-31 --order asc --limit 50 --cursor "上一页的next_cursor" --json
```

`history`、`search`、`timeline` 和 `export` 支持 `--full`、`--order asc|desc`、`--offset`、`--cursor`、`--all`、`--sender`、`--from-me`、`--chat-type` 和排除规则。发送者使用准确账号 ID，可重复指定。`--from-me` 需要预先将自己的账号 ID 设为环境变量 `WELINK_SELF_ID`，不会根据昵称猜测。会话类型可用逗号组合 `private`、`group`、`official` 和 `folded`。搜索和时间线可用 `--count-by-chat`，此时 `counts` 给出各会话命中数，`count` 是命中会话数，`total` 是命中消息数，不返回消息正文。

普通消息查询按时间戳、排序序号、会话 ID、本地 ID、分片排序。索引没有分片位置，按前四项排序。默认从最新向前，锚点上下文和 `--after-sort-seq` 默认升序。`--after-sort-seq` 和 `--before-sort-seq` 都不包含边界。`history` 的 `--older-than` 和 `--newer-than` 分别取严格早于、晚于给定秒的记录。`timeline` 可用 `--older-than`。同一秒有多条消息时请使用游标翻页。

连续翻页从第一页起使用 `--full`。用 `has_more` 判断是否继续，用 `next_cursor` 替换上一页的游标，保持命令、筛选参数及其顺序、排序方向一致。允许修改页大小。`count` 为当前页条数，`total` 包含之前页面。游标与偏移量互斥。`--all` 不能与显式页大小、偏移量或游标合用。游标和消息 ID 是本地位置编码，可能包含账号和分片标识，应与原数据同等保管。

## 时间线覆盖范围

普通 `timeline` 的 `meta.scope` 为 `recent_sessions`。候选会话数上限为请求条数的两倍，最少 8 个，最多 48 个。单个会话可填满整页。只有发现额外候选会话时才设置 `meta.session_cap_reached=true` 并提示结果受限。近期窗口不返回全局总数和游标。

连续翻页时，从第一页开始使用 `timeline --full`。显式 `--offset`（含 0）、`--in` 或指定排序等条件会启用完整查询。每次都保持相同的起止时间和筛选条件。下面两次查询在固定数据集上依次返回两页，单一会话足够活跃时也能填满两页。

```sh
welink timeline --offset 0 -n 50 --json
welink timeline --offset 50 -n 50 --json
```

完整查询检查所有已知普通消息分片，按消息表匹配，搜索同时检查解压后的原始内容及格式化文本。新增筛选、排序、定位或聚合选项也会启用这条路径。它可能比索引查询慢。请查看 `meta.shards_scanned`、`shards_hit`、`sessions_scanned`、`unknown_shards` 和 `unidentified_tables`。未知分片、独立的公众号推送库、朋友圈和媒体文件不在覆盖范围内。无法解析的会话用表名标识，类型为 `unknown`。无法打开已知分片时完整查询会报错。

## 排除规则

```sh
welink search "预算" --exclude-chat wxid_b --exclude-sender wxid_c --json
welink timeline --privacy-file rules.json --count-by-chat --json
welink watch --jsonl --privacy-file rules.json
```

`rules.json` 示例

```json
{
  "exclude_chat": ["wxid_b", "other@chatroom"],
  "exclude_sender": ["wxid_c"],
  "exclude_members": {"project@chatroom": ["wxid_d"]}
}
```

文件和命令行排除项合并。传入的 ID 必须准确，拼写错误的字段、空 ID 或无法读取的文件会让命令失败。有发送者排除规则的范围内，身份不明的消息也会被过滤。历史、搜索、时间线、统计和导出都在统计和分页之前应用规则。

`watch` 和 `new-messages` 在客户端输出前过滤，内部状态仍按所有会话推进。`new-messages` 不输出内部进度表。开启排除规则后省略引用和合并转发的结构化详情。规则仅对显式使用它的命令生效，监听启动时读取一次。此功能不能代替访问控制，无法清除可见消息正文中转述、引用的内容，也不会改变其他命令的输出。

## 导出与监听

```sh
welink export "项目小组" --type file --since 30d --all -f csv -o files.csv
welink export "项目小组" --all --format jsonl --privacy-file rules.json -o project.jsonl
welink export "项目小组" --all --type text --order desc -f markdown -o project.md
welink watch --jsonl --interval-ms 1500
```

普通导出保留默认 500 条。全量导出默认从最早开始。`--all --format jsonl` 和 `--all --format csv` 每页最多返回 1000 条，逐页写出。普通单会话分页按时间和游标缩小读取范围。带复杂筛选的查询仍可能逐页扫描筛选范围。CSV 使用 UTF-8 和单行表头，保留字段内的引号和换行，疑似公式的文本前加单引号。使用电子表格软件时建议把长 ID 列按文本导入。原样保留机器可读字段请用 JSONL。所有格式导出到文件时先写同目录临时文件，成功后替换目标。分页停滞、总数变化或写入失败时停止，已送入 stdout 的内容无法撤回。其余格式和其他命令的 `--all` 会在内存中保留全部匹配项。多页查询没有跨页事务快照，建议对活跃会话固定结束时间。

`new-messages` 首次检查最近 24 小时，后续按会话进度增量读取。`has_more` 为真时继续读取，`meta.pending_sessions` 表示读完当前可见批次后，消息时间仍落后于会话快照的会话数。`watch` 单独记录进度，存在待查询的会话时即使没有检测到新写入也会重试。两条命令均在成功输出后保存进度。进度文件损坏时会报错并保留原文件。

`watch --jsonl` 每条消息带 `"event":"message"`，每批刷新标准输出。无已有状态时从当前会话快照开始，已有状态时接着上次进度读取。为避免切断同秒记录，所有增量批次可超过 `--limit`。默认文本和 `--json` 保留原批次格式。监听仍基于会话时间戳轮询，迟到且时间戳未前进的消息可能漏掉，重试也可能重复。需要核对历史时应使用完整查询。

## 验证范围

开发分支的独立工作流在 macOS、Windows 和 Linux 上执行编译和选定的合成数据测试。测试覆盖内存 SQLite、模拟全文索引、单会话连续分页、跨分片同秒排序、字段选择、消息定位、空结果与失败、覆盖范围提示、增量和历史 ID 一致性、过滤、压缩消息、导出失败保护和 JSONL 事件。没有连接真实客户端或真实账号。
