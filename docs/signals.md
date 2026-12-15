# 接收 ZCode 和 Antigravity 的停止通知

**Antigravity 接入前请先检查现有扩展。** 仅在允许用户配置 Stop 且没有其他处理器要求继续执行的环境中启用。收到 Stop 时，命令行会输出 `{"decision":"stop"}`，保持默认停止语义。这可能与其他扩展的 `continue` 意图冲突。受管工作区未明确支持用户钩子时，保持关闭。此功能不会代替或修改组织管理的规则。

支持在悬浮窗中收到一张只读通知，显示来源、项目、会话短号与停止原因。处理权限、选择答案、查看执行结果和继续对话仍须回到对应客户端。此入口不读取历史记录、账号凭据、Token 或额度。

启动 AgentHub 并退出演示模式。只给希望接入的客户端配置 **Stop**。它们会为每次回调启动一次 AgentHub 命令行入口，无需打开“本机观察”。如果应用尚未运行，通知不会排队补发。每张卡对应一次停止事件，同一会话在多个回合、多个停止检查点或重复注册时可能有多张卡。

## ZCode CLI

在 [配置示例](../examples/zcode-stop.json) 中修改可执行文件的位置。Windows 默认示例为 `C:/Tools/AgentHub/AgentHub.exe`，macOS 可填写 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli`。这里使用直接进程参数，保留 `args` 数组即可。

把示例中的一项加入 `~/.zcode/cli/config.json` 的 `hooks.events.Stop` 数组，或先在可信项目的 `.zcode/config.json` 里试用。保留已有规则和超时设置，先检查项目配置是否需要审核。原来禁用全部钩子时，确认每个既有处理器都符合预期再开启 `hooks.enabled`。

ZCode 会在尝试结束时发出 Stop，后续钩子仍可能要求继续运行。通知所标记的是这次停止检查，不能据此判断构建、测试或提交成功。

## Antigravity CLI

将 [配置示例](../examples/antigravity-stop.json) 中的 `agenthub-stop` 对象合并到可信项目的 `.agents/hooks.json`，或个人级 `~/.gemini/config/hooks.json`。建议先按项目试用，全局路径也可能被 App 和 IDE 加载。独立 IDE、App 和 CLI 的通知均标为 Antigravity，仅凭 Stop 无法可靠区分窗口来源。

`command` 是一整条 shell 命令。Windows 可用示例中的无空格绝对路径。macOS 使用 `/Applications/AgentHub.app/Contents/MacOS/agenthub-cli hook antigravity`。路径含空格时按客户端的实际 shell 规则引用。配置后在新会话运行 `/hooks` 检查加载情况。

| 收到的证据 | 通知中的含义 |
|---|---|
| 正常停止原因，且 `fullyIdle` 为真 | 本轮已停止，后台工作已结束 |
| 正常停止原因，且 `fullyIdle` 为假 | 主循环停止，仍有后台工作 |
| 错误、超出 Token 预算或调用次数上限 | 标记为异常，错误正文留在原客户端 |
| 用户取消、其他钩子请求停止 | 标记为待确认，不假定完成 |
| 缺少必要字段、未知停止原因或其他事件 | 不生成通知 |

## 验证与撤销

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

## 数据边界

AgentHub 只解析官方的 Stop 事件，拒绝权限请求、工具调用、问答和未知来源。ZCode 取 `session_id`、工作目录和事件名。Antigravity 取 `conversationId`、工作目录、事件名、停止原因和空闲标记。消息、工具参数、异常正文和日志路径不会出现在卡片中。适配器不会请求继续执行、注入内容、批准工具或更改策略。客户端可能向进程输入较大的完整事件，超出 256 KiB 的输入被忽略。

字段依据为 [ZCode Hooks](https://zcode.z.ai/en/docs/hooks) 和 [Google Antigravity Hooks](https://antigravity.google/docs/hooks/#stop)。这些示例按公开协议提供，实际回调仍需在目标版本中检查。
