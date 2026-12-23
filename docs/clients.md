# Windows 与 macOS 智能体接入范围

AgentHub 按客户端和版本区分 **40 个来源**。其中 5 个可在满足条件时回复原会话，27 个只读本机记录，8 个通过可选钩子报告状态。地区版、桌面版和命令行版仅在表中单独列出时分别计数。

## 在弹窗中回复

退出演示，开启「本机观察」，从「全部」打开目标对话。能否发送取决于原客户端提供的权限、会话标识和当前回合。看到「复制」时，仍需回原窗口粘贴并发送。

| 来源 | 继续已有对话 | 运行中或等待确认时 |
| --- | --- | --- |
| [Codex](codex-external.md) | 优先使用桌面端附带的运行程序，核对原线程后发送 | 共享连接可用时向当前回合追加，否则视情况排队。实时问答和审批需要兼容的控制通道或钩子 |
| [Claude Code](claude.md) | 通过已登录的 Claude Code CLI 按会话编号和目录恢复 | 可排队。原窗口的实时问答和部分审批需配置同步钩子 |
| [ZCode](zcode-interactions.md) | 直接发送至空闲任务需启用即时回复扩展并授权该任务 | 启用免插件接入后，在原任务发送 `/reload`。可答题、单次审批及暂存一条补充，在本轮停止时交给客户端 |
| [Antigravity](signals.md#antigravity-会话来源) | App 需连接 Sidecar 扩展。CLI 需支持 `agy acp` 恢复已结束的会话。独立 IDE 仅可回看 | App 由宿主决定是否排队。可选接入[命令复核与问答](antigravity-review.md) |
| [OpenCode](https://opencode.ai/docs/cli/acp/) | 读取本机 `opencode.db`。有可用的 `opencode acp` 时可恢复已完成的单目录主会话 | 原窗口正在运行时不追加。由 AgentHub 恢复的连接可处理兼容的交互请求和后续消息 |

### OpenCode 免插件回复

AgentHub 会在 PATH、常用安装目录和 `~/.opencode/bin` 查找可执行程序，也可通过 `AGENTHUB_OPENCODE` 指定已登录的官方程序绝对路径。Windows 需指向原生 `.exe`。仅观察记录不会启动它。发送时通过标准输入连接原客户端，要求其列出并恢复同一编号和目录，不会自动新建、分叉或直接写入数据库。若最新消息已改变、任务未结束、存在子会话标记、使用额外工作目录或版本无法验证目标，请回原端处理。发送可能消耗账户额度。

## 只读本机记录

开启「本机观察」后，在对应客户端发起一次对话，等它将记录写入本机，再打开 AgentHub 会话列表。下列来源无需加装 AgentHub 插件。详情只显示能从兼容记录中提取的消息。提问、审批和续聊仍在原客户端进行。

| 来源 | 可读取的本机格式及限制 |
| --- | --- |
| MiMo Code | 本机 `mimocode.db`，读取主智能体的消息，支持 `MIMOCODE_HOME` |
| Gajae Code | 读取 `~/.gjc/agent/sessions` 的主分支记录。迁移后同一编号优先使用 v2 目录 |
| CodeWhale（原 DeepSeek TUI） | 本机 JSON 会话。相同文件名优先使用 `.codewhale`，兼容旧目录 `.deepseek` |
| Gemini CLI、Qwen Code | Gemini 的 JSON 或 JSONL 会话，Qwen 项目中的 JSONL 聊天记录 |
| Cursor、GitHub Copilot CLI | Cursor 的 `agent-transcripts` JSONL、Copilot CLI 的 `events.jsonl`。仅保存在编辑器专用数据库中的对话不在此列 |
| CodeBuddy、WorkBuddy、WorkBuddy AI | 项目目录中的 JSONL 主会话 |
| Pi、Oh My Pi、OpenClaw、Step Code、Raft、Cindy | 使用 Pi 兼容格式的本机 JSONL 会话 |
| Qoder、Qoder CN、Droid | 兼容的 JSONL 主会话。Droid 需可核对的会话头 |
| Kimi Code、Grok Build | Kimi Code CLI 与桌面端共用的 `context.jsonl` 或 `wire.jsonl`，Grok 的 `updates.jsonl` |
| Cline、Roo Code | 经典任务文件 `api_conversation_history.json`，包括受支持编辑器的扩展存储目录 |
| Amp、Mistral Vibe | Amp 本地 `T-*.json` 和 Vibe 旧版 `messages.jsonl`。云端专有会话及 Vibe Unified 日志不支持 |
| DeepSeek Harness | 读取最新一代主会话的 JSONL 和默认的 Zstandard 多帧日志，支持 `DSH_HOME`。只读校验通过、解压后不超过 4 MiB 的完整记录 |
| Hermes | 默认目录和具名配置中的 `state.db`，优先读取近期主会话 |

只读来源按近 7 天筛选。MiMo Code 数据库最多展示 12 条会话。文件扫描每个来源最多选 6 个文件，合计最多 32 个。Hermes 数据库另取最多 6 条会话。单个文件超过 4 MiB 时，只尝试读取兼容 JSONL 的近期片段，要求完整文件的来源会跳过。客户端没有保存记录、改变了格式或使用未识别的自定义目录时，列表可能为空。日志中的 Token 计数可能只覆盖部分消息，不能据此判断套餐余量。

接入方式参考 [Magpie 的会话读取说明](https://github.com/yetone/magpie/blob/main/docs/subsystems/gateway-sessions.md)、[Vibe Island](https://vibeisland.app/) 与 [CodeIsland](https://github.com/wxtsky/CodeIsland) 的客户端清单。各项目的统计口径、接入条件和可写操作不同。

## 仅接收状态

按[免插件钩子设置与移除](agent-hooks.md)选择需要的客户端，先预览配置，确认后应用并重启客户端。钩子仅接收配置生效后的事件，不提取对话正文或用量。收到待处理提醒后，请在原窗口处理。

| 来源 | 提交与停止事件 | 待处理提醒 |
| --- | --- | --- |
| TRAE 国际版、TRAE 国内版 | 支持 | 权限、提问、文档审阅、浏览器交互 |
| TRAE CLI 2.x、Kiro CLI 3.4+、QoderWork、QwenWork | 支持 | 权限 |
| Devin CLI、iFlow CLI | 支持 | 无 |

停止事件表示客户端到达停止检查点，后续仍可能继续执行。各版本实际写入的记录和触发的事件会有差异，尚未逐一在两个系统上实机验证。
