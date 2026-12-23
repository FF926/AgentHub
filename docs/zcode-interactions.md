# 在原 ZCode 任务中回复

| 用途 | 接入方式 | 何时生效 |
| --- | --- | --- |
| 读取新消息 | 开启本机观察，无需插件或修改 ZCode 配置 | 观察期间产生新消息的本机任务 |
| 回答问题、单次审批 | 本机问答，无需插件 | 仅限宿主发出的同一次请求 |
| 给运行中的任务补充要求 | 本轮补充，无需插件 | 在本轮第一次有效的停止回调中交给 ZCode |
| 从弹窗继续空闲任务 | 可选的即时回复扩展 | 宿主确认会话可写后发送 |
| 不装扩展继续空闲任务 | 复制并切回 ZCode | 核对原任务，粘贴后自行发送 |
| 从网页继续 | [官方远控](https://zcode.z.ai/cn/docs/remote-control) | 在 ZCode 开启远控，以相同账号和区域登录，选择电脑和原任务，再粘贴并发送 |

## 免插件使用

1. 打开「本机观察」。当 ZCode 把新消息写入本机数据库时，AgentHub 会显示该任务。只想看进度和对话，到这里即可。只有旧记录、没有接入的任务仍默认隐藏。
2. 在只读弹窗输入草稿，点「复制并切回 ZCode」。到 ZCode 确认当前项目和原任务，粘贴发送。如果已有能定位原任务的授权连接，按钮会改为返回原会话。没有找到唯一可用的应用或窗口时，草稿保留在剪贴板中。想用网页时可选「官方远控」，Mac 在输入框上方的更多菜单里。
3. 如需在弹窗答题或审批，点「启用免插件」，确认后回到原任务输入 `/reload`，再开始下一轮。旧版仅有问答功能时也可以从设置升级。安装即时回复扩展仅适用于需要在弹窗内直接发送普通消息的情况。

切回窗口不模拟键盘操作，不自动粘贴。官方远控只打开固定页面。AgentHub 不把会话编号、目录、草稿或登录信息附加到网址，也不把复制或跳转记为发送成功。

### 为什么可以看见消息，却不能直接续聊

- [Magpie 的会话读取器](https://github.com/yetone/magpie/blob/main/docs/subsystems/gateway-sessions.md)只读 ZCode 的本机库。AgentHub 也只读 `~/.zcode/cli/db/db.sqlite`，按任务、消息和分段的顺序读取，过滤内部提醒。数据库及 WAL 文件变更合并后再读取，系统漏报时保留定期检查。
- [CodeIsland](https://github.com/wxtsky/CodeIsland/blob/main/README.md) 和 [Open Vibe Island](https://github.com/Octane0411/open-vibe-island/blob/main/docs/hooks.md) 借助内置钩子。[Vibe Island](https://vibeisland.app/zcode/) 公开介绍了自动配置、审批、答题及返回会话。ZCode 的 [Stop 钩子](https://zcode.z.ai/cn/docs/hooks) 仅在任务准备停止时同步触发。
- [ZCode 会话控制契约](https://github.com/zai-org/ZCode/blob/main/apps/zcode-cli/packages/bootstrap/src/cli-session-control/CONTRACT.md) 将写入绑定到托管会话的运行实例。AgentHub 不直接修改数据库，不用独立 CLI 接管桌面任务，也不从标题猜测目标。

## Windows 与 macOS 接入

1. 从托盘或菜单栏退出旧版 AgentHub。在固定位置打开新版，退出演示，开启「本机观察」。如需自动展开，Windows 在「通知与数字」中打开「消息通知」和「等待回复时弹出对话框」，macOS 在「通知与声音」中关闭「专注模式」并打开待答展开。
2. 也可在 AgentHub 设置中打开「会话与接入」的 ZCode 区域，启用免插件接入。旧版仅开启问答的用户可选择「启用本轮补充」。确认后程序会备份已有的 `~/.zcode/cli/config.json`，给 `PermissionRequest`、`UserPromptSubmit` 和 `Stop` 注册使用当前程序绝对路径的进程钩子。此方式无需另装 Node.js。移动程序后请重新启用。
3. 在原任务发送 `/reload` 或重启 ZCode。先在已有任务中让智能体使用 `AskUserQuestion` 发起一次新提问。旧记录、普通聊天中手写的选项和已结束的请求都不会触发可操作卡片。
4. 如需从弹窗直接发送普通消息，可添加[即时回复扩展](signals.md#zcode-桌面)。已从市场安装的用户请沿用原有扩展，避免重复加载。插件授权和本机问答配置是两项独立操作。

## 运行中补充

从 ZCode 发起新一轮后，AgentHub 核对会话编号、工作目录和回合编号。客户端缺少有效回合编号时不开放补充。已经有可写扩展时优先直接发送。

在弹窗提交后，补充只暂存在本机内存，交接前可取消。每轮最多补充一条，时限从本轮开始计 30 分钟。回合更换、关闭观察、退出或移除接入会使待发内容失效。若宿主未发出可用的停止事件，补充不会自动改投其他任务。

[Stop 回调](https://zcode.z.ai/en/docs/hooks#stop-ask-zcode-agent-to-continue)通过 `decision: block` 和 `reason` 将补充交回原任务，可能继续执行并消耗额度。补充不保证作为单独的用户消息显示。「已交给回调」仅表示已写入回调输出，实际执行结果请以原客户端为准。未确认时不会自动重发。

## 在卡片中操作

核对项目、会话、问题和选项说明，选择答案，或在其他回答栏中输入文字后提交。多选题可以用中文或英文逗号分隔多项。多题请求逐题处理，完成最后一题后将本次答案交回该请求。跳过的题不填答案，本机问答钩子中，全部跳过会拒绝本次请求。要让原窗口继续处理，请选择「交回原客户端」。它会放弃尚未提交的整组答案，不提交拒绝决定。桌面插件订阅与本机钩子的能力不同，按钮以实际请求为准。收起只隐藏卡片，原窗口仍可处理。

审批时请阅读完整参数，确认后只允许这一次，也可拒绝。AgentHub 不更改 ZCode 的长期权限、访问模式或项目规则。原窗口先作答、用户撤销、主机超时或连接丢失时，请核对原任务状态。AgentHub 不会将答案换作普通消息补发，也不会新建任务。

## 原窗口正在询问，悬浮窗却显示已完成

ZCode 的[任务目录](https://github.com/zai-org/ZCode/blob/main/packages/services/src/app-control/index.ts#L120-L136)可能仍保留上次完成的状态。[实时任务列表](https://github.com/zai-org/ZCode/blob/main/packages/services/src/extensions/sessionListPump.ts#L52-L75)在等待回答时会发出 `needs_attention`。新版桌面插件会核对来源、工作区和会话编号，优先显示正在等待的任务。只有收到本次提问的真实请求和选项后，才能在悬浮窗提交答案。

如果只看到等待提示，先在原窗口处理当前问题。桌面插件与宿主均支持[打开会话](https://github.com/zai-org/ZCode/blob/main/packages/session-control/src/application/app/index.ts#L219-L230)时，可以从 AgentHub 跳回该任务。跳转不会发送消息、提交选择或关闭问题。如需在普通项目直接答题，请按上文启用本机问答并重启 ZCode，再发起一次新提问。

## 两种接入如何工作

- **普通项目**使用 ZCode 的 [PermissionRequest 事件](https://github.com/zai-org/ZCode/blob/main/docs/hooks-runtime-contract.md)。本机进程等待本次请求的明确操作，每题最多等待 75 秒，原客户端可能提前结束等待。回答通过 `hookSpecificOutput.decision.updatedInput.answers` 按问题原文回填。支持 AskUserQuestion 以及可完整展示的 Read、Write、Edit、Bash、PowerShell 单次审批。宿主不派发的请求、部分高风险单次确认、计划模式切换、插件安装、隐私输入和不兼容表单留在原窗口。参考 [ZCode 应答竞速](https://github.com/zai-org/ZCode/blob/main/apps/zcode-cli/packages/core/src/tool/executor/permission-responder-race.ts) 和 [Agent HUD 的 ZCode 接入](https://github.com/jazzenchen/agent-hud-open/blob/main/src/crates/agents/src/zcode/hooks.rs)。
- **桌面插件**自带 [插件进程钩子](https://github.com/zai-org/ZCode/blob/main/docs/plugin-hooks-compat.md)，需要 ZCode 的进程环境能够找到 Node.js 20.3+。如已启用上面的本机进程，AgentHub 会优先使用本机进程，避免重复答题。
- **插件自己的项目**在扩展 API 1.4+ 下还可通过 [原生交互接口](https://github.com/zai-org/ZCode/blob/main/docs/plugins/extension-host.md#1712-p3e插件回答审批提问与切换权限模式) 订阅等待中的问题与审批。插件核对原会话及工作区后，按当前交互编号调用 `resolveInteraction`。ZCode 对此接口有项目范围限制，普通项目不能单靠授权打开这条通道。原生回执表示宿主收到了命令，若多端同时回答，以宿主最后显示的处理结果为准。
- **普通消息**使用 `sendToSession`。ZCode 表示正在等待确认时，AgentHub 会暂停普通消息通道。只有历史文本或无法确认交互归属时，请在原窗口操作。

桌面插件遇到临时订阅错误会撤下旧卡，按 1、2、4、8 秒逐步延长重试间隔，之后每次最多等待 8 秒。恢复后只展示当前仍有效的请求，请对新卡作答。重连不会重发之前的决定。权限被拒或撤回时请先回 ZCode 检查授权。对敏感输入、超时、已撤销或归属不明的审批，回到原窗口核对。

关闭接入时在「会话与接入」移除免插件接入和本地扩展登记。若从市场安装过插件，请在 ZCode 中停用它，再重启客户端。两项都要检查，以免另一条接入仍在工作。

## 回归验证

执行 `python scripts/verify-zreview.py --hub target/debug/agenthub` 可在隔离目录检查纯本机读取、延后写入的回复和免插件问答。执行 `node scripts/verify-zplugin.mjs` 可检查问题、跳过、自定义和多题回答、审批、失效与重复应答。运行 `cargo build --locked` 后执行 `node scripts/verify-zplugin.mjs --hub target/debug/agenthub` 还会用导出的插件及进程钩子在隔离用户目录中测试原生通信。测试使用模拟的 ZCode 宿主，无法代替特定桌面版本和本机权限的实际验证。
