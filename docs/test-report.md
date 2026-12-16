# 0.11.0 Alpha · 提醒、额度和收起

[计划](plan-0.11.0.md) · [本版验收步骤](ci.md) · [原生运行记录](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)

本地验证已通过 Rust 单元与集成测试、Windows GNU 交叉构建、Linux 与 Windows Clippy。完整通信和原生界面结果以对应提交的工作流为准。

| 项目 | 回归检查 |
|---|---|
| 通知 | 升级保留旧设置，拒绝无效动效。验证等待和完成共 64 种开关组合、完成 3 秒截止、真实待办持续到展开或处理、动作不改变点击目标 |
| 收起 | 检查反向展开时沿用上个可见位置。Windows 原生窗口检查 5 个位置和 4 种缩放、末帧区域一致、编辑器草稿不丢。Mac 检查四个方向的裁切矩形和中间帧可见区域的像素不透明度 |
| 滚动 | Windows 细分输入、反向与首尾，原生裁切和点击检查。Mac 滚轮合并与触控板直通，离屏滚动视图检查 |
| Mac 停靠 | 负坐标显示器、刘海两翼留白、左右边缘、菜单栏水獭、智能体图标、Dock 可见性与压缩包资源比对 |
| 桌宠 | 跨轮、静音/省电/减少动态、计时器取消、休眠与唤醒、切换任务时的姿态。第 0 帧只作静态展示 |
| 额度 | 检查 0%、10%、11%、25%、26%，以及多周期和无数据。Windows 进一步检查隐藏数字时的实际色点 |

