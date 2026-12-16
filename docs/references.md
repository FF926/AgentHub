# AgentHub 源码参考与设计取舍

审阅日期 2026-12-16 · 基线 [AgentHub 0.6.0](https://github.com/FF926/AgentHub/tree/a7d3ec8906255b609c40ee7fb32bbe4986f334e8) · [对应优化方案](optimization-0.7.0.md)

按用户要完成的任务选取 21 个公开仓库的实现。原先讨论的 10 个项目、3 个专项工具与 3 个主要参照均已收录。另单列 AgentBar 的 Mac 仓库、Antigravity Remote、Codingns4DSH、Magpie 主程序和社区插件。每节链接指向审阅时的提交和源码范围，便于复查。ZCode 官方源码另作字段语义的证据。这里核对的是相关功能的执行路径，未逐一安装这些产品，也没有用它们的宣传数字推算内存或耗电。

0.10.0 增补[灵动岛与桌宠专项对照](island-references.md)，含状态优先级、移入防闪、并发工作和图集格式。Codex 把供上下文压缩使用的输出标为 [compaction_output](https://github.com/openai/codex/blob/0eefd4e426482a8a534cfeb76a61db53213e6edc/codex-rs/history/src/lib.rs#L212-L214)，见[写入摘要的代码](https://github.com/openai/codex/blob/0eefd4e426482a8a534cfeb76a61db53213e6edc/codex-rs/core/src/compact.rs#L956-L967)。判断时跟随消息元数据，保留正常回复中使用的标题。

## 先从问题找实现

| 使用中的问题 | 先看哪些实现 | 团队决定 |
|---|---|---|
| 同一会话反复出现、断线后无法回答 | Vibe Halo、ZCode ACP、CodeIsland | 同一请求只做一次决定，先撤销旧请求，再重建订阅 |
| 额度有时为空，无法判断是否耗尽 | ZCodeBox、Codex Usage、CodePet | 按账号和模型组解释，区分未知、百分比、原始数量和工具次数 |
| 点开桌宠却只能看记录 | AgentPet、VPet、AgentBar | 可操作请求优先，保留仍有效的草稿 |
| 多次刷新卡顿、桌宠闪动 | EchoIsland、Agent HUD、Dynamic Island | 原生绘制随变化更新，先测绘制次数再评估换框架 |
| 反重力能看到问题但不能提交 | Codingns4DSH、AG2RN、Antigravity Remote | 分清受控 ACP 对话、MCP 工具与外部 IDE 的内置表单 |
| 用量统计能否做成每日账单 | Token Monitor、Magpie、AgentHUD | 先定义跨天、重置和重复采样规则，再持久化经核实的增量 |

**如何判断交互能力**　读到聊天记录只证明可见。普通回复要由原会话通道接收。问卷要按原请求编号交回答案。权限确认还须核对本轮工具与参数。没有收到回执时保留未知状态，避免自动补发。

## 会话、问卷与共享状态

### [Agent HUD · jazzenchen](https://github.com/jazzenchen/agent-hud-open)

Windows、macOS 及 Linux 预览版，Tauri 2、Rust、React。[`src/crates/runtime/src/lib.rs` 的 `set_request_waker`](https://github.com/jazzenchen/agent-hud-open/blob/69b255649e0ecba19426f862c5215fd7ebe4a3c3/src/crates/runtime/src/lib.rs#L200-L218) 让问卷直接唤醒同一采集线程，避开文件事件合并等待。[`src/crates/host/src/backend.rs` 的 `install_snapshot`](https://github.com/jazzenchen/agent-hud-open/blob/69b255649e0ecba19426f862c5215fd7ebe4a3c3/src/crates/host/src/backend.rs#L27-L75) 比较界面所需数据，普通无变化轮次仅更新时钟，错误恢复时重新发布整份快照。

AgentHub 0.6.0 已合并唤醒，但 macOS 在完整解码后才比较版本，Windows 仍可能重复绘制。建议自动刷新时带上已知版本，未变化就跳过会话与历史传输。首次打开、错误恢复及额度过期需保留刷新路径。验收时连续读取相同版本应无历史正文，插入新问题后下一次读取必须包含该请求。

### [CodeIsland](https://github.com/wxtsky/CodeIsland)

macOS 使用 Swift、SwiftUI 和 AppKit，Windows 社区移植使用 C#、.NET 8 和 WPF。Mac 端 [`Sources/CodeIsland/CodexDesktopQuestionSubscriptions.swift` 的 `admits`](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/CodexDesktopQuestionSubscriptions.swift#L27-L64) 按已订阅线程过滤问卷，[`Sources/CodeIsland/CodexDesktopQuestionSubscriptions.swift` 的 `subscribe`](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/CodexDesktopQuestionSubscriptions.swift#L93-L130) 只恢复等待输入的桌面线程并排除历史。Windows 端 [`windows/CodeIsland.Windows/DesktopSessionStore.cs` 的 `Resolve`](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/windows/CodeIsland.Windows/DesktopSessionStore.cs#L51-L71) 先移除待处理事件，再用原事件编号回传结果。两端能力应分别核验。

AgentHub 0.6.0 已核对线程与请求，但 Codex 订阅尚未返回时若会话结束，可能漏发退订。建议模拟先结束、后收到订阅回执，确认旧请求不可见、无残留订阅，同一线程下一轮仍能独立作答。

### [Codingns4DSH](https://github.com/jingyi0605/Codingns4DSH)

Windows、macOS、Linux 上运行的 DeepSeek Harness 插件，Node.js、TypeScript。[`src/host/cli-adapters/antigravity-driver.ts` 的 `antigravityQuestionRequest`](https://github.com/jingyi0605/Codingns4DSH/blob/63b0e449d1614339b082c5c256440bd1bffc4403/src/host/cli-adapters/antigravity-driver.ts#L1045-L1062) 把同一题的选项和 `_other` 自填字段合并显示，按原字段分别回传。[`src/host/cli-adapters/zcode-interactions.ts` 的 `questionResponse`](https://github.com/jingyi0605/Codingns4DSH/blob/63b0e449d1614339b082c5c256440bd1bffc4403/src/host/cli-adapters/zcode-interactions.ts#L69-L95) 将界面编号映射回原问题正文。[`src/host/cli-adapters/zcode-subscription.ts` 的 `normalizeBalance`](https://github.com/jingyi0605/Codingns4DSH/blob/63b0e449d1614339b082c5c256440bd1bffc4403/src/host/cli-adapters/zcode-subscription.ts#L133-L166) 按有效套餐归属筛选余额。

AgentHub 0.6.0 按 ACP 属性逐项提问。建议仅在明确匹配的反重力 ACP 会话中合并可选自填字段，保留必填与敏感字段校验。验收应覆盖选择、自填、取消和同名冲突，核对原调用只收到一次结果。该做法不适用于未接入的外部 IDE 弹窗。

## 常驻窗口、焦点和绘制

### [EchoIsland](https://github.com/FunplayAI/EchoIsland)

Windows 优先，Rust、Tauri 和 Direct2D/DirectWrite。macOS 面板仍在实验阶段，Windows 的 Codex 实时事件有兼容限制。适合研究常驻悬浮条与桌宠如何分别刷新。

- [`apps/desktop/src-tauri/src/native_panel_core/lightweight_refresh.rs` 的 `resolve_native_panel_lightweight_refresh_plan`](https://github.com/FunplayAI/EchoIsland/blob/a7ebfff5887f7edae285f71fac049d025361880f/apps/desktop/src-tauri/src/native_panel_core/lightweight_refresh.rs#L21-L44) 为滚动计数和桌宠独立决定是否刷新，主面板过渡时暂停两者。
- [`apps/desktop/src-tauri/src/windows_native_panel/d2d_resource_cache.rs` 的 `WindowsDirect2DResourceCacheState::sync`](https://github.com/FunplayAI/EchoIsland/blob/a7ebfff5887f7edae285f71fac049d025361880f/apps/desktop/src-tauri/src/windows_native_panel/d2d_resource_cache.rs#L15-L32) 比较物理区域和缩放键，仅键变化时登记重建。

AgentHub 0.6.0 在每次主窗刷新后都重绘桌宠。建议先分离两窗的刷新条件，保留现有 GDI。连续推送相同可见内容时应无额外主动重绘，缩放或待办数变化仍须及时更新。内存收益须实测。

### [Dynamic Island for Windows](https://github.com/d4kw1n/Dynamic-Island-Windows)

Windows 10/11，Tauri 2、Rust、React 19 和 WebView2。可借鉴展开、隐藏及跨屏后，透明区域仍能点击下层窗口的处理。

- [`src/components/Island.tsx` 的 `set_hit_rect`](https://github.com/d4kw1n/Dynamic-Island-Windows/blob/5d78a1d41e5242d37a97ffed5c28b3853a4d4923/src/components/Island.tsx#L369-L403) 配合 ResizeObserver 和浏览器逐帧回调合并布局变化，传递实际矩形与圆角，隐藏时区域归零。
- [`src-tauri/src/hit_test.rs` 的 `desired_click_through`](https://github.com/d4kw1n/Dynamic-Island-Windows/blob/5d78a1d41e5242d37a97ffed5c28b3853a4d4923/src-tauri/src/hit_test.rs#L170-L222) 根据窗口 DPI 换算光标位置并切换穿透。WebView 子窗口的拦截问题使它另有 16 毫秒轮询。

AgentHub 已按胶囊和气泡设置 Win32 窗口区域，宜保留事件驱动方式，补齐跨屏验收。100%、150%、200% 缩放下，圆角外和两块间隙应穿透，按钮边缘仍可点。避免为静止窗口增加常驻轮询。

### [AgentBar for Windows](https://github.com/michalstrnadel/AgentBar-Windows)

Windows，C#、.NET 8 和 WPF。托盘、悬浮窗及系统通知共用状态，特别关注异步更新期间的点击安全。

- [`src/AgentBar/Surfaces/SurfaceHub.cs` 的 `Push`](https://github.com/michalstrnadel/AgentBar-Windows/blob/24c6ec52c04e02cde0517e1955d76fab874ba074/src/AgentBar/Surfaces/SurfaceHub.cs#L119-L139) 将同一批会话和请求交给托盘与悬浮窗，演示数据不送入外部通知，额度变更另行分发。
- [`src/AgentBar/Island/IslandController.cs` 的 `Render`](https://github.com/michalstrnadel/AgentBar-Windows/blob/24c6ec52c04e02cde0517e1955d76fab874ba074/src/AgentBar/Island/IslandController.cs#L263-L294) 在鼠标按住或菜单打开时延迟重建，避免按钮移动和菜单意外关闭。按住期间画面可能暂时滞后。

AgentHub 已核对按下与抬起的指令，但更新仍可能改变布局。建议只延后非必要布局，撤销立即生效。按住批准时让另一条请求插队、原端撤销，松开不得误批任何一条。

### [AgentBar for macOS](https://github.com/michalstrnadel/AgentBar)

macOS，Swift 和 AppKit。演示如何让审批卡保留当前应用的键盘焦点，同时防止旧选择落到后续问题。

- [`Sources/AgentBar/IslandPanel.swift` 的 `canBecomeKey`](https://github.com/michalstrnadel/AgentBar/blob/ebdd778f54b697d1beaf76c510468a92ed6654ee/Sources/AgentBar/IslandPanel.swift#L6-L41) 使用非激活 NSPanel，只有用户进入说明编辑时才允许面板接收键盘。
- [`Sources/AgentBar/IslandController.swift` 的 `requestIdentity`](https://github.com/michalstrnadel/AgentBar/blob/ebdd778f54b697d1beaf76c510468a92ed6654ee/Sources/AgentBar/IslandController.swift#L282-L308) 发现同一文件名对应的新请求时，清除旧选项、页码和审批卡，并结束失效的编辑。此身份依赖其文件协议。

AgentHub 应沿用原会话和请求编号，区分聊天草稿与一次性问卷。Windows 和 Mac 都应验证弹窗不抢编辑器焦点，切换仍有效的请求保留草稿，同一会话换题后不继承旧答案。

## 审批与断线恢复

### [Vibe Halo](https://github.com/DaliBerr/Vibe-Halo)

Windows · Electron / Node.js。同一个问题可能经多个连接到达，用户只需确认一次。[`src/approval-store.js · enqueue`](https://github.com/DaliBerr/Vibe-Halo/blob/6d825f316345342063e7c5f3fc3c6b4ebf64f839/src/approval-store.js#L105-L121) 以客户端、会话和请求身份归并尚未结案的通知。[`src/decision-service.js · decideLocal`](https://github.com/DaliBerr/Vibe-Halo/blob/6d825f316345342063e7c5f3fc3c6b4ebf64f839/src/decision-service.js#L39-L56) 在写入决定前再次校验当前卡与到期时间，结果不确定时不向下一张卡重试。

**AgentHub 0.6.0 的差距与验收**　ZCode 本机问答每题限时 75 秒，但接收循环每次最多等待 350 毫秒，唤醒后缺少最终时间检查。建议按剩余时长等待，并在决定生效前复查单调时钟。验证截止前、恰好到期和逾期点击，后两种均交回原窗口。再让两条同名命令同时到达，确保每次选择只向已核实的原请求回填，不按文案相似度合并独立审批。

### [Clawd on Desk](https://github.com/rullerzhou-afk/clawd-on-desk)

Windows、macOS、Linux · Electron / Node.js。[`hooks/zcode-hook.js · sanitizeZcodePermissionDecision`](https://github.com/rullerzhou-afk/clawd-on-desk/blob/819e2f1b33f07fd4182d15b697197d9b8b324b47/hooks/zcode-hook.js#L375-L431) 将问卷答案逐项匹配题目原文并检查载荷大小。无效答案交回客户端，避免错误地放行。[`src/server-route-permission.js · rollbackZcodePermission`](https://github.com/rullerzhou-afk/clawd-on-desk/blob/819e2f1b33f07fd4182d15b697197d9b8b324b47/src/server-route-permission.js#L2110-L2194) 将桌宠气泡与原始表单分开处理，建窗失败就撤销队列、清理计时器，断线时保留「未决定」状态。用户仍可在原窗口回答，提醒失败也不会替用户作出决定。

**AgentHub 0.6.0 的差距与验收**　Rust 与 JS 两条 ZCode 路径都限制回填大小，但对敏感标记的拦截不完全一致。例如普通审批输入的 `isSecret` 在 JS 中会被拦截，Rust 尚未显式排除。建议复用同一批测试样例，验证隐私输入、无效答案、原端先答及断线都不会误发或自动批准。

### [ZCode ACP](https://github.com/william0wang/zcode-acp-app)

macOS 工作台使用 Rust / GPUI，Android 和浏览器共享 React / TypeScript 界面，Android 由 Tauri 2 承载。[`src/lib/acp.ts · handleMessage`](https://github.com/william0wang/zcode-acp-app/blob/c2fcaed29ea2da209cb35df5cf461165f5e740c9/src/lib/acp.ts#L285-L350) 按请求编号分派问卷和取消事件。[`src/store/appStore.ts · onState`](https://github.com/william0wang/zcode-acp-app/blob/c2fcaed29ea2da209cb35df5cf461165f5e740c9/src/store/appStore.ts#L2717-L2755) 断线清空失效回调，通过 [`src/store/appStore.ts · scheduleReconnect`](https://github.com/william0wang/zcode-acp-app/blob/c2fcaed29ea2da209cb35df5cf461165f5e740c9/src/store/appStore.ts#L2446-L2453) 延长重连间隔。恢复范围限已接入的 Hub 会话。连接恢复后需要从原服务重新获取状态，仅凭本地缓存无法判断问题是否已被他人处理。

**AgentHub 0.6.0 的差距与验收**　ZCode 插件的交互订阅遇错会标记结束，同一会话和工作区保持不变时不会重新订阅。建议对暂时断开做有上限的退避重试，权限拒绝则停止。测试同会话重连、旧订阅迟到事件、其他窗口已答三种场景，仅恢复原端仍待答的卡片，禁止自动重发答案。

## 桌宠与按需加载

### [AgentPet](https://github.com/ntd4996/agentpet)

macOS 使用 Swift 与 SwiftUI，Windows、Linux 共用 Tauri、Rust、TypeScript 和 Canvas。这里核对的是后两端的实现。

[windows/src/state.ts · aggregateMood](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/state.ts#L149-L154) 把多会话汇总为一个表情，工作中排在等待之前。[windows/src/pet.ts · clipBands](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/pet.ts#L323-L345) 合并同一动作各帧的可见轮廓，按动作、缩放与尺寸缓存点击区域，减少拖动边缘抖动。[STATE_FPS](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/pet.ts#L23-L30) 让工作、等待、空闲分别以每秒八帧、四帧、三帧播放，便于用户凭动作判断状态。

AgentHub 0.6.0 在 Windows 每次主面板刷新都会重绘已开启的桌宠。建议复用绘制结果，优先提示可回答的请求，再显示只读提醒与运行任务。验收时同时放入三类会话，点击桌宠应打开可答题。相同快照重复一百次，不应新增桌宠重绘。

### [VPet Agent Pet](https://github.com/WindyWin/vpet-agent-pet)

Windows、macOS、Linux 使用 C++17 与 Qt 6，宠物旁的答题功能需手动启用。[starter/src/interactions/service.cpp · Service::applyResult](https://github.com/WindyWin/vpet-agent-pet/blob/b2b200dd1f78676a2996e711cf5f79ce89965766/starter/src/interactions/service.cpp#L459-L514) 区分已接收、已拒绝和结果未知，按连接、命令编号及请求版本核对迟到的回执。[starter/src/providers/codex-bridge.mjs · answerRequest](https://github.com/WindyWin/vpet-agent-pet/blob/b2b200dd1f78676a2996e711cf5f79ce89965766/starter/src/providers/codex-bridge.mjs#L647-L676) 校验连接代次与选项，提交后等待原问题关闭。该桥只接单题，[Windows 上的 Codex 控制通道尚未验证](https://github.com/WindyWin/vpet-agent-pet/blob/b2b200dd1f78676a2996e711cf5f79ce89965766/starter/docs/interactions.md#L194-L198)。

AgentHub 0.6.0 已区分三种送达结果，但桌面桥会移除超时任务。可短暂保留不含正文的请求标识，核对迟到的回执。验收时模拟断连与乱序，旧回执不得改写新题，也不得自动重发。只有同一客户端对同一请求给出明确回执，才可将未知状态改成已确认。

### [CodePet](https://github.com/nokryong/CodePet)

桌面端基于 Electron，覆盖 Windows、macOS 和 Linux。Windows 另有实验性 .NET 桌宠。[src/windows-native-pet.js · publishState](https://github.com/nokryong/CodePet/blob/a4f3bfaa339f7535193569e118de96132e481882/src/windows-native-pet.js#L94-L118) 只在状态变化时通知原生进程，用户打开聊天、设置或用量时才启动 Electron 界面。[src/provider-usage.js · fetchAntigravityUsage](https://github.com/nokryong/CodePet/blob/a4f3bfaa339f7535193569e118de96132e481882/src/provider-usage.js#L303-L334) 按账号提示或命令路径区分查询，复用进行中的请求并[缓存五分钟](https://github.com/nokryong/CodePet/blob/a4f3bfaa339f7535193569e118de96132e481882/src/provider-usage.js#L30-L60)。查询依赖已安装的反重力命令行工具。命令路径无法可靠区分账号，切换账号后应废弃旧值，不能将上一个账号的余额带入当前会话。

AgentHub 0.6.0 已有原生桌宠和手动额度查询，但失败提示混合了登录、超时与解析错误。建议区分原因并标明旧值时间。用未登录、超时和真实零余额分别验收，失败不得写成零，静默刷新不得启动 CLI。

## 套餐与用量统计

### [ZCodeBox](https://github.com/ByteRax/zcode-token-usage-statusbar)

Windows、macOS 的 ZCode 插件，采用 JavaScript / CommonJS。团队额度、个人套餐和 Start Plan 各有读取路径。[src/quota/03-adapters-plan.cjs 中的 teamSelectionOf](https://github.com/ByteRax/zcode-token-usage-statusbar/blob/4c5d865e8562a918578e0e95fbd600ee41cff722/src/quota/03-adapters-plan.cjs#L111-L134) 依据当前团队及项目确定范围。[quota-client.cjs 中的 normalizeQuotaBody](https://github.com/ByteRax/zcode-token-usage-statusbar/blob/4c5d865e8562a918578e0e95fbd600ee41cff722/quota-client.cjs#L387-L447) 将 `TOKENS_LIMIT` 与 `CREDIT_LIMIT` 视为同类，工具调用单列。[normalizeZcodeStartBalance](https://github.com/ByteRax/zcode-token-usage-statusbar/blob/4c5d865e8562a918578e0e95fbd600ee41cff722/quota-client.cjs#L463-L503) 则按有效套餐和模型筛选赠送量。

**对 AgentHub 的启示**　0.6.0 的桌面缓存解析只识别前一种枚举，可能漏掉 Z.ai 团队套餐。[ZCode 官方 isSameLimitCategory](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/packages/ui/src/lib/codingPlanQuotaPresentation.ts#L5-L78) 也认定两者等价。建议沿用本机快照，不扩展凭据访问。验收时对同一窗口分别输入两类枚举，已用 18% 都应显示剩余 82%。同一数据重复上报只计一次，身份或数值冲突时保留未知。

### [AgentHUD · codez-yydd](https://github.com/codez-yydd/AgentHUD)

Windows、macOS 桌面应用，Tauri 2、Rust、React 及 SQLite，与 jazzenchen 的 Agent HUD 是不同项目。[src-tauri/src/zai.rs 中的 entry_from_result](https://github.com/codez-yydd/AgentHUD/blob/362f78762f3f3b4037e990e804f3dcf2272e8619/src-tauri/src/zai.rs#L104-L160) 分开呈现五小时、周、MCP 调用次数，区分凭据失效与查询失败。[src-tauri/src/agent_quota_history.rs 中的 try_append 和 duplicate](https://github.com/codez-yydd/AgentHUD/blob/362f78762f3f3b4037e990e804f3dcf2272e8619/src-tauri/src/agent_quota_history.rs#L193-L257) 按来源、登录期间和时间去除同秒重复样本。这适合做历史趋势，同秒内变化的实时状态需单独处理。

**对 AgentHub 的启示**　0.6.0 已区分短周期和周额度，但丢弃了工具次数。可将 ZCode 官方 `mcpQuota.aggregate` 的有效读数单列在详情。验收时只给 MCP 数据，主环仍应为未知；只有登录失败时才提示重新登录。切换账号后不继承上一个账号的百分比。

### [Token Monitor](https://github.com/Javis603/token-monitor)

Windows、macOS、Linux 的 Electron 桌面应用，使用 JavaScript 和 SQLite。[src/shared/providers/zcode/sessionMetadata.js 中的 databaseStamp 与 readSessionRows](https://github.com/Javis603/token-monitor/blob/ae1bc8900fc61e8af1dc1147ccab4e2e5aa14354/src/shared/providers/zcode/sessionMetadata.js#L60-L142) 同时检查主库及 WAL 日志，只查需要的会话编号。无匹配行可暂存，查询失败则下轮重试。[src/shared/providers/zai/limits.js 中的 zaiUsedPercent](https://github.com/Javis603/token-monitor/blob/ae1bc8900fc61e8af1dc1147ccab4e2e5aa14354/src/shared/providers/zai/limits.js#L36-L69) 将总量、剩余量和当前用量换算为百分比，保留缺失值。

**对 AgentHub 的启示**　0.6.0 已监听主库与 WAL，并通过任务类型区分分支和子智能体。下一步应验证暂时锁库后能否恢复、缺字段时能否识别真实零值。验收用同名项目、用户分支和子任务，修改 WAL 后主会话仅更新一次，保留分支，隐藏子任务。额度换算仅用于单位和总量含义已确认的来源。

## 反重力交互与额度

### [AG2RN](https://github.com/imnomad/ag2rn)

Windows、macOS、Linux 桌面端使用 Electron，Node.js 服务把反重力界面状态同步给远端。托盘与控制中心分开管理，普通对话、内置问卷和权限框分别纳入快照。内置问卷通过 CDP 操作当前界面，依赖控件和焦点，客户端更新后可能失效。

- 源码见 [`packages/desktop/src/main.js` · `createTray`](https://github.com/imnomad/ag2rn/blob/66d74b736f51f71d3c77ed54437c6386b5d772bc/packages/desktop/src/main.js#L134-L154)、[`server.js` · `fireBurstCaptures`](https://github.com/imnomad/ag2rn/blob/66d74b736f51f71d3c77ed54437c6386b5d772bc/server.js#L799-L823) 和 [`server.js` · `/submit-dialog`](https://github.com/imnomad/ag2rn/blob/66d74b736f51f71d3c77ed54437c6386b5d772bc/server.js#L1775-L1819)。
- AgentHub 0.6.0 的 [PreToolUse](https://antigravity.google/docs/hooks/#pretooluse) 仅提示内置问卷，另用 `agenthub_ask` 接收可作答的 MCP 请求。可借鉴事件分类与去重，保留官方通道。验收时在两个同名项目同时提问，切换窗口后旧卡不得向当前会话补发文字。

### [Antigravity Remote](https://github.com/DrOpenSource/AG-Remote)

Windows、macOS、Linux 上的 TypeScript 扩展与 PWA 通过本地适配器衔接 IDE。审批时重新核对会话、执行轨迹与步骤编号，提交后再次读取状态。该方式依赖客户端内部协议。前端提供自填入口，但这一版 `approve` 未转发 `_response`，不能据此认定内置问卷答案已送达。

- 源码见 [`src/pwa/app.js` · `submitApprovalResponse`](https://github.com/DrOpenSource/AG-Remote/blob/792d9a314de83db41be1b02e28a2f304625d9f2f/src/pwa/app.js#L2388-L2402)、[`src/adapter-antigravity/index.ts` · `approve`](https://github.com/DrOpenSource/AG-Remote/blob/792d9a314de83db41be1b02e28a2f304625d9f2f/src/adapter-antigravity/index.ts#L302-L311) 和 [`src/adapter-antigravity/ls-bridge.ts` · `respond`](https://github.com/DrOpenSource/AG-Remote/blob/792d9a314de83db41be1b02e28a2f304625d9f2f/src/adapter-antigravity/ls-bridge.ts#L444-L459)。
- AgentHub 应区分「已提交」与「原端已处理」。保留原会话续聊和单次审批的独立入口。验收时让原端抢先作答或延迟回执，旧请求应失效或提示待核对，不能显示确认成功或自动重试。

### [Codex Usage](https://github.com/upstream-ray/codex-usage-monitor)

Windows 原生 Rust 与 Win32 任务栏组件。它为不同服务维护独立采集状态，按指定模型组提取五小时及周额度，找不到目标组时留空。低余额时缩短采集间隔，失败后退避，过期时间从上次成功更新计算。

- 源码见 [`src/poller.rs` · `select_antigravity_group`](https://github.com/upstream-ray/codex-usage-monitor/blob/0f17e4a40945e949a9b83bbd58f3da1323c6ff41/src/poller.rs#L1209-L1264)、[`src/quota_refresh.rs` · `retry_interval_ms`](https://github.com/upstream-ray/codex-usage-monitor/blob/0f17e4a40945e949a9b83bbd58f3da1323c6ff41/src/quota_refresh.rs#L91-L122) 和 [`src/quota_refresh.rs` · `is_stale`](https://github.com/upstream-ray/codex-usage-monitor/blob/0f17e4a40945e949a9b83bbd58f3da1323c6ff41/src/quota_refresh.rs#L124-L146)。
- AgentHub 0.6.0 已分组处理百分比，但会丢弃 [官方 CLI](https://antigravity.google/docs/cli/commands/usage/) 和[状态行](https://antigravity.google/docs/cli/statusline/)返回的剩余数量。应保留单位并显示采样时间，不新增后台联网。验收覆盖数量为零、只有周额度、跨池缺项与到期清除，禁止把数量换算为百分比。

## 扩展生命周期与用量卡

### [Magpie](https://github.com/yetone/magpie)

Go 运行时。[`Reconcile`](https://github.com/yetone/magpie/blob/baf6f86d6fd034b033d1076f09a5b2130369e168/internal/pluginrt/pluginrt.go#L221-L276) 根据服务依赖确定启停次序，先撤下消费方，再撤服务。[`dispose` 与 `undo`](https://github.com/yetone/magpie/blob/baf6f86d6fd034b033d1076f09a5b2130369e168/internal/pluginrt/pluginrt.go#L343-L367) 逆序执行已登记的清理动作，单个回调出错也会继续释放。AgentHub 可在观察关闭、插件重载、工作区切换时先使旧回调失效，再取消定时器和订阅。保留固定的四个适配器即可。验收时先断线后关闭观察，再模拟旧回调抵达，原问题不应复活。

### [Magpie 社区插件 · 每日用量卡与 ZCode](https://github.com/magpie-community/plugins)

[每日用量卡的 `load`](https://github.com/magpie-community/plugins/blob/47d016286bf5349da02322b8dca0c44528aad426/packages/day-card/page/app.js#L501-L527) 通过受限的 `usage:day` 接口读取指定时区的统计，用请求序号丢弃过时的返回值。[ZCode 的 `limitWindows`](https://github.com/magpie-community/plugins/blob/47d016286bf5349da02322b8dca0c44528aad426/packages/zcode/index.mjs#L635-L660) 识别 MCP 月窗口及数值的有效性。字段语义依数据源而定，不能直接照搬到不同结构的 ZCode 桌面缓存。AgentHub 可让用量页只消费规范化结果，分开展示套餐剩余、工具次数与会话消耗。当前并无完整日账本，不能用最近会话合计冒充今日消费。验收时验证账号切换后旧样本不会覆盖新结果。

## 后续维护

新增适配器时，记录上游提交、关键函数、覆盖平台、失效条件、对应的自动化用例和验证日期。接口升级先更新契约用例，再修改适配器。参考设计时优先按公开接口自行实现。若将来引入第三方代码或图像，需逐项核实授权及署名范围。
