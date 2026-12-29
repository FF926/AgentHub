# Codex 原会话回复、提问与审批

## 直接回复

Windows 和 macOS 的普通回复按回车发送，Shift + 回车换行。中文输入法选词时不会发送。点击发送或按回车后才核对原会话，核对失败时保留草稿。命令和文件审批仍需单独选择。

开启弹窗通知时，任务完成、等待回答或审批会进入对应的会话页。思考过程不触发通知。正在写另一条回复时保留当前输入。

对仍在思考的主会话，AgentHub 优先连接已运行的本机 Codex 共享服务，核对会话编号、工作目录、最新活动回合和待处理状态，使用 [`turn/steer`](https://developers.openai.com/codex/app-server/) 向指定回合追加输入。只有收到对应回合的回执才算成功。回合已切换、请求待审批或发送结果不明时，不自动重试。

如果发送前发现没有可用的共享连接，原客户端支持队列时使用已核对的队列，否则按本机续聊条件处理。排队的消息可能要等本轮结束。

AgentHub 只把答案交给仍在等待的原始请求。发送普通消息、读取本机历史、打开新任务都无法代替这一步。

## 返回 Codex 继续工作

展开会话、收到完成通知或浏览历史只需读取本机记录。对已完成的外部会话，若需要由 AgentHub 启动独立的 Codex 进程来续聊，这个进程只服务本轮。收到结束事件后，AgentHub 先释放自己的写入连接，再交回观察卡。下一次发送会重新核对会话、工作目录和回合。AgentHub 新建的托管任务仍保留自己的连接。

若旧版续聊后 Codex 显示 “This is open in another app”，等当前任务结束，再退出旧版 AgentHub，回到原窗口点 **Retry**。如果另一个客户端仍在处理该会话，请先等它完成。不要删除锁文件，也无需选择 **Branch chat** 创建分支。

正在发送、等待原会话开始、搜索网页、运行命令等进度显示在当前对话末尾。向上翻阅历史时，进度随消息一起滚出视野。只有指针停在对应消息上时才显示发送时间。队列回执只确认收到了消息。原客户端独占连接时，进度取决于它写入本机记录的时间。若只收到搜索结束事件，则显示「已搜索网页」。只在打开的聊天里显示结构化搜索词，省略疑似敏感内容、地址和过长输入。等待回答或审批时优先显示请求。

Codex 的「用时」从本轮开始算到最终回复开始，以整秒显示。问卷、中间回复和压缩摘要不充当最终回复。老版本没有上报最终回复开始时间时，沿用整轮耗时。没有可靠时间时隐藏用时。

聊天中的工作过程只显示公开进度和能核实的摘要。历史统计来自同一回合有开始及完成标记的本机记录，只显示可识别的命令调用和网页搜索次数。工具参数、输出和私有推理不会加入摘要。记录不足时会省略相应统计。

## 连接已打开的对话

1. 在 AgentHub 退出演示，启用「本机观察」。保持原 Codex 客户端运行。两个应用需使用同一用户及同一个 Codex 配置目录。
2. 在支持共享本机 app-server 的客户端打开原对话，等它发出实际的问卷请求。若先打开 AgentHub，原客户端刚启动时最多等约 12 秒让连接重试。
3. 在弹窗选择、填写或跳过。一次表单最多 8 题，逐题处理，最后一次性返回。原窗口若已回答、关闭请求或结束本轮，旧操作随即失效。不要在两端同时提交。共享订阅选择「交回原客户端」后，AgentHub 不发送答题或审批 RPC，原窗口继续持有请求。托管会话没有此按钮。
4. 命令审批限定本次请求，拒绝优先使用 `decline`。若原客户端仅允许 `cancel`，卡片会标明「拒绝将取消本轮」。这会结束当前回合。

### 判断当前会话能否答题

| 连接状态 | 含义 |
| --- | --- |
| `disabled` | 本机观察已关闭，或正在演示。 |
| `connecting` | 正在检查本地连接和服务协议。 |
| `connected` | 共享服务已响应，并返回已加载会话列表。具体对话还要由同一个服务持有，并提供可验证的问卷请求。 |
| `unavailable` | 没有可用的共享服务，或连接中断。启用观察时约每 12 秒重试。 |

Windows 和 macOS 都直接连接 `CODEX_HOME/app-server-control/app-server-control.sock`。Windows 要求配置目录位于当前用户目录下，使用系统原生 AF_UNIX，无需启动命令行代理。残留的套接字文件不能证明服务仍在运行。关闭观察会释放连接。

如果原客户端使用独占的 `stdio://`，请在原窗口答题。日志中的工具调用只能提示“有提问”，无法提供回传通道。额外运行一个共享服务也无法接管已在另一个进程中的回合。Windows 桌面版没有可确认的官方开关能把现有独占会话转成共享连接。AgentHub 不会修改客户端配置、删除套接字、启动守护进程或重启原应用。

### 在独立 CLI 会话中验证共享连接

适用于支持 [Codex App Server 本机传输](https://developers.openai.com/codex/app-server/) 的 CLI。在独立测试用户目录中，让 AgentHub 和两个终端使用相同的 `CODEX_HOME`，确认该目录没有运行中的共享服务。第一个终端运行 `codex app-server --listen unix://`，第二个终端运行 `codex --remote unix://`。在 AgentHub 开启观察，确认共享服务已连接。只有这个客户端收到真实问卷，并由服务端重放给 AgentHub 后，才能测试选项或文字回复。测试完后退出客户端并关闭测试服务。

### 问卷发现与失效

连接器参考 [Codex 原生请求重放测试](https://github.com/openai/codex/blob/main/codex-rs/app-server/src/request_processors/thread_replay_tests.rs)。常规问卷和审批按服务端等待状态发现。若观察到提问而模型仍在工作，连接器仅用日志提供的线程、回合、工作目录定位主会话，通过 `thread/turns/list` 核对最新进行中的回合，不读取该回合的消息。无等待标记的订阅仅接收该回合中带真实请求号且明确标记 `isBlocking=false` 的 `item/tool/requestUserInput`。不会据此开放命令审批。

订阅使用 `thread/resume` 的 `excludeTurns=true`，不指定新的模型、权限或目录。收到 `serverRequest/resolved` 才确认该请求已解决。同一请求再次出现时不会重复提交。回合结束或连接断开会使现有答题入口失效，重新接入后仍需由原服务重放有效请求。

有选项的消息也可能没有可回填的请求。在 Windows Codex 桌面版附带的 CLI `0.180.0-alpha.5.1` 隔离测试中，两种提问表现如下。

| 工具 | 原客户端收到的事件 | 在 AgentHub 中处理 |
| --- | --- | --- |
| `request_user_input` | 带请求号的 `item/tool/requestUserInput`。即便 `isBlocking=false`，线程也可能标记为 `waitingOnUserInput`。 | 原服务重放请求并核对通过后可作答。 |
| `request_user_input_async` | 带 `delivery=async` 和 `questions` 的 `agentMessage`，没有答题请求号。工具返回的 `accepted` 只表示已受理。 | 只读提示，请回原窗口处理。 |

两端的「原端待答」会单独保留已脱敏的可见问题正文和选项，后续进度仍可在历史中查看。只发现工具记录时不解析工具参数。只有一条异步提问时，下一条可见用户消息会取消提示，这只是本机推断。若同一轮有多条异步提问，无法关联的普通消息不会一次清掉所有题目。原端未提供单题回执时，提示可能保留至本轮结束。结束、中断、换轮或超时后不再显示。

`turn/steer` 只能指定回合，无法绑定具体问题编号。AgentHub 不会用普通补充消息代替问卷答复。

## 可选的单次命令与文件审批

两端均可在「问答接入」启用 Codex 单次审批。确认后 AgentHub 备份已有用户级 hooks.json，添加当前程序的审批命令。此配置覆盖该用户所有项目。开启本机观察，在 Codex 核对并信任命令后重载。移除时仅删除与当前程序完全匹配的条目。若只需一个项目，请使用下方手动方式。

适用于支持 [Codex PermissionRequest](https://developers.openai.com/codex/hooks/) 但没有可用的共享服务端连接的客户端。这个官方钩子仅负责审批，不能回填问卷。它发生在常规审批或自动审查前。正在使用自动审查或组织统一审批的环境请保留原流程，不安装此可选钩子。

1. 从设置复制 Codex 审批配置，或在 Windows 运行 `.\\AgentHub.exe --codex-hook`，macOS 运行 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli --codex-hook`。命令只打印 JSON，路径移动后需重新生成。不支持的路径会返回空对象。
2. 建议仅在一个自己的可信项目使用。将打印的 JSON 作为项目内 `.codex/hooks.json` 的内容。已有该文件时先备份，仅合并 `hooks.PermissionRequest` 下新增的一组，保留其余配置。不要把包含本机绝对路径的配置提交给团队。确认指令指向本人安装的 AgentHub，按 Codex 提示确认钩子信任并重载。
3. 仅遇到受支持的 `Bash` 或 `apply_patch` 审批时，核对完整操作再决定。关闭观察、超时约 75 秒，含检查等待时间，收到决定时再次复核连接与截止点、参数不完整、来源不明、识别到敏感信息或子代理标记时，不返回任何批准决定，交给原客户端。不会写入长期权限。
4. 要撤销时，从项目配置移除对应的 `hook codex` 项，重新加载客户端。

## 验证范围

运行 `python3 scripts/verify-codex-external.py --hub target/debug/agenthub`。Windows 可用 `python scripts/verify-codex-external.py --hub target/debug/agenthub.exe`，按实际构建目录调整路径。脚本在隔离用户目录中通过真实本机套接字模拟共享服务，覆盖阻塞及非阻塞问卷 RPC、订阅确认前的重放、重复提交、过期回合和子会话过滤、解决后日志重现、同一回合连续补充、回执不匹配、断线状态、审批钩子与关闭观察。

还可用本机 Codex 可执行文件运行真实共享服务测试。Windows 的 PowerShell 示例使用桌面应用附带的 CLI，请按实际安装和构建路径调整。

```powershell
$codex = Join-Path (Get-AppxPackage -Name OpenAI.Codex).InstallLocation 'app\resources\codex.exe'
python scripts/verify-codex-shared.py --hub target/debug/agenthub.exe --codex $codex --async-notice
```

脚本用独立客户端接收问卷，再启动 AgentHub，检查原客户端收到相同请求号的解决通知、合成答案仅送达一次，以及原回合正常结束。支持异步提问模型目录的版本可加 `--async-notice`，另启临时服务验证纯消息保持只读。两套脚本都无需登录，不使用个人对话或远程模型。独立 CLI 测试无法证明现有 Windows 桌面版的独占会话可以直接回填。
