# Codex 原会话回复、提问与审批

## 直接回复

Windows 和 macOS 的普通回复按回车发送，Shift + 回车换行。中文输入法选词时不会发送。系统在后台核对会话，失败时保留草稿。命令和文件审批仍需单独选择。

开启弹窗通知时，任务完成、等待回答或审批会进入对应的会话页。思考过程不触发通知。正在写另一条回复时保留当前输入。

对仍在思考的主会话，AgentHub 优先连接已运行的本机 Codex 共享服务，核对会话编号、工作目录、最新活动回合和待处理状态，使用 [`turn/steer`](https://learn.chatgpt.com/docs/app-server) 向指定回合追加输入。只有收到对应回合的回执才算成功。回合已切换、请求待审批或发送结果不明时，不自动重试。

如果发送前发现没有可用的共享连接，原客户端支持队列时使用已核对的队列，否则按本机续聊条件处理。排队的消息可能要等本轮结束。

AgentHub 只把答案交给仍在等待的原始请求。发送普通消息、读取本机历史、打开新任务都无法代替这一步。

## 连接已打开的对话

1. 在 AgentHub 退出演示，启用「本机观察」。保持原 Codex 客户端运行。两个应用需使用同一用户及同一个 Codex 配置目录。
2. 在支持共享本机 app-server 的客户端打开原对话，等它发出实际的问卷请求。若先打开 AgentHub，原客户端刚启动时最多等约 12 秒让连接重试。
3. 在弹窗选择、填写或跳过。一次表单最多 8 题，逐题处理，最后一次性返回。原窗口若已回答、关闭请求或结束本轮，旧操作随即失效。不要在两端同时提交。共享订阅选择「交回原客户端」后，AgentHub 不发送答题或审批 RPC，原窗口继续持有请求。托管会话没有此按钮。
4. 命令审批限定本次请求，拒绝优先使用 `decline`。若原客户端仅允许 `cancel`，卡片会标明「拒绝将取消本轮」。这会结束当前回合。

[CodeIsland 的说明](https://github.com/wxtsky/CodeIsland/blob/main/README.zh-CN.md)提到部分 macOS 桌面版可通过 `CODEX_APP_SERVER_USE_LOCAL_DAEMON=1` 选择共享通道。它是版本相关的内部选项，可能没有效果。AgentHub 不会修改操作系统环境、启动守护进程或接管其他进程。单独的 stdio 进程、独占连接、独立账号目录或旧版客户端没有共享通道时，需要在原窗口答题。Windows 需要支持 `codex app-server proxy` 的运行程序，优先使用桌面端附带的版本，配置目录须位于当前用户目录下。

连接器参考[CodeIsland 的订阅方式](https://github.com/wxtsky/CodeIsland/blob/main/Sources/CodeIsland/CodexDesktopQuestionSubscriptions.swift)和 [Codex 原生请求重放测试](https://github.com/openai/codex/blob/main/codex-rs/app-server/src/request_processors/thread_replay_tests.rs)。仅在本机已有控制套接字时连接。先检查已加载列表和线程元数据，只对处于等待状态的主会话调用不含历史的 `thread/resume`，不向服务端指定新的模型、权限或目录。只有收到真实的请求，且线程、工作目录与请求标识可核实时才提供答题。关闭观察会关闭连接。

## 可选的单次命令与文件审批

适用于支持 [Codex PermissionRequest](https://developers.openai.com/codex/hooks/) 但没有可用的共享服务端连接的客户端。这个官方钩子仅负责审批，不能回填问卷。它发生在常规审批或自动审查前。正在使用自动审查或组织统一审批的环境请保留原流程，不安装此可选钩子。

1. 从设置复制 Codex 审批配置，或在 Windows 运行 `.\\AgentHub.exe --codex-hook`，macOS 运行 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli --codex-hook`。命令只打印 JSON，路径移动后需重新生成。不支持的路径会返回空对象。
2. 建议仅在一个自己的可信项目使用。将打印的 JSON 作为项目内 `.codex/hooks.json` 的内容。已有该文件时先备份，仅合并 `hooks.PermissionRequest` 下新增的一组，保留其余配置。不要把包含本机绝对路径的配置提交给团队。确认指令指向本人安装的 AgentHub，按 Codex 提示确认钩子信任并重载。
3. 仅遇到受支持的 `Bash` 或 `apply_patch` 审批时，核对完整操作再决定。关闭观察、超时约 75 秒，含检查等待时间，收到决定时再次复核连接与截止点、参数不完整、来源不明、识别到敏感信息或子代理标记时，不返回任何批准决定，交给原客户端。不会写入长期权限。
4. 要撤销时，从项目配置移除对应的 `hook codex` 项，重新加载客户端。

## 验证范围

运行 `python3 scripts/verify-codex-external.py --hub target/debug/agenthub`，在隔离用户目录验证审批钩子与关闭观察。Unix 运行器还模拟共享服务的握手、同一回合连续补充、回执不匹配、待处理请求重放、重复提交、过期请求与子会话过滤。该测试不读取个人账号或历史。桌面版是否实际开放了共享接口取决于原客户端版本和启动方式。
