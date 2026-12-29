# Windows 与 macOS 智能体接入范围

AgentHub 按客户端、地区版和 CLI 分开统计，共 **44 个来源**。原有 5 个回复入口，本轮新增 27 个实验性入口。其余 7 个仅查看本机记录，5 个仅收状态。这里统计的是代码提供的接入路径，不代表 32 个来源的所有版本或所有会话都能发送。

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

## 新增的 27 个原会话回复入口

Windows 与 macOS 共用相同的会话核对和发送逻辑。安装并登录对应客户端，打开「本机观察」，在原客户端完成一轮对话，再从 AgentHub 点开它。可回复的卡片按回车即可发送。下面 24 个来源直接使用本机记录定位会话，最后 3 个需要先配置客户端内置的事件钩子。均无需安装 AgentHub 编辑器插件。

| 来源 | 本机启动方式 | 能回复的原会话 | 程序路径变量后缀 |
| --- | --- | --- | --- |
| Gemini CLI | `gemini --acp` | 主会话的完整编号、项目标识和 `.project_root` 一致 | GEMINI |
| Qwen Code | `qwen --acp` | `projects` 目录下明确完成的主会话 | QWEN |
| Cursor | `cursor-agent acp` | 原生列表中的完整编号和项目路径匹配本机记录。只有 `agent` 命令时可指定其绝对路径 | CURSOR |
| GitHub Copilot CLI | `copilot --acp --stdio` | `session-state` 记录包含会话编号和原始项目 | COPILOT |
| [Kimi Code](https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/reference/kimi-acp.md) | `kimi acp` | 会话索引与已结束的主会话 `wire.jsonl` 一致 | KIMI |
| [CodeBuddy](https://www.codebuddy.cn/docs/cli/acp) | `codebuddy --acp` | 项目记录与会话元数据提供相同目录 | CODEBUDDY |
| [Qoder](https://docs.qoder.com/cli/acp) | `qoder --acp` | 国际版项目下的原会话 | QODER |
| [Qoder CN](https://docs.qoder.cn/cli/acp) | `qodercn --acp` | 国内版独立项目目录，不跨区恢复 | QODERCN |
| [Droid](https://docs.factory.ai/cli/droid-exec/overview) | `droid exec --output-format acp` | 带有效会话头的本地主任务 | DROID |
| Mistral Vibe | `vibe-acp` | 旧版消息文件和 `meta.json`，要求客户端仍可按相同编号恢复 | VIBE |
| Grok Build | `grok agent stdio` | `summary.json` 与主会话的更新记录匹配 | GROK |
| [Auggie](https://www.augmentcode.com/changelog/auggie-cli-0-8-0-release-notes) | `auggie --acp` | Augment Code 已结束的单工作区主会话，需保留完整快照 | AUGGIE |
| [Kilo Code](https://github.com/Kilo-Org/kilocode) | `kilo acp` | 默认 `kilo.db` 中已完成的本地单目录主会话，排除远程工作区、压缩中与待处理输入 | KILO |
| [MiniMax Code](https://github.com/MiniMax-AI/minimax-code) | `mcode acp` | 本机 v2 会话目录、清单和运行索引一致，要求空闲、可见的根会话 | MCODE |
| MiMo Code | `mimo acp` | 数据库内未归档、未回滚的主任务，最新主智能体消息已正常结束 | MIMO |
| DeepSeek Harness | `dsh --profile acp` | 有持久化记录且 ACP 能恢复的主会话 | DSH |
| CodeWhale | `codewhale serve --acp` | 文件名和完整 UUID 一致的本地会话 | CODEWHALE |
| Hermes | `hermes acp` | 当前配置下原本通过 ACP 建立的会话，需确认最后一轮已结束 | HERMES |
| [Goose](https://goose-docs.ai/docs/guides/logs/) | `goose acp` | 当前配置的 `sessions.db` 中可核对的用户或 ACP 主会话 | GOOSE |
| Cline CLI | `cline --acp` | v1 的 `sessions/<id>/<id>.messages.json` 与同目录清单匹配。旧版编辑器任务只读 | CLINE |
| Oh My Pi | `omp acp` | 原会话文件名和会话头一致 | OMP |
| Gajae Code | `gjc acp` | 可核对编号和最新目录的本机主分支 | GJC |
| Pi | `pi --mode rpc` | 原路径、会话编号和空闲状态一致，仅文本，不启用工具及扩展 | PI |
| Step Code | `step --mode rpc` | 同上，使用独立配置目录和自己的会话文件 | STEP |
| [TRAE CLI](https://docs.trae.cn/cli_agent-client-protocol) | `traecli acp serve` | 开启 `traecli` 钩子，收到 Stop 后核对原生列表 | TRAECLI |
| [Kiro CLI](https://kiro.dev/docs/cli/acp/) | `kiro-cli acp --agent-engine=v3 --workspace-trust=untrusted` | 开启 `kiro` 钩子，需要支持工作区信任选项的 3.9+ 版本和匹配的 V3 会话 | KIRO |
| Devin CLI | `devin acp` | 开启 `devin` 钩子，需当前版本可列出并恢复对应的本地编号 | DEVIN |

### 发送前会检查什么

- 客户端从 PATH 和常用安装目录发现。可把 `AGENTHUB_` 加上表格最后一列指定程序绝对路径，例如 `AGENTHUB_GEMINI`。Windows 支持原生 exe 和能通过 Node 启动的兼容 JS 入口，不执行 cmd 或 PowerShell 包装脚本。程序和原会话需使用同一用户配置。
- 只查看记录不会启动这些运行程序。提交时核对最新记录、原会话编号和工作目录。[ACP](https://agentclientprotocol.com/protocol/session-setup) 客户端声明支持列举时，必须找到精确匹配。部分只支持加载的版本可凭完整本机记录调用 `session/load`。Pi 和 Step Code 另核对运行程序返回的实际文件。历史回放不触发通知或审批。
- 这批入口只对已结束、可以核验的会话开放。客户端不支持恢复、原任务忙碌、目录不匹配或本机记录已变时停止。不会改写第三方数据库、自动新建替代会话、调用最近会话或模拟键盘。网络断开后交付结果可能未知，请在原端确认后再操作。
- 发送会启动原程序，按其当前账号、模型和权限运行，可能执行项目配置、调用工具或消耗额度。只在信任的项目使用。可交互的 ACP 请求沿用原有的单次审批和问答流程。一个项目可能同时存在多个会话，原窗口不一定实时刷新，避免两边同时发送。
- 这些适配使用离线记录和模拟协议测试。真实客户端可能限制版本、平台、登录方式和可恢复会话范围，尤其是编辑器与命令行之间。钩子本身只发送状态，不能返回审批决定。

## 查看本机记录

开启「本机观察」后，在对应客户端发起一次对话，等它将记录写入本机，再打开 AgentHub 会话列表。下表是本机读取范围。**WorkBuddy、WorkBuddy AI、OpenClaw、Raft、Cindy、Roo Code、Amp** 目前仅供查看。已有记录无法确认当前可写目标时也只显示对话。

| 来源 | 可读取的本机格式及限制 |
| --- | --- |
| Kilo Code | `~/.local/share/kilo/kilo.db`，支持 XDG 数据目录，跳过自定义 `KILO_DB` |
| MiniMax Code | `~/.minimax/v2/sessions` 的消息与 `sqlite/runtime-state.sqlite` 索引 |
| Auggie | `~/.augment/sessions` 中以完整会话编号命名的 JSON 快照，支持 `AUGMENT_HOME` |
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

本机记录按近 7 天筛选。MiMo Code 和 Kilo Code 数据库各最多展示 12 条会话。文件扫描每个来源最多选 6 个文件，合计最多 32 个。Hermes 数据库另取最多 6 条会话。单个文件超过 4 MiB 时，只尝试读取兼容 JSONL 的近期片段，要求完整文件的来源会跳过。客户端没有保存记录、改变了格式或使用未识别的自定义目录时，列表可能为空。日志中的 Token 计数可能只覆盖部分消息，不能据此判断套餐余量。

接入方式参考 [Magpie 的会话读取说明](https://github.com/yetone/magpie/blob/main/docs/subsystems/gateway-sessions.md)、[Vibe Island](https://vibeisland.app/) 与 [CodeIsland](https://github.com/wxtsky/CodeIsland) 的客户端清单。各项目的统计口径、接入条件和可写操作不同。

## 通过内置钩子接收状态

按[免插件钩子设置与移除](agent-hooks.md)选择需要的客户端，先预览配置，确认后应用并重启客户端。钩子仅接收配置生效后的事件，不提取对话正文或用量。收到待处理提醒后，请在原窗口处理。TRAE 国际版、TRAE 国内版、QoderWork、QwenWork 和 iFlow CLI 目前只接收状态。其余三款 CLI 的原会话回复由上表的独立连接处理。

| 来源 | 提交与停止事件 | 待处理提醒 |
| --- | --- | --- |
| TRAE 国际版、TRAE 国内版 | 支持 | 权限、提问、文档审阅、浏览器交互 |
| TRAE CLI 2.x、Kiro CLI 3.4+、QoderWork、QwenWork | 支持 | 权限 |
| Devin CLI、iFlow CLI | 支持 | 无 |

停止事件表示客户端到达停止检查点，后续仍可能继续执行。各版本实际写入的记录和触发的事件会有差异，尚未逐一在两个系统上实机验证。

## 订阅用量

用量页按周期显示已用和剩余百分比。空闲悬浮条优先显示有读数的账号，最多六个。Windows 的扩展账号在「查看用量」中，macOS 直接列在用量页。悬浮条的用量数字可以在设置里关闭。只有剩余次数时显示次数，会话 Tokens 和费用单独统计。

Codex、Claude Code、ZCode 和 Antigravity 有独立读取路径。ZCode 可在桌面端打开套餐后刷新，Antigravity 可在登录 agy 后点刷新或配置状态行。开启本机观察后，Codex 和 Claude Code 缺少原生读数时，以及其他 40 个来源，可从本地 Magpie 兼容缓存补充。刷新全部会重新读取缓存。客户端已登录不保证存在缓存，AgentHub 不会为这些扩展来源自动登录或查询厂商。

文件位于 `$XDG_CONFIG_HOME/magpie/quotas.json`，默认 `~/.config/magpie/quotas.json`。下例为字段示意，at 应由数据源写入实际采集时间。

```json
{"cursor/local":{"at":"2025-01-01T00:00:00Z","quota":{"provider":"cursor","windows":[{"name":"Monthly","amount":30,"limit":120}]}}}
```

扩展来源标识按 AgentHub 名称转小写并把空格换成短横线，另接受 copilot、github-copilot、gemini、kimi、qwen 和 kiro。完整映射见 [subscriptions.rs](../src/usage/subscriptions.rs)。used 表示已用百分比，缺少时采用 amount 除以 limit。仅采纳十分钟内、未重置且可唯一匹配的账号套餐。同源多账号、同周期冲突、无限额度、模型子额度和钱包余额不作为套餐百分比。上述兼容格式不保证每家厂商都提供对应数据。用量读取不会授予会话发送、回答或审批权限。
