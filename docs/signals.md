# AgentHub 0.11.0 Alpha 接入指南

## 套餐额度

点智能体图标打开「用量与接入」。用各行的刷新按钮单独查询，或点「刷新全部」。后台读取期间可继续手动刷新。百分比表示对应时段或套餐剩余量。0% 表示已用完，横线表示未取得读数。Windows 点击用量行查看详情，Mac 点击信息图标。短周期、周额度、单次会话费用各自独立。客户端数据缺失、过期或当前账号不明确时，不根据对话内容、Token 或金额推测百分比。

### ZCode

1. 在 ZCode 打开「使用统计 → 个人套餐」并等待套餐数据加载。回到 AgentHub 刷新 ZCode 这一项。无需给聊天插件任何新增权限。
2. 本机优先从 ZCode 桌面应用最新的 Local Storage 写入日志中读取有效的[套餐缓存](https://github.com/zai-org/ZCode/blob/main/packages/ui/src/lib/usageEntitlementCache.ts)。缓存期限为 10 分钟。如果原应用已压缩该日志或缓存过期，请重新打开套餐页。多份有效套餐无法区分时，AgentHub 暂停展示。Coding Plan 使用[官方额度定义](https://github.com/zai-org/ZCode/blob/main/docs/coding-plan-quota-remaining-api.md)。Start Plan 按客户端提供的模型额度分开显示。可识别的团队额度支持 `CREDIT_LIMIT`。遇到同一周期的冲突读数不拼接。MCP 月度或服务端次数单独展示，即使只有这一项也可以查看。
3. 若没有可用的 ZCode 快照，自动检查使用 Magpie 近期的 ZCode 用量卡。手动刷新时也可调用已安装、已授权的本机 `magpie quota refresh zcode --json`。如找不到程序，可将 `AGENTHUB_MAGPIE` 指向原生 magpie 可执行文件的绝对路径。请核对用量详情标出的来源，两个客户端可能登录不同账号。

### Antigravity

手动刷新时，登录过的 [agy CLI](https://antigravity.google/docs/cli/commands/usage/) 1.5.22 及以上使用 `agy usage --json`，旧版使用 `agy -p /usage --output-format json`。API 密钥模式可能没有套餐额度。客户端可能返回多个模型组，主条只显示同一组的余量，其余读数在详情中。只有数量时显示实际剩余数。剩余 0 和 0% 都会保留，缺少总量时不估算百分比。手动读数最多使用 30 分钟，过了重置时间即失效。App 的 Sidecar 只负责发送，授权回复不代表能读取套餐。

自动刷新仅读取最近 15 分钟内的本机状态行、Magpie 或 Agent HUD 快照。若要从交互式 agy 更新，在 `~/.gemini/antigravity-cli/settings.json` 中按[官方说明](https://antigravity.google/docs/cli/statusline/)合并以下设置。已有自定义状态行时请保留原设置，使用手动刷新即可。

```json
{
  "statusLine": {
    "type": "command",
    "command": "C:/AgentHub/AgentHub.exe --antigravity-statusline",
    "stack_with_default": true
  }
}
```

按实际安装位置调整命令。macOS 示例为 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli --antigravity-statusline`。重启交互式 CLI 后，状态行只保存额度组、采样时间和重置时间，不保存原始输入、邮箱或对话路径。开启本机观察后，桌面程序收到更新通知时读取该快照。

## 桌面原会话

先在 AgentHub 设置打开本机观察并退出演示。以下两种连接使用同一系统用户的本机通道。选择会话，核对项目和标题后，按回车直接发送，Shift + 回车换行。发送会使用原客户端账号和权限，可能消耗额度。无需把账号或密钥交给 AgentHub。

打开设置中的「原会话回复」检查连接。「复制连接诊断」可提供程序与插件版本、本机通道、观察状态、授权或接口问题、ZCode 可写数量，不含会话编号、目录和聊天内容。仅安装插件或能看见本机历史并不代表已收到可写会话。先确认没有旧版进程占用通道。

### Antigravity App

1. 将解压后的程序放到固定目录，Mac 请把 AgentHub.app 放到应用程序目录。在 AgentHub 设置中启用 Antigravity App 扩展并确认。安装向 `~/.gemini/config/sidecars/agenthub-reply/` 添加启动配置，在全局配置中启用它。已有全局配置需要更改时先备份。移动可执行文件后请重新安装。
2. 完全退出并重新启动 Antigravity App。它负责启动 Sidecar、提供 [agentapi](https://antigravity.google/docs/sidecars/) 及管理事件记录。无需单独运行命令行或打开网络端口。确认设置显示已连接，并在 App 里打开一个近期有本机记录的原对话。
3. AgentHub 只把主动提交的文本发给原 App 对话编号。若有多个来源使用同一个编号、无法确认归属、客户端未提供 agentapi 或找不到日志，停止发送。独立 IDE 会话不使用此接口。
4. 要停用，在 AgentHub 设置中移除扩展，再重启原客户端。若当前程序版本更新后路径变化，使用「启用扩展」或「重新绑定」，完全重启 App。Windows 支持识别指向本机语言服务器的官方 agentapi.bat 转发格式，直接调用可执行程序，消息不经过命令解释器。不会改写第三方 Sidecar 条目。

### ZCode 桌面

开启「本机观察」即可读取 ZCode 的新消息。空闲时可在弹窗「复制并切回 ZCode」，核对原任务后粘贴发送，也可用「官方远控」。需要审批、答题或运行中补充时，可在弹窗或「会话与接入」启用 [ZCode 免插件接入](zcode-interactions.md)，在原任务中输入 `/reload` 或重启 ZCode 后对新一轮生效。要在弹窗内直接发送到空闲任务，可选下方扩展。

如需在 AgentHub 内直接继续空闲任务，可按以下步骤添加即时回复扩展。

1. 在「会话与接入」确认添加扩展。AgentHub 会备份现有的 `~/.zcode/cli/config.json`，在 `plugins.dirs` 登记本地插件目录。重启 ZCode 并确认授权。移除时只撤销 AgentHub 登记的目录，保留其他插件和设置。也可沿用市场方式，二选一即可。在 AgentHub 设置中导出 ZCode 本地市场，复制导出目录路径。打开 ZCode 插件市场，选择「添加 → 添加插件市场」，选择整个导出目录。Mac 可用 ⌘⇧G 粘贴路径。此目录仅含插件代码和声明文件。
2. 如使用市场方式，请安装或更新 `agenthub-zcode`。在 ZCode 启动页「扩展」处理「需要确认」和「需要授权」，也可在插件详情「权限」中检查并批准 `sessions.write`，在 ZCode 命令面板执行「重新加载扩展」。插件需要 ZCode 扩展 API 1.3 或兼容的后续 1.x 版本，版本号与应用版本不同。见[官方扩展声明](https://github.com/zai-org/ZCode/blob/main/packages/shared/src/extension-host/manifest.ts)与[会话发送接口](https://github.com/zai-org/ZCode/blob/main/packages/services/src/app-control/execution.ts)。
3. 保持两端运行。在 ZCode 中打开要继续的任务。如果会话没有加载、已经归档、列表未包含它或授权被撤销，先到 ZCode 中核实。插件每批报告最多 32 条可写任务，优先核对当前打开的完整会话编号。若近期列表未收录它，插件会向宿主查询该编号的摘要。点击「重新核对」只会刷新身份和权限，草稿不会自动发送。相同项目下的多条对话分别按会话编号和工作区核对。只有当前宿主声明可写的任务才会开放发送。
4. 通过插件发送普通消息后，排队不意味着已经执行。原生交互要求 ZCode 支持实时问题协议且项目在授权范围内。普通项目优先开启[ZCode 本机问答](zcode-interactions.md)。停用时请在 ZCode 的插件管理关闭或卸载此扩展。

### 悬浮问答

[Codex 已有会话](codex-external.md)使用客户端重放的交互请求，[反重力](antigravity-review.md)使用可选命令钩子和 MCP 问答。以上功能均不根据聊天正文猜测用户是否授权，也不把普通消息写成审批。原客户端接管后请在那里完成操作。

### 发送和隐私

本机命名管道或 Unix 域套接字采用每次启动更换的密钥双向校验。停用本机观察后不再提供新消息或继续同步。已交给客户端的消息无法撤回。应用不会自动重发回执不明的消息。安装、保存和导出需要手动操作。路径、消息、截图和导出的文件可能包含敏感内容，请妥善保管。界面只对部分常见敏感信息做遮蔽。

## Codex

Windows 和 macOS 默认优先使用 ChatGPT 或 Codex 桌面端附带的本地运行程序。找到可用的内置程序后，无需额外安装 CLI。若已手动设置 `AGENTHUB_CODEX`，则只使用指定的绝对路径。未指定时，只有找不到程序或进程启动失败才会尝试其他本地运行程序和独立 CLI，已启动后不会因协议错误或回执丢失而自动重复发送。

**看得到项目路径却发不出消息时**，先打开「全部」中的目标卡片，核对最近的消息。AgentHub 会通过本机 Codex 运行程序在后台读取原会话的完整编号、工作目录、最新回合及队列能力。核对期间可以写草稿，按一次回车后，核对通过即发送。若原客户端开放共享连接，优先在思考中向当前回合追加消息。详见[直接回复](codex-external.md)。

默认日志目录为 `%USERPROFILE%\.codex\sessions`。若设置了 `CODEX_HOME`，请确认 Codex 和 AgentHub 使用相同的目录。

| 现象 | 如何处理 |
| --- | --- |
| 找不到运行程序 | 先安装或更新桌面端并登录 Codex。必要时为 AgentHub 进程设置 `AGENTHUB_CODEX`，指向可信的 `codex.exe`（Windows）或 `codex`（Mac）绝对路径。重启 AgentHub，刷新用量后重新打开会话 |
| 旧版能看到项目名，却提示无法核对会话 | 编辑或重试可能生成带分段编号的日志。0.4.0 会从 `rollout-时间-线程UUID_分段UUID.jsonl` 识别原线程，再核对日志记录。无需改名或合并文件 |
| 仍无法核对 | 在 Codex 打开同一会话，确认本地项目目录仍可访问。点「连接原会话」。编号冲突、目录缺失、网络共享和映射网络盘都不能通过本机续聊校验 |
| 打开了子智能体会话 | 返回原任务的主会话发送消息。即使项目目录相同，也不能把子任务当成主会话 |
| 原会话使用队列 | 消息已交给 Codex 队列，原客户端决定何时执行，沿用其权限、模型和额度。退出 AgentHub 不会撤回消息。如果没有完整回执，请先检查原会话和队列，避免重复提交 |
| 本机续聊时提示占用 | 本机 CLI 续聊需等原客户端释放会话。确认需要在 AgentHub 继续后，再关闭原会话。此步骤最多等待 30 秒，与「排队回复」等待当前轮结束的 30 分钟分开计算 |

AgentHub 只向核对过的会话发送。原会话无法连接时不会自动创建副本。请恢复原客户端连接或回到原窗口继续。

Claude Code 的本机 CLI、`AGENTHUB_CLAUDE` 和可选实时问答钩子见[Claude Code 接入](claude.md)。

## ZCode、Antigravity 与 OpenCode

本机观察可查看已有任务。ZCode 和 Antigravity 还可从 AgentHub 新建托管会话，或单独配置 Stop 通知。

### 发现已有会话与用量

退出演示模式，点「开启本机观察」，展开悬浮条并切到「全部」。开关会保留到下次启动。应用按以下位置查找近 7 天的部分记录。`~` 表示当前用户主目录。

| 来源 | 默认位置 | 读数与限制 |
| --- | --- | --- |
| ZCode | `~/.zcode/cli/db/db.sqlite` | 从兼容的数据库只读提取会话和用量。费用仅取 `model_usage.cost_usd`，缺失时不按 Token 估价 |
| Antigravity | `~/.gemini/<客户端>/brain/<会话>/.system_generated/logs/transcript.jsonl` | 查找 `antigravity`、`antigravity-cli`、`antigravity-ide` 的兼容日志。支持设置 `GEMINI_CLI_HOME` 指向替代 `~/.gemini` 的目录 |
| OpenCode | `~/.local/share/opencode/opencode.db` | 会话列表可显示活动及已记录的用量。支持 `XDG_DATA_HOME`。暂不提供新建、回复或独立套餐卡片 |

每次扫描从上表各来源最多选取 12 条近期记录。未生成上述文件、文件格式不兼容或超出采样范围时，列表可能为空。先在原客户端运行一轮后再检查。打开详情时按会话编号读取用户和助手消息。没有本机正文的 Stop 通知、过期记录和无法唯一确认归属的记录不能恢复历史。工具输入输出和模型思考不属于对话正文。

### Antigravity 会话来源

| 来源 | 可用操作 | 限制 |
| --- | --- | --- |
| CLI | 加载近期记录，连接已结束的原会话，继续追问 | 先检查 `session/list` 中的完整编号及工作目录，发送时再次核对。支持 `session/resume` 或 `session/load` 才可恢复。忙碌、目录变化、身份冲突或客户端拒绝时停止 |
| App | 通过已启用的侧边进程向原会话发送 | 需要客户端运行、提供 agentapi、有明确归属的本地日志 |
| 独立 IDE 或未接入的 App | 查看历史，编辑草稿，复制到原窗口 | [官方 ACP 文档](https://antigravity.google/docs/ide/extensions/acp/)说明这两类原会话不会出现在 CLI 可恢复列表中。新会话不与原窗口同步 |

如需使用 App 的较完整历史，可在已登录的 Antigravity CLI 输入 `/resume`，按 Tab 切到 Other，选中对话后按 Enter，再按 Y 确认导入副本。参见[官方说明](https://antigravity.google/docs/search/)。此操作由用户在 CLI 中完成。AgentHub 不替换数据目录，不自动导入会话。

回复栏只用于原会话。独立的「带上下文新建」是可选操作，Windows 从未接入会话的顶部加号进入，Mac 从会话来源面板进入。它取最近最多 8 条已加载的正文生成可编辑草稿，需要明确确认。

### 通过 ACP 新建托管会话与追问

从 AgentHub 新建的 ZCode 和 Antigravity 托管会话使用 ACP 1 协议，属于**实验功能**。协议验证使用模拟客户端，未完成真实账号端到端验证。只需按使用的客户端完成以下设置。仅查看历史记录时可跳过本节。

1. **ZCode** 需要额外安装可信的第三方 `zcode-acp-server`。确认它支持 `zcode-acp server`，并按该工具要求完成账号配置。若自动检测失败，让 `AGENTHUB_ZCODE_ACP` 指向 `zcode-acp` 可执行文件，或 npm 包中 `node_modules/zcode-acp-server/dist/cli.js` 的绝对路径。使用 JS 入口时还需确保应用能找到 `node`。Windows 请用原生 `.exe` 或 JS 入口，`.cmd` 启动脚本不可用。
2. **Antigravity** 需要完成登录且支持 `agy acp` 的原生 `agy` 命令行程序。若存在同名 IDE 启动器，将 `AGENTHUB_AGY` 指向实际 CLI 的绝对路径，Windows 选择 `agy.exe`。在用量页手动点「刷新全部」时，AgentHub 还会调用 `agy -p /usage --output-format json`，仅显示 Gemini 的有效短周期和周额度。
3. 设置对应的环境变量时只填文件路径，应用自行添加 `server` 或 `acp` 参数。请确保启动 AgentHub 的进程能继承这些变量。重启后点「刷新全部」检查接入状态，点「新建」，选择智能体、可信项目目录，发送一条简短任务。第一轮正常结束后，在同一张卡片中发送下一条消息。空闲 15 分钟后连接会关闭。

AgentHub 可在自己创建的 ACP 会话和经核实、明确恢复的 Antigravity CLI 会话中处理回复。兼容客户端发出单字段文本或单选题时可直接回答，部分权限请求可选择单次允许或拒绝。请先核对工具和参数。客户端和第三方适配器能接触你提供的任务与项目内容，可能按其配置联网、操作文件或产生费用。AgentHub 不要求粘贴凭据，也不会代为登录。

## 可选的 Stop 通知

**Antigravity 接入前请先检查现有扩展。** 仅在允许用户配置 Stop 且没有其他处理器要求继续执行的环境中启用。收到 Stop 时，命令行会输出 `{"decision":"stop"}`，保持默认停止语义。这可能与其他扩展的 `continue` 意图冲突。受管工作区未明确支持用户钩子时，保持关闭。此功能不会代替或修改组织管理的规则。

Stop 钩子按会话标识复用已有卡片，仅有钩子时显示一张只读通知，显示来源、项目、会话短号与停止原因。此入口不读取历史记录、账号凭据、Token 或额度。

启动 AgentHub 并退出演示模式。只给希望接入的客户端配置 **Stop**。它们会为每次回调启动一次 AgentHub 命令行入口，无需打开“本机观察”。如果应用尚未运行，通知不会排队补发。每张卡对应一次停止事件，同一会话在多个回合、多个停止检查点或重复注册时可能有多张卡。

### ZCode CLI

在 [配置示例](../examples/zcode-stop.json) 中修改可执行文件的位置。Windows 默认示例为 `C:/Tools/AgentHub/AgentHub.exe`，macOS 可填写 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli`。这里使用直接进程参数，保留 `args` 数组即可。

把示例中的一项加入 `~/.zcode/cli/config.json` 的 `hooks.events.Stop` 数组，或先在可信项目的 `.zcode/config.json` 里试用。保留已有规则和超时设置，先检查项目配置是否需要审核。原来禁用全部钩子时，确认每个既有处理器都符合预期再开启 `hooks.enabled`。

ZCode 会在尝试结束时发出 Stop，后续钩子仍可能要求继续运行。通知所标记的是这次停止检查，不能据此判断构建、测试或提交成功。

### Antigravity CLI

将 [配置示例](../examples/antigravity-stop.json) 中的 `agenthub-stop` 对象合并到可信项目的 `.agents/hooks.json`，或个人级 `~/.gemini/config/hooks.json`。建议先按项目试用，全局路径也可能被 App 和 IDE 加载。独立 IDE、App 和 CLI 的通知均标为 Antigravity，仅凭 Stop 无法可靠区分窗口来源。

`command` 是一整条 shell 命令。Windows 可用示例中的无空格绝对路径。macOS 使用 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli hook antigravity`。路径含空格时按客户端的实际 shell 规则引用。配置后在新会话运行 `/hooks` 检查加载情况。

| 收到的证据 | 通知中的含义 |
|---|---|
| 正常停止原因，且 `fullyIdle` 为真 | 本轮已停止，后台工作已结束 |
| 正常停止原因，且 `fullyIdle` 为假 | 主循环停止，仍有后台工作 |
| 错误、超出 Token 预算或调用次数上限 | 标记为异常，错误正文留在原客户端 |
| 用户取消、其他钩子请求停止 | 标记为待确认，不假定完成 |
| 缺少必要字段、未知停止原因或其他事件 | 不生成通知 |

### 验证与撤销 Stop 钩子

先保持 AgentHub 运行，通过下列测试输入检查命令行到桌面之间的本机通信。只会创建一张模拟通知，不调用模型。请按实际安装位置调整命令。随后在对应客户端正常结束一轮任务，核对是否收到相应通知。

Windows PowerShell

```powershell
'{"hook_event_name":"Stop","session_id":"demo-1","cwd":"C:/work/MindGIS"}' | & 'C:/Tools/AgentHub/AgentHub.exe' hook zcode
```

macOS

```sh
printf '%s\n' '{"hookEventName":"Stop","conversationId":"ec33ebf9-0cba-4100-8142-c61503f6c587","cwd":"/workspace/MindGIS","terminationReason":"NO_TOOL_CALL","fullyIdle":true}' | /Applications/AgentHub.app/Contents/MacOS/agenthub-cli hook antigravity
```

撤销时只删除新增的 ZCode 处理器或 Antigravity 的 `agenthub-stop` 对象，恢复之前的开关。避免把两份配置同时装到同一个客户端的项目级和全局文件中。

### Stop 钩子的数据边界

该命令行入口只解析 Stop 事件，拒绝权限请求、工具调用、问答和未知来源。ZCode 取 `session_id`、工作目录和事件名。Antigravity 取 `conversationId`、工作目录、事件名、停止原因和空闲标记。消息、工具参数、异常正文和日志路径不会出现在卡片中。适配器不会请求继续执行、注入内容、批准工具或更改策略。客户端可能向进程输入较大的完整事件，超出 256 KiB 的输入被忽略。

字段依据为 [ZCode Hooks](https://zcode.z.ai/en/docs/hooks) 和 [Google Antigravity Hooks](https://antigravity.google/docs/hooks/#stop)。这些示例按公开协议提供，实际回调仍需在目标版本中检查。
