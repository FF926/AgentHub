# AgentHub 0.11.0 Alpha 构建、下载与校验

仓库的 [AgentHub desktop 工作流](../.github/workflows/desktop.yml) 在拉取请求、推送到 `main`、推送 `v*` 标签及手动运行时执行。首次上传到私有仓库的 `main` 可直接生成测试包。仅推送版本标签会尝试创建 GitHub Release。手动运行不会发布版本。

## 从 GitHub 下载

在仓库选择 **Actions → AgentHub desktop**，打开目标提交的运行记录。不同版本的 ZIP 文件名相同，请核对分支与提交号。四个系统任务各自运行 `cargo test --locked` 和本机通信测试。确认 **Verify distribution** 通过后，在 **Artifacts** 下载目标 ZIP 和 `SHA256SUMS`。日常构建的包与校验清单保留 14 天，仓库上限更短时以仓库设置为准。

| 运行环境 | 可下载文件 | 自动检查 |
|---|---|---|
| Windows Server 2025 x64 | `AgentHub-Windows-x64.zip` | 构建、核心自检、窗口自检、演示界面 BMP、PE 架构与 ZIP 完整性 |
| macOS 15 Apple Silicon | `AgentHub-macOS-arm64.zip` | 原生构建、程序与助手架构、签名结构、启动自检和压缩包内的可执行权限 |
| macOS 15 Intel | `AgentHub-macOS-x86_64.zip` | 与 Apple Silicon 相同，在 Intel 机器上执行 |
| Ubuntu 24.04 x64 | 无桌面包 | Rust 测试、模拟额度和并发 ACP 会话测试、汇总校验 |

Windows 的界面自检另存演示截图。会话列表为 `agenthub-windows.bmp`，详情、用量、收起的悬浮条、问卷、审批、水獭、通知设置、圆角白底合成、ZCode 示例和 4 张灵动岛状态截图打包为 `agenthub-views`。截图保留 7 天，不放入桌面应用包。截图中的额度与消息均为演示数据。视觉效果、中文输入法、跨屏吸附、真实账户连接和持续功耗仍须在目标设备上验证。Windows 包没有发布者签名。Mac 的本地签名检查不代表已完成 Apple 公证。

