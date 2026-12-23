# 免插件接入更多智能体

AgentHub 用客户端内置的命令钩子接收本机状态。选择你使用的客户端即可，无需给其他客户端添加配置。脚本默认仅预览，显式加 `--apply` 才会写入。

## 支持范围

这些来源可在会话列表中显示最近提交的任务和停止事件。表中的“待处理提醒”只提示你切回原窗口处理，不会提交授权、替你回答或修改工具权限。所有来源都不通过这条通道读取聊天正文、查询额度或续聊。各客户端对自动化的信任策略仍然生效。

| 客户端与协议 | 脚本参数 | 配置位置 | 待处理提醒 |
| --- | --- | --- | --- |
| [TRAE 国际版](https://github.com/wxtsky/CodeIsland/blob/main/README.md#where-each-integration-is-installed) | `trae` | `~/.trae/hooks.json` | 权限、提问、文档审阅和浏览器交互 |
| [TRAE 国内版](https://docs.trae.cn/ide_hook-configuration-reference) | `traecn` | `~/.trae-cn/hooks.json` | 同上 |
| [TRAE CLI 2.x](https://docs.trae.cn/cli_hooks) | `traecli` | `~/.trae/cli/hooks.json` | 权限 |
| [Kiro CLI 3.4+](https://kiro.dev/docs/cli/v3/hooks-migration/) | `kiro` | `~/.kiro/hooks/agenthub.json` | [权限](https://kiro.dev/docs/hooks/types/) |
| [QoderWork](https://docs.qoder.com/qoderwork/hooks) | `qoderwork` | `~/.qoderwork/settings.json` | 权限 |
| [QwenWork](https://docs.qwenwork.ai/desktop/hooks) | `qwenwork` | `~/.qwenwork/settings.json` | 权限 |
| [Devin CLI](https://cognitionai-enterprise.mintlify.app/cli/extensibility/hooks/overview) | `devin` | macOS 用 `~/.config/devin/config.json`，Windows 用 `%APPDATA%\devin\config.json` | 无 |
| [iFlow CLI](https://docs.iflow.cn/en/cli/examples/hooks/) | `iflow` | `~/.iflow/settings.json` | 无 |

TRAE CLI、Kiro CLI、Devin CLI 的 Stop 通知可以作为[原会话回复](clients.md)的入口。需开启本机观察，并在电脑上登录支持会话列表和恢复能力的对应 CLI。只有点击发送才会建立独立连接，核对同一会话和目录。运行中、待审批和提问事件不会用来发送消息。

## 设置

1. 完整解压并将 AgentHub 放在固定的本机路径，检查程序来源。打开 AgentHub，退出演示。关闭准备接入的客户端，避免它同时写入配置。
2. 取得仓库内的 [setup-agent-hooks.py](../scripts/setup-agent-hooks.py)，在脚本所在目录运行。安装时使用 Python 3.9+ 标准库，运行时客户端直接调用 AgentHub，无需 Python 进程常驻。下例只选中 TRAE CLI 和 Kiro CLI，按需替换客户端参数和程序路径。
3. 先看预览，核对目标文件和调用的程序路径，再执行带 `--apply` 的命令。已有配置保留其他字段并在旁边生成 `.agenthub-时间戳.bak` 原件备份，备份可能包含私人设置，请勿外发。脚本只处理标准 JSON，遇到注释、重复字段、链接、冲突命令等情况会停止修改该文件。多个客户端各自处理，后一个失败不会撤销前一个的改动。
4. 重启对应客户端，按客户端要求查看并信任钩子。TRAE 编辑器还需在设置中启用全局 Hook。开启新任务，检查是否出现运行中卡片，并在原窗口核对完成结果。

### macOS

```sh
python3 setup-agent-hooks.py --hub /Applications/AgentHub.app traecli kiro
python3 setup-agent-hooks.py --hub /Applications/AgentHub.app --apply traecli kiro
```

### Windows

```powershell
py -3 setup-agent-hooks.py --hub "C:\Apps\AgentHub\AgentHub.exe" traecli kiro
py -3 setup-agent-hooks.py --hub "C:\Apps\AgentHub\AgentHub.exe" --apply traecli kiro
```

## 移除和排查

- 移除时，在相同命令中添加 `--remove`。只移除与原路径及注册字段完全相同的项。预览无误后同时加 `--apply` 执行。自定义修改过的钩子需在客户端中单独核对。迁移程序前请先移除旧路径对应的注册。
- `UserPromptSubmit` 表示宿主开始处理用户请求，`Stop` 表示主任务到达停止检查点。其他钩子仍可能要求继续执行。中途取消、客户端退出或钩子未运行时，卡片可能停留在上次收到的状态。不会通过扫描旧消息补发。若没有消息，请检查客户端是否支持表中版本和事件，Devin 还需要提供 `cwd` 或 `DEVIN_PROJECT_DIR`。
- 等待提醒只识别明确的 `PermissionRequest` 或已知类型的 `Notification`。客户端只收到空响应，审批由原窗口负责。AgentHub 的本机进程间通信只转发会话编号、目录、事件名及需要的通知类型，不传提示词、工具参数或模型回复。
- `python3 setup-agent-hooks.py --self-test` 使用独立临时目录验证配置合并、重复运行、备份和移除，不访问真实客户端配置。Windows 可改用 `py -3`。
