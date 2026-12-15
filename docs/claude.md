# 在 AgentHub 里处理 Claude Code 请求

该功能需要正在运行的 AgentHub 和支持命令钩子 `args` 参数的 Claude Code。每次调用通过独立的本机连接返回相应结果。客户端从未发送过来的请求无法补发，已有聊天记录也无法提供审批或答题权限。

## 先在单个会话试用

1. 启动 AgentHub，退出演示模式。把 [配置样例](../examples/claude-hooks.json) 复制到自己控制的目录。不要直接覆盖现有 Claude 配置。
2. 把样例中五处 `command` 的值全部替换成实际安装的绝对路径。Windows 示例为 `C:/Tools/AgentHub/AgentHub.exe`，macOS 示例为 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli`。保留 `"args": ["hook", "claude"]`。这里直接执行文件，路径含空格时也无需在 JSON 字符串内部再添加引号。
3. 在项目目录运行下方命令，替换为修改后的配置路径。只在本次启动时加载此文件。可以通过 Claude Code 的 `/hooks` 页面检查注册状态。已有同类钩子可能同时处理同一个事件，应先排查冲突。
4. 在可信项目中要求 Claude 调用 AskUserQuestion 提一个只有两个选项的单选题。若客户端实际调用了该工具，悬浮窗会显示题目。选中选项或填写一句回答，在原客户端核对结果。单独的自然语言问句不会触发该工具。
5. 关闭这个 Claude Code 会话，改用普通方式启动即可撤销本次配置。如果希望长期使用，只将需要的条目合并到个人设置的 `hooks` 对应数组中。撤销时也只删除指向 AgentHub 的条目。

Windows PowerShell 示例

```powershell
claude --settings "C:/Tools/AgentHub/claude-hooks.json"
```

macOS 示例

```sh
claude --settings "$HOME/claude-hooks.json"
```

## 支持范围

| 来源 | 可以做什么 | 何时交还原客户端 |
|---|---|---|
| PreToolUse，工具 AskUserQuestion | 对一题、2 至 4 个不同选项的单选请求作答，允许自填。回传原题与答案映射 | 多题、多选、图文预览、不唯一的选项或已含答案的请求 |
| PermissionRequest | 在详情页核对工作目录、会话、工具与完整 JSON 入参，对 Read、Edit、Write、Bash、PowerShell 允许一次或拒绝 | 用户没有明确决定，工具不在范围内，参数缺失，可能有敏感信息或完整详情超过 4096 个 UTF-16 单元 |
| Notification | 提醒用户处理空闲输入或补充信息 | 回原客户端处理。该通知没有可回写的答题通道 |
| Stop / StopFailure | 提醒本轮结束或因错误停止 | 回原客户端查看输出或发起下一轮。本轮停止不等同于任务验收通过 |

只想看通知时，移除样例里的 `PreToolUse` 和 `PermissionRequest`。如果还想收到只读的权限提示，可以把 `Notification` 的匹配表达式调整为 `"^(idle_prompt|elicitation_dialog|permission_prompt)$"`。不建议在启用交互审批时重复添加同类提示。

## 权限、超时和隐私

AgentHub 等待明确操作最多 75 秒，样例为有交互的命令预留 95 秒。请勿将其改为异步钩子。未匹配的请求、超时和失效不会自动批准。钩子返回空对象时由 Claude Code 的权限策略和当前模式继续处理。非交互模式可能直接拒绝。客户端中已生效的规则决定哪些操作实际产生请求，AgentHub 不修改这些规则。

用户也可能先在原端处理请求。原进程如果先行关闭，旧卡片可能暂时仍显示，最长持续到等待超时。已生成回复只表示 AgentHub 准备了当前钩子的结果。最终决定、执行是否成功以及是否产生下一轮，以原客户端为准。同名项目用目录和会话标识核对。

钩子输入由 Claude Code 经标准输入交付。普通通知卡只展示类别和会话定位信息，不回显消息正文。交互卡可能显示文件路径、代码、提问与命令全文。简单的敏感字段过滤无法识别所有秘密。对高保密项目请仅启用普通通知，或不加载本配置。AgentHub 不在本机直接执行请求里的命令。

参考 [Claude Code 钩子协议](https://code.claude.com/docs/en/hooks)、[用户交互与自定义答复](https://code.claude.com/docs/en/agent-sdk/user-input) 和 [CLI 参数](https://code.claude.com/docs/en/cli-reference)。

## 可复现验证

在 Linux x64 上用真实 Claude Code CLI 2.1.347、临时主目录、仅监听本机回环地址的合成模型端点和 AgentHub 调试二进制做了四次验证。预设答案和中文自定义回答分别进入 Claude 的下一次工具结果。允许写入时只在临时目录创建测试文件，拒绝时没有创建该文件。四轮均收到了 Stop。该测试中的按钮操作由脚本通过 `--hook-stdio` 提交，没有覆盖桌面窗口、实际系统进程间通信或在线模型。

在仓库根目录运行，`--claude` 指定原生可执行文件的路径。

```sh
cargo build --locked --bin agenthub
python3 scripts/verify-claude.py --hub target/debug/agenthub --claude /absolute/path/to/claude
```

普通的 `claude -p` 无人值守运行不一定提供 AskUserQuestion。测试在问答两轮显式设置 `--permission-prompt-tool stdio`，工具由 PreToolUse 钩子答复。