构建结束后，可在运行记录的 **Summary** 查看任务结果与 SHA-256。希望收到构建完成提醒时，先关注仓库，再到 [GitHub 通知设置](https://github.com/settings/notifications) 的 **System → Actions** 中选择 **On GitHub** 或 **Email**，并关闭 **Only notify for failed workflows**。工作流本身不发送邮件，不接入第三方消息服务。

## 核对完整性

把 ZIP 与同一次构建的 `SHA256SUMS` 放到同一目录。Windows 用 PowerShell 核对校验值。

```powershell
$name = 'AgentHub-Windows-x64.zip'
$hash = (Get-FileHash -LiteralPath $name -Algorithm SHA256).Hash.ToLowerInvariant()
if ((Get-Content -LiteralPath .\SHA256SUMS) -cnotcontains "$hash  $name") {
    throw '校验未通过，请重新下载与该提交对应的文件'
}
Write-Host '校验通过'
```

Mac 上按当前终端架构选择一行校验值。使用 Rosetta 的 Apple Silicon 用户可以手动指定 `name=AgentHub-macOS-arm64.zip`。

```bash
name="AgentHub-macOS-$(uname -m).zip"
grep -F "  $name" SHA256SUMS | shasum -a 256 -c -
```

## 在本机复现

在仓库根目录使用稳定版 Rust 和已提交的 `Cargo.lock`。Windows 需要 PowerShell 7 及带 C++ 桌面工具和 Windows SDK 的 x64 MSVC 工具链。

```powershell
cargo test --locked
cargo test --locked --test native_ipc -- --ignored
pwsh -NoProfile -File scripts/build-windows.ps1
```

脚本在临时目录分别运行 `--smoke-test` 与 `--ui-smoke`，默认每项限时 30 秒。任意一项失败则本次不生成新包。成功时输出 `dist/AgentHub-Windows-x64.zip`、同名的 `.sha256` 文件和界面截图。ZIP 内含 `AgentHub.exe` 和第三方许可。

Mac 需要 Xcode 命令行工具、Swift 和原生架构 Rust。

```bash
cargo test --locked
cargo test --locked --test native_ipc -- --ignored
bash scripts/build-macos.sh
dist/AgentHub.app/Contents/MacOS/AgentHub --smoke-test
```

## 0.11.0 Alpha 手工验收

按照[本版计划](plan-0.11.0.md)，在同一设备用相同账号和会话与旧版对照。

1. 连续移过四个额度图标，停在输入框和工具栏之间，再从悬浮条跨过间隔移到对话内。不同缩放和不同屏幕各重复 20 次，观察是否出现空白帧或重新收起，检查光标、草稿和滚动位置。
2. 在隔离环境执行一次 Codex 上下文压缩。确认最新回答与聊天记录均不出现内部摘要。用含 Active task 标题的正常回答做反例，检查标题仍在。
3. 切换经典与灵动岛两种样式。在问答、批准、并行工作和单项结束时，核对与水獭状态、点击目标一致。审批打开后不应自动提交。依次测试隐藏数字、关闭声音、低功耗和减少动态效果。

4. 将窗口移近屏幕底部，再分别停靠顶边和侧边，打开长对话、保留一段未发送文字。以密集文字为桌面背景，录屏逐帧检查收回途中再次进入时，保留区域没有空白或透明闪帧。
5. 分别选择跳动和呼吸。关闭对话框和横幅后，触发真实提问、审批和完成，验证只有气泡和所选声音。关闭声音、重新启动，核对选项。单次通知停止后持续运行的桌宠应继续工作，不再播放声音。
6. 核对第 12 帧切回第 1 帧，检查空闲、减少动态和低功耗。用演示读数核对 0%、10%、11%、25%、26%，关闭数字后核对预警标记。

### 兼容性复核

- 桌面插件在等待问卷时临时断开。旧卡消失，恢复后核对原请求。新卡作答一次，宿主只收到一次。权限撤回后没有自动答复。
- 后台检查时连续刷新同一来源。确认仅执行一次手动查询。先打开只有数量的模型，再打开只有 MCP 次数的套餐，核对页面上没有虚构的百分比。
- 保持界面静止跨过读数有效期，不做手动刷新。确认过期数字消失。切换问卷时确认草稿只在原请求可见。

1. 先开启演示，展开问卷，检查选项说明、键盘、收起后草稿、切换待办以及拒绝重复提交。Windows 的 agenthub-views 产物含问卷、审批、外观等截图。确认两个样例 JSON 均能导入，演示退出后恢复原设置。
2. 退出演示，打开本机观察，按[ZCode](zcode-interactions.md)、[Codex](codex-external.md)和[反重力](antigravity-review.md)分别触发原会话请求。原窗口先答、关闭进程、关闭观察或取消请求后，旧卡片不应向新请求提交任何内容。
3. 使用隔离测试项目验证权限，核对「允许一次」与拒绝均不产生长期权限。对未经支持的内置表单，回原客户端作答。


1. 在同一项目打开两个主对话，其中一个启动子智能体，启用插件与本机观察。结束后继续原对话。预期只有两个主对话，标题相同也不得串线。
2. 翻页加载历史后连续两次发送相同的问题。预期保留两次主动发送，日志与实时回执不重复。
3. 在 ZCode 打开个人套餐页，手动刷新 AgentHub，核对用量来源、5 小时和周额度。切换账号时不得拼接两次读数。对照 agy 的同一模型组与时段，测试用尽、未提供和重置三种情况。
4. 在原客户端打开一条会话，记下完整编号。从悬浮窗回复，核对消息出现在原会话且没有新增对话。断开连接，再发送时不得静默创建新会话。独立 IDE 保持只读。

打包自检无法证明真实账号接入成功。请用可信测试目录在目标设备上逐项核对。以下为验收步骤，实际执行结果以对应提交的记录为准。

| 项目 | 操作和预期 |
| --- | --- |
| 发现已有会话 | 退出演示并开启本机观察，选择「全部」。核对不同来源的近期会话。重启确认开关保留，关闭后确认停止观察 |
| 原会话发送 | 在同一项目打开两条 Codex 会话，选择其中仍在运行的一条。核对最近消息，输入草稿，确认完成连接后未自动发出。点「发到原会话」，分别核对入队回执、原客户端后续执行和另一条会话未收到消息 |
| 分段日志与目标变化 | 在 Codex 编辑重发后，检查同一线程的分段日志能正确识别。核对期间进入新回合时，不应向已经变化的目标自动发送。连接失败时可手动重新核对，「同项目新会话」应在确认后创建独立对话 |
| 本机续聊和排队 | 选已释放的 Codex 或 Claude Code 会话，追问后核实仍为同一线程。对提供本机排队的任务，先排队再取消，确认没有发送。另测正常结束后发送、中断和超时取消 |
| 托管会话 | 新建 Codex，运行中追加指令。新建 Claude Code 检查受限对话。ZCode 与 Antigravity 需按[接入指南](signals.md)另装对应 ACP 客户端，分别验证新建、首轮回复和追问 |
| 会话回看 | 打开多轮聊天，向上翻阅并加载更早的记录。切换会话、折叠和重新打开，核对消息归属、滚动位置及未发出的草稿 |
| Antigravity | 已结束的 CLI 会话连接后续聊。连接 App 的 Sidecar 并确认原会话只收到一条消息。IDE 只回看，复制或另起对话。引用草稿须预览、手动确认，不能自动发送 |
| ZCode 原任务 | 安装并授权桌面扩展，打开两条同项目任务。确认目标收到完整消息，另一条不变。撤销授权后不得再发送 |
| Markdown | 核对外层项目、会话标题和用户消息。切换排版及原文，复制和另存最近回复，检查中文、表格和代码块 |
| 悬浮条和详情 | 在 Windows 常用缩放比例下检查消息气泡、用量图标和输入框。切换页面再返回，核对草稿仍属于原会话。检查中文输入法选词、回车换行和快捷键发送 |
| 套餐与费用 | 先单独刷新一项，再点「刷新全部」，对照客户端的剩余比例、周期及重置时间。仅有周读数时悬浮条应标注「周」。Antigravity 按同一模型组核对。无百分比时检查数量，ZCode 另查 MCP 次数。缺少读数时不用 Token 推算比例或费用 |

在 Unix 环境可运行与 Linux 工作流对应的离线模拟测试。

```bash
cargo build --locked
python3 scripts/verify-observed.py --hub target/debug/agenthub
python3 scripts/verify-log-history.py --hub target/debug/agenthub
python3 scripts/verify-extra-history.py --hub target/debug/agenthub
python3 scripts/verify-agy-resume.py --hub target/debug/agenthub
python3 scripts/verify-usage.py --hub target/debug/agenthub
python3 scripts/verify-acp.py --hub target/debug/agenthub
```

在装有相应原生命令行程序的 Linux 环境中，可另选以下测试。脚本使用临时主目录和本机模拟模型。它们不验证实际云端登录、计费或桌面窗口交互。

```bash
python3 scripts/verify-codex.py --hub target/debug/agenthub --codex /path/to/codex
python3 scripts/verify-claude-cli.py --hub target/debug/agenthub --claude /path/to/claude
```

## 版本发布与权限

普通构建只授予读取仓库内容的权限。工作流固定 GitHub 官方操作的完整提交号，检出后不保留 Git 凭证。建议对 `v*` 标签配置保护规则，只允许维护者创建。发布任务不检出源码，不运行压缩包内的程序。它在三份 ZIP 均通过校验后，复核校验值和标签对应提交，再用当前仓库的临时令牌创建 Release。令牌只传给最后的 GitHub CLI 命令步骤。无需配置个人令牌或第三方发布服务。

示例标签 `v0.11.0-alpha.1` 生成预发布，`v0.11.0` 生成正式发布。已有 Release 不会被自动覆盖。仓库仍为私有时，发行页面与附件的访问权限随仓库权限生效。

若 **Actions** 中没有运行记录，先确认默认分支包含工作流、仓库允许 GitHub Actions、账号有可用构建额度。若仅发布任务失败，先检查版本标签、仓库工作流写权限和既有 Release。即使发布失败，也可从通过校验的运行记录下载尚在保留期内的包。

官方参考包括 [GitHub 托管运行器](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)、[工作流权限](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#permissions)、[Actions 通知](https://docs.github.com/en/subscriptions-and-notifications/how-tos/managing-github-actions-notifications) 和 [GitHub CLI 发布选项](https://cli.github.com/manual/gh_release_create)。
