# WeLink v0.2.1-dev.2 查询、统计与导出

适用于已配置的本地明文消息查询环境。以下会话、账号和消息均为虚构示例。CLI 和后台服务应使用同一版本。完整查询使用独立的 `scan` 请求，旧后台无法识别时会报错。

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

- `--talker` 是 `--in` 的别名。历史、搜索、统计和导出遇到重名会话时会要求提供准确 ID。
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

`history`、`search`、`timeline` 和 `export` 支持 `--full`（别名 `--deep`）、`--order asc|desc`、`--offset`、`--cursor`、`--all`、`--sender`、`--from-me`、`--chat-type` 和排除规则。发送者使用准确账号 ID，可重复指定。`--from-me` 需要预先将自己的账号 ID 设为环境变量 `WELINK_SELF_ID`，不会根据昵称猜测。会话类型可用逗号组合 `private`、`group`、`official_account` 和 `folded`。搜索和时间线可用 `--count-by-chat`，此时 `counts` 给出各会话命中数，`count` 是命中会话数，`total` 是命中消息数，不返回消息正文。

完整查询先筛选，再按时间戳、排序序号、会话 ID、本地 ID、分片排序。默认从最新向前，锚点上下文和 `--after-sort-seq` 默认升序。`--after-sort-seq` 和 `--before-sort-seq` 都不包含边界。旧参数 `--after` 取更早的秒，`--before` 取更新的秒。

连续翻页从第一页起使用 `--full`。用 `has_more` 判断是否继续，用 `next_cursor` 替换上一页的游标，保持命令、筛选参数及其顺序、排序方向一致。允许修改页大小。`count` 为当前页条数，`total` 包含之前页面。游标与偏移量互斥。`--all` 不能与显式页大小、偏移量或游标合用。游标和消息 ID 是本地位置编码，可能包含账号和分片标识，应与原数据同等保管。

## 时间线覆盖范围

普通 `timeline` 仍使用近期会话窗口，`meta.scope` 为 `recent_sessions`，同时提供候选上限、单会话上限、实际查询会话数和失败数。查历史区间或不活跃会话时请用 `--full`，或用可重复的 `--in` 指定会话。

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

`watch` 和 `new-messages` 在客户端输出前过滤，内部状态仍按所有会话推进。开启排除规则的 `new-messages` 不输出含全部会话 ID 的 `new_state`。规则仅对显式使用它的命令生效，监听启动时读取一次。此功能不能代替访问控制，无法清除可见消息正文中转述、引用的内容，也不会改变其他命令的输出。

## 导出与监听

```sh
welink export "项目小组" --type file --since 30d --all -f csv -o files.csv
welink export "项目小组" --all --format jsonl --privacy-file rules.json -o project.jsonl
welink export "项目小组" --all --type text --order desc -f markdown -o project.md
welink watch --jsonl --interval 1500
```

普通导出保留默认 500 条。全量导出默认从最早开始。`--all --format jsonl` 和 `--all --format csv` 每页最多返回 1000 条，逐页写出。每页会重新扫描筛选范围。CSV 使用 UTF-8 和单行表头，保留字段内的引号和换行，疑似公式的文本前加单引号。使用电子表格软件时建议把长 ID 列按文本导入。原样保留机器可读字段请用 JSONL。所有格式导出到文件时先写同目录临时文件，成功后替换目标。分页停滞、总数变化或写入失败时停止，已送入 stdout 的内容无法撤回。其余格式和其他命令的 `--all` 会在内存中保留全部匹配项。多页查询没有跨页事务快照，建议对活跃会话固定结束时间。

`watch --jsonl` 每条消息带 `"event":"message"`，每批刷新标准输出。无已有状态时从当前会话快照开始，已有状态时接着上次进度读取。为避免切断同秒记录，JSONL 批次可超过 `--limit`。默认文本和 `--json` 保留原批次格式。监听仍基于会话时间戳轮询，迟到且时间戳未前进的消息可能漏掉，重试也可能重复。需要核对历史时应使用完整查询。

## 验证范围

开发分支的独立工作流在 macOS、Windows 和 Linux 上执行编译和选定的合成数据测试。测试覆盖内存 SQLite、模拟全文索引、跨分片游标、同秒锚点、过滤、压缩消息、自动分页、文件写入失败和 JSONL 事件。没有连接真实客户端或真实账号。
