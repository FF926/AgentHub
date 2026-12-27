# 44 个智能体来源的状态与交互验证

2026-12-27 在 Windows 上使用本地构建的 AgentHub 验证。**32 个来源在满足条件时可以回复，7 个仅能查看历史，5 个仅接收状态。** 各入口的安装方式和限制见[客户端接入说明](clients.md)。

Windows 本机运行了 AgentHub、标准输入输出桥接、命名管道和 Codex 本地控制套接字。另用已安装的官方 Codex CLI、临时用户目录和本机模拟模型验证了托管和共享服务两种接入，见[接入和复跑说明](codex-external.md)。GitHub Actions 上的 Apple Silicon 运行了 [Mac 原生状态自检](../macos/IslandChecks.swift)，同样覆盖 44 个来源各 7 种状态。测试数据均为合成数据，未向用户会话发送消息，未验证线上账户、付费额度或所有第三方客户端的真实版本兼容性。

## 如何读结果

- **界面状态**　[模型测试](../tests/agent_state_matrix.rs)对每个来源分别输入空闲、运行、提问、审批、完成、错误、过期七种状态，共 308 组。验证列表筛选、悬浮条显示、只读禁写、隐藏失效记录。另对每个来源验证完成提醒去重、断开清除未读、重连不重播，以及旧请求失效。全部通过。这里验证 Windows 界面数据模型，各客户端实际能提供的状态见下表。
- **本机迹象**　只检查命令、安装程序、系统应用包、卸载项和预期目录是否存在。“目录”可能是旧配置或共用目录。“未发现”表示常规位置未查到。即使能找到程序，也不能据此判断已登录、已启用钩子或当前会话可写。
- **通过范围**　以下每行均已通过对应的隔离测试。操作结果只在隔离环境中核对。出现空白、版本差异或缺少授权时，不能按本表推定真实端可操作。

## 主要客户端

| 来源 | 本机迹象 | 已通过的场景与操作限制 |
| --- | --- | --- |
| Codex | App 包、codex 命令 | 分段日志、冲突与子线程过滤、双配额窗口、历史分页。运行中追加、连续同文输入、回显先到、失败回滚、错回执拒绝。官方 CLI 验证了普通问卷延迟接入、原端同步和重复拦截。只有异步通知时显示问题与选项，保留原端入口，禁止代答。另测待处理恢复、过期与重复过滤。Hook 可允许、拒绝、交还原端，禁止跳过。 |
| Claude Code | 目录 | 同目录同标题双会话按 UUID 恢复，两个问题的选项和自填、多行追问、重复提交、禁止跳过、错会话拒绝，不新建或分叉。真实 CLI 登录与原窗口同步未测。 |
| ZCode | App 程序 | SQLite 和 WAL 更新、免插件提问及审批、取消与重复处理。模拟扩展验证单次授权、断开重连、旧回调失效。模拟 ACP 与 Antigravity 并发时保持请求隔离。 |
| Antigravity | App、IDE、agy 命令 | App 模拟 Sidecar 安装、备份、卸载、只投递一次。CLI 恢复覆盖分页、两轮、历史合并、重放过滤和忙碌等 10 例。独立 IDE 仅回看。并发审批、跳过、撤销以及配额报告已测。 |
| OpenCode | 目录 | SQLite 记录与 ACP 原会话恢复共 4 例，覆盖匹配、错误目录、发送前新回合和子会话。重复请求被拦截。 |

Antigravity CLI、OpenCode 与下列 25 个 ACP 入口在外部续聊结束时关闭本轮的子进程。测试会检查模拟进程已经退出。Antigravity CLI 还会在同一张卡片连续发送两轮，检查第二轮重新核对并恢复同一会话，历史无重复。

## 25 个 ACP 原会话入口

[恢复测试](../scripts/verify-native-resume.py)逐个启动模拟客户端，核对可执行参数、会话编号和工作目录。每个入口都验证以下五种情况，共 125 例。Qwen Code 额外 4 例，合计 **129 例通过**。

1. 完成后恢复原会话，拒绝一次高风险审批，允许一次普通审批，回答表单，接收新回复并读取历史。每次操作均验证重复提交遭拒，底层只收到一条消息。
2. 返回其他会话编号时停止发送。
3. 客户端忙碌时停止发送。
4. 客户端正在等待其他输入时停止发送。
5. 握手断开后显示核验失败，不回退到新会话。

表中的 load 和 resume 是本次模拟端声明的恢复方式。需要钩子的三个入口还验证了启动、停止、同名隔离、子任务过滤和重复事件。钩子只传状态，停止后另行核验原会话。

