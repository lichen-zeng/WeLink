# 微令 · WeLink v0.2.0-dev.1 品牌差异

本目录用于审阅品牌变更。仓库根目录仍是旧版 WeLink，不能据此构建 v0.2.0-dev.1。本目录没有可安装程序、完整上游源码或密钥提取实现。补丁中的下载地址和包名是拟用名称，尚未发布。

## 来源

[wx-cli-again v0.6.4](https://github.com/jackwener/wx-cli-again/tree/8999a6d624404c6870294446a31f3a44f991d23c)，提交 `8999a6d624404c6870294446a31f3a44f991d23c`。本目录的 [welink.patch](welink.patch) 包含上游片段及 WeLink 的品牌修改，保留上游 [Apache-2.0 许可](LICENSE)。旧架构保存在 [legacy/v0.1](https://github.com/lichen-zeng/welink/tree/legacy/v0.1)。

## 变更范围

| 对象 | WeLink 标识 |
| --- | --- |
| 产品与命令 | 微令 · WeLink、`welink`、`welink.exe` |
| Cargo 包、二进制与 Skill | `welink` |
| 版本 | `0.2.0-dev.1` |
| 默认用户目录 | `~/.welink` |
| 后台进程标识与 Windows 命名管道 | `welink-daemon` |
| 后台模式及 npm 启动器环境变量 | `WELINK_DAEMON_MODE`、`WELINK_CLI_BINARY` |
| npm 名称 | `@lichen-zeng/welink` 及五个对应平台包，未验证命名空间所有权 |

差异覆盖普通查询命令示例、CLI 标题与提示、项目元数据、命名空间、发行文件名和 npm 名称。保留微信数据字段、参数、依赖版本和查询逻辑。未迁移密钥获取流程及相关操作说明，部分上游专属文案仍使用原名。没有将旧版功能移植到新架构。

## 验证边界

对照原始版本逐文件检查补丁的正向和反向匹配。核对 Cargo 清单、锁文件、五个平台包与发行目标。用只包含 CLI 顶层声明和 sessions 参数的临时样例验证命令名、版本、帮助和 npm 转发。完整工具构建、后台服务、数据库访问和跨平台运行尚未验证。