[第 17 次构建](https://github.com/FF926/AgentHub/actions/runs/49804961857)在 macOS 15 Intel 虚拟机离屏绘图时遇到 Metal 的 `Target device architecture is nil` 断言。[同类运行器问题](https://github.com/actions/runner-images/issues/15251)。两种架构现在都用 CoreGraphics 检查缩放图标像素、实际裁剪路径内的不透明度和路径外的透明度，同时检查原生视图布局。Apple Silicon 和本地 Mac 额外执行 SwiftUI 图标、裁剪快照检查。GitHub 的 Intel 环境不调用会触发断言的离屏 SwiftUI 光栅化接口。正常启动时的绘制方式不变。

原生自检使用隔离会话和演示数据。合成器、显卡与多显示器的实测需在目标机器逐帧检查。

---

# 0.10.0 Alpha 灵动岛、桌宠与鼠标移入

[六步计划](plan-0.10.0.md) · [技术参考](island-references.md) · [桌面流水线](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml) · [实机复核](ci.md)

| 项目 | 可复现验证 | 结果与边界 |
|---|---|---|
| 指针移入 | Windows 时序测试、命中区域检查、`--ui-smoke` 原生更新区域检查。Swift 跨额度切换测试 | 本地模型检查通过。Win32 自检模拟连续移动 24 次、迟到的悬停事件和移入聊天区。Mac 测试 100 次快速掠过及 50 次切换。屏幕是否曾出现空白帧仍需实机观察 |
| Active task | `scripts/verify-codex.py` 使用真实 CLI、隔离用户目录和本机模拟模型，触发 `thread/compact/start`。配合 `scripts/verify-log-history.py` 和 Rust 回归 | 在 0.9.0 复现额外摘要。新版保留真实回答和普通同名标题，不为已识别的独立压缩操作发完成提醒。若旧日志既无标记也无匹配检查点，按原文保留 |
| 客户端覆盖 | [注册表](../src/providers.rs)、[接入矩阵](../README.md#能回复哪些会话)及独立客户端测试 | Codex、Claude Code、ZCode、Antigravity 可交互。OpenCode 只读。模拟宿主通过不代表所有实际客户端版本都能原会话回复 |
| 灵动岛 | `cargo test --test windows_island`、`cargo test --test pet_profiles`、Swift 桥接测试及两端原生自检 | 绑定原任务、过期拒绝、关闭回经典、隐藏数字、进度范围、设置持久化和演示隔离。本地验证通过 |
| 桌宠 | `cargo test pet::`、[离线图集](pet-contract.md)、[主题约束](../schemas/otter-v1.schema.json) | 检查 8 个姿态各 13 帧、原生接口与 Rust 像素一致、回退、低功耗采样和主题导入。无新图像运行库 |
| 完成状态 | `cargo test bridge::activity` 及 `cargo test --test conditional_snapshot` | 演示请求按问答、审批、完成、并行任务恢复顺序流转。6 秒后无新消息也可收到更新，不多响一次。异常、取消连接、待机和旧记录均不推测成功 |

本地执行 Linux 与 Windows GNU 严格 Clippy 以及 Windows x64 交叉构建。当前 Linux 沙箱不允许本机套接字。命名管道、Unix 域套接字、原生 UI 与双架构打包结果见同一提交的工作流。真实账号、桌面音量、不同显卡、屏幕录制与长时间功耗另行核验。

# 0.9.0 Alpha 问卷、交互和消息提醒

[实施计划](plan-0.9.0.md) · [对应提交的桌面构建与自检](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml) · [ZCode 接入步骤](zcode-interactions.md)

下表记录本地通过的回归和原生环境的复核方法。原生程序的执行结果以同一提交的工作流为准。演示截图和模拟宿主均使用临时数据。

| 步骤 | 本地验证 | 在原生系统复核 |
|---|---|---|
| 01 问卷 | `node scripts/verify-zplugin.mjs` 模拟会话目录空闲、实时待答及「哪个更好笑」两项选择。核对第二个选项交给原请求，权限不足、撤销和重复提交不发送。Rust 验证只读提示升级为真实请求 | 工作流运行插件、真实本机进程通信和问答钩子。Windows 在打开的详情中替换表单并检查两个选项与自填入口。普通 ZCode 项目仍需用本机问答接入验证 |
| 02 托盘 | Windows 回调转发通过交叉编译。Swift 通过语法检查 | Windows `--ui-smoke` 向真实窗口发送鼠标和键盘事件，核对转发、重开窗口和菜单构造。Mac `--smoke-test` 核对首击。实际用 Explorer 单击、右键两次并选择菜单项 |
| 03 跳转 | `cargo test --test windows_navigation` 和桥接测试覆盖完整标识、过期目标、工作区切换和禁止夹带决定。插件模拟确认打开原任务 | 在支持的 ZCode 宿主或注册会话链接的 Codex 桌面版核对项目及原会话，消息数应保持不变 |
| 04 提醒 | `cargo test bridge::alerts` 覆盖历史、进度、过期、失败、重复、静音后刷新、待答升级及答完后又收到延迟状态。只有新等待或完成才产生提醒 | 连续运行两个任务，分别触发问题和完成，检查待答优先。Mac 用临时轻提醒，Windows 由系统显示通知 |
| 05 声音和弹窗 | `cargo test --test windows_notifications` 及 Swift 通知状态测试通过。测试静音、同批请求、关闭弹出、更新已打开的问卷 | 试听系统声音，分别关闭两类自动展开，核对静音与输入中不抢焦点。系统勿扰、音频输出需要在实际设备核对 |
| 06 数字 | `cargo test --test pet_profiles` 验证旧配置迁移、开关持久化、演示隔离。Windows 模型验证隐藏数字后仍保留入口 | 同时隐藏消息数量和用量数字后重启，检查提示点、用量环和详细读数 |
| 07 窗口 | `cargo test --test windows_outline` 遍历 9 档 DPI 和 7 种尺寸，检查半透明边缘与不透明区域相接，无底色泄漏。保留原生输入控件 | 原生自检核对开合动画与绘制，白底图用于观察轮廓。请用高对比桌面在 100%、125%、150% 缩放反复展开、收起、跨屏。单帧截图不能证明没有瞬时闪烁 |

本地执行 Rust 测试、Linux 与 Windows GNU 全目标 Clippy、ZCode 模拟宿主、经历过安装和卸载的隔离钩子配置、模拟历史与额度、真实 Codex CLI 接入本地模拟模型。Linux 工作区限制本机套接字，跨进程端到端、系统界面及打包另由桌面流水线运行。Swift 本地桥接测试使用替代界面对象，不替代 Apple 原生测试。

# 0.8.0 Alpha 审批、动效与皮肤

[实施前的逐项计划](plan-0.8.0.md) · [桌面流水线](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml) · [皮肤格式](skins.md)

下表记录本机可复现的验证。原生窗口、跨进程通信和打包以相同提交的 GitHub Actions 记录为准。每行的用例名称可作为 Rust 测试筛选词，Swift 测试在 macOS 应用的 `--smoke-test` 中运行。

| 步骤 | 测试与观察 | 本机结果 |
|---|---|---|
| 01 顺序 | `bridge::review`、`prompt_queue_order`、Swift `checkDecisionQueue`。同秒反序、标题刷新、同源多请求和只读记录 | 通过。首条处理后下一条使用自己的令牌，后台更新时间不改序 |
| 02 截止 | `codex::external::permission`。检查等待时长及截止前 1 纳秒、到期、迟到、断线、错误令牌 | 通过。75 秒为钩子上限，最后一次等待不越界。到期和失联均无决定 |
| 03 连点 | `decision_delay`。同会话换请求、旧定时器、359 和 360 毫秒。Win32 原生测试另发连续点击和长按键 | 模型通过。旧回调不能提前解除保护 |
| 04 操作语义 | `reject_ambiguous`、`handoff_is_a_capability`、Claude 钩子、ZCode 多题、ACP 表单及 Codex 订阅 | 通过。缺选择或混合操作拒绝，收起无回传，明确交回不提交部分答案，跳过按客户端规则提示 |
| 05 审批核对 | `native_approval_disclosure`、`deadline_display`、Swift `checkInteractions`。中文路径、长内容、敏感参数、缺失期限 | 通过。保留可安全核对的参数，超长或不适合展示时不提供盲批。未知期限不显示虚构秒数 |
| 06 分层渲染 | `pet::tests`。逐像素比对原生桥和 Rust 返回的 7 × 13 个画面，检查透明边界以及手、眼、脚、电脑和标记的独立变化 | 通过。七种静态姿态可区分，缓冲区两端哨兵未变 |
| 07 并发 | `pet_counts_only`。0、1、2、3、4 个主任务，含副本和隐藏子任务 | 通过。按合并后的会话计数，3 项以上共享忙碌姿态 |
| 08 提醒 | `one_burst_per_pose`、Swift `checkPet`。重复通知、计数变化、同数量换令牌、点击定位 | 通过。首个待办变更才重新提醒，静态角标保留 |
| 09 悬浮窗 | `clipped_panel_reverses` 与 Swift 过渡调度。展开途中收起再反向、立即停止 | 通过。模拟 144 组缩放、停靠与边缘坐标均未越界，终态停止计时。Windows 采用 240/150 毫秒的裁剪过渡，Mac 使用原生弹簧与缓出 |
| 10 低功耗 | `sleep_wake_and_power_policy`、`interaction_wakes_idle` 与 Swift 调度。重复事件、45 秒休眠、唤醒及系统策略变化 | 通过。Swift 计时实测约 45 秒后只重绘一次睡姿，收到待办立即唤醒。普通动作最多 12 帧，节电仅保留提醒和完成的 3 帧，减少动态时无逐帧播放 |
| 11 皮肤 | `pet::skin`、`--test pet_profiles`。两份示例、导入后删除源文件、非法字段、写入失败、重启和演示隔离 | 通过。仅保存验证后的数据，错误不覆盖，恢复默认保留自定义包 |

## 原生运行与复查

[第 12 次桌面构建](https://github.com/FF926/AgentHub/actions/runs/49739813330) 针对 [4af76a1](https://github.com/FF926/AgentHub/commit/4af76a1c2f19d9dc19c717efaaf2a0a83d3f5898) 完成。Windows x64、Apple Silicon、Intel Mac、Linux 核心与分发包校验全部通过。该次为 main 推送，未执行标签发布。Windows 原生生成的问卷、审批与外观截图已经逐张复核。Mac 两端均运行了打包应用的冒烟测试，包含真实窗口的布局和请求回传。协议测试使用隔离的模拟宿主。

复查发现原桌宠右上角的数字会与举手提醒的感叹号重叠。两端将数字放在左上角，感叹号保持在右侧。修正后复跑模型、共享渲染、CLI、静态检查与桌面流水线。分发时按最终提交核对 ZIP，不混用首轮产物。

## 绘制成本

在 Linux x86-64 上运行 `cargo run --release --locked --example otter-bench`，预热 910 帧，轮换七种姿态和十三个帧号。三轮各 9,100 帧，平均每帧分别为 25.59、25.38、23.90 微秒。每次分配的 96 × 96 RGBA 缓冲区为 36 KiB。仅测共享 Rust 绘图和缓冲区创建，不含界面合成、消息循环、外部进程或整机能耗。实际软件按事件播放短动作，静止时不连续绘制。

## 如何复验

- `cargo test --locked` 覆盖 Rust 核心、Windows 交互模型、渲染和子进程配置。单独运行 `cargo test --locked --test native_ipc -- --ignored` 需要允许本机套接字。
- `cargo clippy --locked --all-targets -- -D warnings` 用于本机，附加 `--target x86_64-pc-windows-gnu` 检查 Windows 代码。Windows GNU 交叉编译检查了可执行文件格式。发布包由原生运行器另行构建。
- 真实 Codex CLI 对接本地合成模型，覆盖两线程、四题、自填、排队取消、原线程恢复。ZCode、Claude、Antigravity 使用隔离的宿主或协议样例。Linux 上 Swift 时序与状态测试以替代显示类型连接真实 Rust 静态库，不计作 AppKit 窗口通过。
- 运行工作流中的 `scripts/verify-*`，再分别运行 Windows 两种冒烟测试和两种 Mac 架构冒烟测试。核对最终 ZIP 的可执行文件、权限、版本、示例和 SHA-256。

## 验收边界

本机沙箱禁止建立 Unix 监听套接字，完整 IPC 由原生运行器复验。没有使用个人登录账号发起真实授权。仍需在日常设备实测多显示器、不同缩放、系统电源切换、手感、内存和实际耗电。未知截止、原生客户端抢先处理及宿主不公开的审批通道不能用本地倒计时保证。交回会恢复原客户端策略，已有权限可能允许操作继续执行。

# 0.7.0 Alpha 按需刷新与交互恢复

[审阅的源码](references.md) · [实施前方案](optimization-0.7.0.md) · [按提交查看桌面构建](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)

- **响应体积**　`cargo test --locked --test conditional_snapshot -- --nocapture` 在本次四会话演示中测得完整 JSON 5,250 字节。相同版本连续查询 100 次，每次 28 字节，不含会话正文。作答后下次读取恢复完整内容。该值受演示数据影响，无法据此推算 CPU、内存或耗电。
- **进程调用**　`scripts/verify-usage.py` 在独立用户目录模拟客户端。对同一在途请求重复点击 10 次，只启动一次 agy 版本检查与一次用量查询。另测后台读取 Codex 时连续请求三次反重力，结束后补查一次。关闭观察后丢弃在途结果。
- **额度**　`verify-agy-quota.py` 和 `verify-zcode-quota.py` 用离线样本覆盖百分比、真实零、原始数量、模型组、团队额度、仅 MCP、身份冲突与过期。真实客户端版本是否提供字段需在账号环境核验。
- **原请求**　ZCode 用模拟扩展宿主核对掉线重订、旧回调、权限撤销和单次作答。反重力 ACP 用模拟客户端核对可选自填及必填项。Codex CLI 使用真实进程及本地模拟模型测试并发、续聊、排队、拒绝跨线程与重复提交。外部控制连接的迟到回执由协议模拟器验证。
- **桌面端**　Windows 状态测试覆盖桌宠去重、用量页和问答优先。Mac 检查条件读取和定时失效。本地环境禁用 Unix 域套接字，跨进程回归、原生窗口和包校验以相应提交的 CI 日志为准。真实账号授权、跨屏焦点和资源对照见[设备验收](ci.md#070-alpha-手工验收)。

# 0.6.0 Alpha 悬浮问答与原请求审批

- 原生界面覆盖自动通知、只读过滤、收起、静音、选项、自填、键盘提交、逐题处理、待办切换和旧请求拒绝。Windows 构建另输出原生问卷截图。
- ZCode 通过隔离用户目录安装、重启子进程、提交多题、跳过、取消和显式审批。插件使用模拟扩展宿主，核对原始问题、原会话、重复提交保护与普通消息隔离。
- Codex 已有会话的控制协议由模拟服务端重放，另测审批钩子。真实 Codex CLI 配合模拟模型验证托管问卷。Claude Code 和 ACP 使用模拟客户端。
- Antigravity 使用模拟的 PreToolUse 事件与真实 MCP 标准输入输出进程。独立问答工具不接管内置 ask_question。
- 各平台单元测试、隔离通信、界面与产物校验以[本次提交的运行记录](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)为准。没有访问个人账号或验证具体设备上的授权。

# 0.5.2 Alpha 桌面回复与连接诊断

- ZCode 扩展测试覆盖授权确认、拒绝和撤销、预览超时、优先核对已打开的旧任务、重复标识、子任务、工作区冲突、拒绝自动重发。主程序测试覆盖失去授权时撤销排队请求，以及诊断信息去除项目名、消息与目录。
- Antigravity App 测试覆盖启动器路径、已移动的配置、中文与命令行特殊字符、错误目标、客户端报错和回执缺失。独立 IDE 不使用 App 的发送通道。
- [构建工作流](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)用模拟扩展宿主和模拟 agentapi 验证本机通信。个人账号、具体客户端版本和现有任务的送达状态仍需在设备上确认。

# 0.5.1 Alpha 额度、会话合并和原会话回复

- 合成的 ZCode 桌面写入日志覆盖分块、不同编码、Coding Plan、Start Plan、过期、删除和截断。Antigravity 覆盖 CLI 输出、状态行、来源分组和过期。用量测试不访问个人账号。
- 会话列表按客户端与完整标识合并，回归覆盖同目录同标题、待办顺序、重复通知、托管退出、子会话及真实用户分支。聊天记录测试覆盖分页、分段、表单、相同文本和更新后的记录。
- 本地真实 Codex CLI 配合模拟模型检查原会话回复。仿真 Claude CLI 校验完整 UUID 及每次恢复参数。Antigravity ACP 在恢复失败、忙碌和身份不符时拒绝。桌面扩展测试使用模拟 ZCode 宿主及模拟 agentapi，对接真实进程通信。以上不代表个人账号已实测送达。
- [工作流记录](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)提供每次提交的各平台结果。

# 0.5.0 Alpha 原会话与 Markdown

- 本地隔离测试覆盖重复点击、同项目错会话、连接过期、工作区变化、关闭观察和无法确认的回执。脚本验证插件导出、配置备份与无损卸载。
- Markdown 使用 UTF-16 位置供两端渲染，测试中文、表格、列表、代码、表情符号及原文切换。Windows 生成演示数据截图，Mac 以 AppKit 组件自检。
- [四平台工作流](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)在独立目录中以模拟的 ZCode 宿主和 agentapi 运行真实的本机通信流程。这些测试不验证个人账号授权、特定客户端版本或模型服务。

# 0.4.0 Alpha 聊天记录与 Antigravity 续聊

在隔离目录下运行以下本地检查。桌面版原生界面、IPC、签名与构建结果以[本次提交对应的工作流](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)为准。

| 检查 | 结果 |
| --- | --- |
| 聊天记录 | Codex 两段日志首次 32 条，展开共 80 条。切换到 Claude Code 并关闭后，上一条会话的正文不再出现。通过 |
| 本机其他来源 | Antigravity App、CLI、IDE 每组 80 条模拟消息，另测 ZCode、OpenCode 本地库。工具日志、思考内容和来源冲突均不展示。通过 |
| 续聊 | 模拟 agy acp 分页定位并恢复指定会话，合并新旧对话。拒绝错误路径、忙碌、缺失或来自 App、IDE 的原位发送。通过 |
| 表单问答 | 本地模拟模型与真实 Codex、Claude Code 客户端验证中文问答、追问和重启。单元测试覆盖问答只在内存中时的去重、保留连续相同消息及切换会话。通过 |
| 桌面截图 | 使用内置演示数据，不包含个人账号或真实聊天记录 |

未使用个人账号联调 Antigravity，能否恢复取决于本地版本提供的会话列表和恢复能力。若原应用没有保存可读取的记录，不能从状态摘要还原对话。

# 0.3.0 Alpha 原会话发送与悬浮条

以下联调使用 Linux 和隔离的临时目录，没有接触用户的真实会话或账号。Windows 和两种 Mac 的原生检查记录见[对应提交的工作流](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)。

| 场景 | 验证方法与结果 |
| --- | --- |
| 原 Codex 窗口仍在运行 | 真实 Codex CLI 0.172.0-alpha.2 与本地模拟模型。原进程持有写锁，第二个进程只读核对后在运行中和空闲时各发送一次中文消息。前者在队列中只读回一条，原进程最终读回完整三轮，两个消息各出现一次，队列已清空 |
| 并发与过期操作 | 两个独立会话并行，旧请求、重复操作、错误线程、错误目录、回合已变化时拦截。另测关闭观察后失效、普通排队与取消、重启续聊和运行中追加 |
| 同项目三个日志 | 构造 341 KiB 首行和分段文件。与元数据匹配的分段可连接，无法从文件名佐证的进入核对，明确冲突的拒绝发送。最近消息和额度按来源归属，工具输出与上下文不会进入预览 |
| 其他接入 | 真实 Claude Code CLI 配合本地模拟模型，验证中文提问、原会话追问、重启与用量。Antigravity、ZCode 只通过本地模拟 ACP 进程验证协议。用量查询脚本使用合成数据 |

原生队列的回执只代表原客户端已接收。账号策略、已安装的 Codex 桌面版本和所用模型会影响实际执行。该方式不处理其他窗口正在等待的审批。桌面自检中的进度、对话与额度均来自演示数据。界面设计参照 Agent HUD 的简洁模式和 [Apple HIG](https://developer.apple.com/design/human-interface-guidelines/)，结合[跨平台设计审阅指南](https://github.com/dickwu/apple-design-skill)检查按钮层级、键盘输入和状态反馈。

# 0.2.0 Alpha 本地测试记录

以下测试使用 Linux x86_64 环境与隔离的测试目录。原生操作系统上的实际构建、启动和打包校验请查看[对应提交的工作流](https://github.com/FF926/AgentHub/actions/workflows/desktop.yml)。

| 检查 | 已验证的范围 |
| --- | --- |
| Rust 核心与面板 | 52 项单元测试、1 项并发测试、7 项 Windows 界面逻辑测试通过。原生 IPC 由 CI 单独运行 |
| Codex CLI 0.172.0-alpha.2 | 两会话问答、拦截错投和重复提交、正在执行时补充、排队取消、完成后仅发送一次、重启后续聊，最终从客户端读回 3 轮和 2 轮 |
| Claude Code 2.1.347 | 中文问题和回复、拒绝重复提交、同会话追问、应用重启后重新连接，模拟计数为 28、42、56 |
| Antigravity 与 ZCode | 两个模拟 ACP 进程并发，拒绝权限、选项和文本答复、追问、费用展示、拦截会话错投 |
| 用量 | 模拟短周期与周余额。Codex 为 89% 和 78%，Claude 为 63% 和 92%，Antigravity 为 83% 和 79%，ZCode 无数据时保持未知 |
| 代码质量 | Rust 格式检查和 Linux、Windows x64 GNU 目标 Clippy 通过 |

Codex 和 Claude Code 使用真实 CLI 配合本机模拟模型。没有连接用户的模型、计费系统或原有聊天窗口。模拟 ACP 的结果不能证明特定版本的真实客户端兼容。上述百分比也不代表任何实际账号。复现方法见[验收说明](ci.md)。

# 0.1.0 Alpha 本地测试记录

以下记录来自 Linux x86_64 构建环境。它们与 GitHub Actions 和真实桌面验收分开记录。

| 检查 | 本地结果 |
| --- | --- |
| Rust 核心、并发和 Windows 面板状态 | 30 项单元测试、1 项并发测试和 3 项界面逻辑测试通过，0 项失败 |
| 跨进程钩子 | 当前环境禁止创建 Unix 域套接字。此项本地跳过，工作流在各系统显式执行 |
| Codex CLI 0.172.0-alpha.2 | 同一项目并行两个会话，分别作答，拒绝错投及重复回复，检查 Token 计数，独立客户端读回两轮与一轮会话 |
| Claude Code 2.1.347 | 单选、自填中文、允许一次临时写入、拒绝临时写入均通过，四次均收到 Stop |
| Windows | 已完成 GNU x64 发布模式交叉编译。未在 Windows 上启动 GUI，尚未验证 MSVC 安装环境 |
| macOS | arm64、x86_64 两种 Rust 静态库已编译。Swift 源码完成语法检查，Linux 下调用过 Swift 与 Rust 之间的接口。AppKit 编译、应用签名与启动仍需 Mac |
| 仓库检查 | Rust 格式、Linux 与 Windows 目标 Clippy、工作流 actionlint 已通过 |

两组 CLI 测试使用真实客户端、临时主目录、本地模拟模型和标准输入输出驱动。没有请求真实云端模型。不会据此判定端到端原生通知、模型服务、账号套餐或第三方客户端所有版本都已兼容。

## 复现命令

在安装对应 CLI 的 Linux 环境中，先阅读测试脚本的要求，再运行下列命令。最后一行要求支持本机进程间通信。

```sh
cargo test --locked
cargo build --release --locked
target/release/agenthub --smoke-test
python3 scripts/verify-codex.py --hub target/release/agenthub
python3 scripts/verify-claude.py --hub target/release/agenthub --claude "$(command -v claude)"
cargo test --locked --test native_ipc -- --ignored
```

## 目标设备验收

1. 进入和退出演示，验证双屏、缩放、托盘或菜单栏、宠物开关、系统通知与中文输入法。
2. 在两个同名项目中发起提问，确认排序变化时草稿保留给原请求。审批只作用于展示的那一次调用。
3. 确认只读任务无回复入口，关闭观察后不再推送新日志。禁用钩子或退出应用时请求应回到客户端。
4. 分别记录空闲 10 分钟、观察日志、显示宠物、双会话工作时的 CPU、常驻内存与唤醒次数。将宿主和各 CLI 子进程分开统计。