| 来源 | 本机迹象 | 本次验证的恢复方式与输入 |
| --- | --- | --- |
| Gemini CLI | 目录，另有 Gemini 网页应用 | load，无列表，核对项目根与完整编号 |
| Qwen Code | 目录 | resume，另测列表缺失、目录不符、无恢复能力、发送前记录变化 |
| CodeBuddy | 目录 | load，项目消息记录 |
| TRAE CLI | 未发现 | resume，钩子，权限请求须在原端确认 |
| Kiro CLI | 目录 | resume，钩子，权限请求须在原端确认 |
| Devin CLI | 未发现 | load，钩子，无权限提醒 |
| Cursor | 目录 | load，原生列表与项目路径 |
| Copilot CLI | 目录 | resume，项目启动事件 |
| Kimi Code | 未发现 | resume，索引与主会话记录 |
| Mistral Vibe | 目录 | resume，元数据与消息记录 |
| Cline | 目录 | resume，主会话完成记录 |
| Qoder | 目录 | resume，国际版项目记录 |
| Qoder CN | 未发现 | resume，国内版项目记录 |
| CodeWhale | 未发现 | resume，工作区与消息记录 |
| Droid | 目录 | resume，启动与结束事件 |
| Oh My Pi | 未发现 | resume，当前分支消息 |
| Gajae Code | 未发现 | resume，v2 主分支消息 |
| DeepSeek Harness | 目录 | resume，主会话完成事件 |
| Grok Build | 未发现 | resume，摘要与结束事件 |
| Kilo Code | 未发现 | resume，带前缀的 SQLite 会话编号 |
| Auggie | 目录 | load，已完成的工作区快照 |
| MiniMax Code | 未发现 | resume，SQLite 索引与本地记录 |
| MiMo Code | 未发现 | resume，SQLite 主会话 |
| Goose | 未发现 | resume，Windows 当前配置数据库 |
| Hermes | 未发现 | resume，Windows 当前配置数据库，旧目录另测只读 |

## 2 个 RPC 原会话入口

[RPC 测试](../scripts/verify-pi-rpc.py)每个入口 7 例，合计 **14 例通过**。恢复使用禁用工具与扩展的参数，未对真实工具授权。

| 来源 | 本机迹象 | 已通过的场景 |
| --- | --- | --- |
| Pi | 目录 | 正常回复、编号错误、文件错误、流式忙碌、已有排队消息、记录变更、断开。禁止重复，过滤思考内容。 |
| Step Code | 未发现 | 同上，另核对独立的配置目录和启动参数。 |

## 7 个只读入口和 5 个状态入口

[只读与钩子测试](../scripts/verify-agent-matrix.py)使用相同的会话编号和项目名，逐项验证会话没有串联。所有只读入口均检查运行、完成、读取历史、关闭观察后清除、重新观察后恢复。全部入口均拒绝发送和审批。8 个钩子含上表的 TRAE CLI、Kiro CLI、Devin CLI，均检查子任务、未知事件和重复停止。停止只表示到达客户端停止检查点。

| 来源 | 本机迹象 | 额外状态或限制 |
| --- | --- | --- |
| WorkBuddy | 仅发现分享组件 | 国内版消息，只读 |
| WorkBuddy AI | 未发现 | 独立目录消息，只读 |
| OpenClaw | 未发现 | 错误、中止回到空闲、恢复完成、隐藏思考内容 |
| Raft | 未发现 | 错误、中止回到空闲、恢复完成、隐藏思考内容 |
| Cindy | 未发现 | 错误、中止回到空闲、恢复完成、隐藏思考内容 |
| Roo Code | 未发现 | 编辑器扩展任务历史，只读 |
| Amp | 未发现 | 错误、取消回到空闲、恢复完成 |
| TRAE | 未发现 | 提交与停止，权限、提问、文档审阅、浏览器交互提醒 |
| TRAE CN | 目录 | 提交与停止，权限、提问、文档审阅、浏览器交互提醒 |
| QoderWork | 未发现 | 提交与停止，权限提醒 |
| QwenWork | 未发现 | 提交与停止，权限提醒 |
| iFlow CLI | 未发现 | 提交与停止，无权限提醒 |

## 复跑

在项目根目录使用 Rust、Python 3 和 Node.js。Windows 通过 rustc 编译临时模拟端。指定 Cargo 目标时，将下方二进制路径替换为实际构建产物，Windows 允许省略 .exe。以下命令均使用隔离数据，agy-resume 已包含 native-resume 和 pi-rpc。

```sh
cargo build --locked --bin agenthub
cargo test --locked --lib --test agent_state_matrix --test core
python -B scripts/verify-agent-matrix.py --hub target/debug/agenthub
python -B scripts/verify-claude-resume.py --hub target/debug/agenthub
python -B scripts/verify-acp.py --hub target/debug/agenthub
python -B scripts/verify-agy-resume.py --hub target/debug/agenthub
python -B scripts/verify-codex-external.py --hub target/debug/agenthub
python -B scripts/verify-observed.py --hub target/debug/agenthub
python -B scripts/verify-log-history.py --hub target/debug/agenthub
python -B scripts/verify-extra-history.py --hub target/debug/agenthub
python -B scripts/verify-sidecar.py --hub target/debug/agenthub
python -B scripts/verify-agy-interaction.py --hub target/debug/agenthub
python -B scripts/verify-agy-quota.py --hub target/debug/agenthub --live
python -B scripts/verify-zreview.py --hub target/debug/agenthub
python -B scripts/verify-zcode-quota.py --hub target/debug/agenthub
python -B scripts/verify-desktop.py --hub target/debug/agenthub
python -B scripts/setup-agent-hooks.py --self-test
node scripts/verify-zhost.mjs
node scripts/verify-zplugin.mjs --hub target/debug/agenthub
```

本次 Windows Rust 检查通过 337 个库测试、15 个矩阵测试（含共用模型已有测试）、2 个核心集成测试，并单独通过 native_ipc。配额脚本的 live 模式使用本机进程间通信和模拟报告。Linux 专用的用量模拟、真实 CLI 登录、模型调用和桌面逐像素验收没有计入这些结果。
