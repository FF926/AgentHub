# 灵动岛与桌宠的任务状态

审阅日期 2026-12-16 · [项目参考目录](references.md) · [AgentHub 皮肤格式](skins.md)

跨项目可以复用的是交互原则。各项目对等待、完成和图集的定义有差异。下文按固定提交核对源码，设计建议与实机测试结果分开记录。

## 从任务事件判断状态

| 参考实现 | 源码行为 | 对 AgentHub 的启发 |
|---|---|---|
| CodeIsland · Windows | [SessionStateMachine.cs](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/windows/CodeIsland.Core/SessionStateMachine.cs#L69-L83) 将工具结束仍归为运行中，会话结束才完成。[PanelAttentionPolicy.cs](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/windows/CodeIsland.Windows/PanelAttentionPolicy.cs#L5-L9) 仅要求权限请求或提问展开 | 工具调用完成、刷新和压缩摘要都不触发任务结束提醒。审批和待答应有不同标记 |
| Codex · 终端 | [chatwidget/pets.rs](https://github.com/openai/codex/blob/18c5281848150045f76598278dd3f6b07fda64a7/codex-rs/tui/src/chatwidget/pets.rs#L95-L107) 将工作、阻塞、完成、出错分别映射到 Running、Waiting、Review、Failed | 完成代表本轮有结果可看。失败、取消和断线不能显示成功的勾号 |
| Clawd on Desk | [state-priority.js](https://github.com/rullerzhou-afk/clawd-on-desk/blob/df57ec30378aa92dbd275756694615cf5c103400/src/state-priority.js#L9-L29) 给各状态排序，另列只播放一次的动作。[state-visual-resolver.js](https://github.com/rullerzhou-afk/clawd-on-desk/blob/df57ec30378aa92dbd275756694615cf5c103400/src/state-visual-resolver.js#L142-L187) 按并发数选动作档位，在候选不变时复用同一动作 | 水獭可用动作强弱表现并发。重复的进度事件不重启动画，待办标记在动作结束后仍保留 |
| AgentPet · Windows | [state.ts](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/state.ts#L146-L154) 在多会话中优先显示工作。[pet.ts](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/pet.ts#L12-L31) 按状态切换帧率，单项完成挥手，全部结束另有庆祝动作 | AgentHub 更重视及时答复。建议优先显示队首待办，同时保留运行数量，避免某个任务完成让其他任务看起来都已结束 |
| Vibe Halo | [approval-store.js](https://github.com/DaliBerr/Vibe-Halo/blob/6d825f316345342063e7c5f3fc3c6b4ebf64f839/src/approval-store.js#L105-L121) 按客户端、会话与请求身份归并等待者。[decision-service.js](https://github.com/DaliBerr/Vibe-Halo/blob/6d825f316345342063e7c5f3fc3c6b4ebf64f839/src/decision-service.js#L39-L55) 提交前再核对当前请求及截止时间 | 灵动岛和水獭都打开同一条有效待办。点击提示不授予权限，过期卡片不可把操作转发给下一项 |

**建议的并发规则**　以现有待办队列为准，按队首类型显示「待审批」或「待回复」。无待办且有活动任务时显示「运行中」。新完成事件提供短暂反馈，结束后根据最新快照恢复。未读标记独立保留，启动时载入旧记录不播放庆祝动作。

## 减少鼠标移入时的闪动

[Apple 的实时活动文档](https://developer.apple.com/documentation/activitykit/displaying-live-data-with-live-activities)介绍了紧凑、最小和展开布局。这里借鉴信息层级，Windows 和 macOS 仍由本应用绘制桌面窗口。

1. **先判断是否确实要展开。** CodeIsland 的 [NotchPanelView.swift](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/NotchPanelView.swift#L25-L90) 将悬停分为收起、预响应、展开。快速移出取消展开。延迟触发时再检查 [IslandSurface.swift](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/IslandSurface.swift#L1-L35) 的当前页面，防止会话列表覆盖刚到的审批或问卷。
2. **从当前画面平滑换向。** Agent HUD 的 [NotchSurface.tsx](https://github.com/jazzenchen/agent-hud-open/blob/ab11304e51473d71435debcfca8bdf313323b6d2/src/packages/hud/src/scene/NotchSurface.tsx#L82-L131) 以同一进度更新位置、宽高、肩部和圆角，切换目标时停止上一次动画。减少动态效果时直接采用目标几何。CodeIsland 在 [NotchAnimation.swift](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/NotchAnimation.swift#L3-L17) 给展开保留微弹，收起采用无过冲的阻尼。
3. **控制重绘范围。** AgentPet 的 [播放循环](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/pet.ts#L273-L281) 在隐藏时跳过绘制，[点击区域](https://github.com/ntd4996/agentpet/blob/e0611c72c3a34ea1f2e2201632a4c1dc2ab9fc31/windows/src/pet.ts#L323-L345) 按动作和尺寸缓存。建议桌面端用固定的命中范围覆盖悬浮条到面板的过渡区。仅高亮按钮时不重建原生输入控件，静止时停止动画计时器。

## 开发桌宠时可以共用什么

本次检查的项目没有共同采用一种可直接互换的桌宠包。文件名相同也可能代表不同的版本、动作表和校验要求。

| 格式 | 载荷与限制 |
|---|---|
| AgentHub | [皮肤 v1](skins.md) 通过一份 JSON 定义四种颜色和 7×5 徽章。两端使用[同一 Rust 绘制入口](../src/pet.rs)。皮肤只改变外观，不能修改任务状态或执行命令 |
| OpenAI 发布的 [Codex 桌宠格式说明](https://github.com/openai/skills/blob/49f948faa9258a0c61caceaf225e179651397431/skills/.curated/hatch-pet/references/codex-pet-contract.md#L3-L35) | 该版本用 `pet.json` 和透明图集，示例为 `spritesheet.webp`。8 列 × 9 行，单帧 192 × 208 像素，未用格子透明 |
| [Clawd 的 Codex 图集适配器](https://github.com/rullerzhou-afk/clawd-on-desk/blob/df57ec30378aa92dbd275756694615cf5c103400/src/codex-pet-adapter.js#L17-L55) | 按 [spriteVersionNumber](https://github.com/rullerzhou-afk/clawd-on-desk/blob/df57ec30378aa92dbd275756694615cf5c103400/src/codex-pet-adapter.js#L87-L102) 区分 8×9 和 8×11 两种布局。这是该适配器的兼容范围，不能据此假设所有程序支持两种图集 |
| [VPet Agent Pet 本地包](https://github.com/WindyWin/vpet-agent-pet/blob/b2b200dd1f78676a2996e711cf5f79ce89965766/starter/docs/pets.md#L74-L89) | 独立的包、宠物、动画和资源清单，配合逐帧 PNG、预览图及授权说明。加载器核对版本、文件大小和 SHA-256 |

如果后续支持外部动作包，建议先验证包版本、图集尺寸、动作名称和资源授权，再把动作映射到内部任务状态。缺少某个动作时回退到内置静态图和文字。当前的配色皮肤导入器不能导入上述图集或 VPet 资源包。

## 可重复的验收场景

- 两个会话同时运行。第一个提出审批，第二个完成。审批保持可见，点击后仍对应第一个会话。
- 从悬浮条进入面板，再移到输入框。快速反向移动、切换显示器、启用减少动态效果，观察是否露出桌面底色或丢失光标。静态截图只能检验轮廓。
- 等待答复时收到相同请求的完整表单。原地更新为可答卡片，重复刷新不再响铃。过期后下一张卡不能继承上次点击。
- 重启程序并载入昨天的已完成任务。保留历史，不产生新完成事件。开启静音和减少动态效果后，待办仍可辨认。

## 0.11.0 · CodeIsland 动效与列表

以下对照使用同一份源码快照。AgentHub 独立绘制界面，并保留原生文本输入和可访问性。

- [Mac 弹簧](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/NotchAnimation.swift#L3-L18)与[时间参数](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/NotchAnimationMetrics.swift#L21-L32)分别设定展开、收回和弹出。采用 0.42/0.82、0.38/1.0、0.30/0.65 的响应时间与阻尼比。外壳始终不透明。
- [Windows 面板](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/windows/CodeIsland.Windows/MainWindow.xaml.cs#L320-L345)使用 240 毫秒展开、190 毫秒收回。AgentHub 使用相同时长，展开和收起均使用三次缓出裁剪，不淡出原生编辑器。
- [待办呼吸](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/NotchPanelView.swift#L984-L1002)只改变局部显示。按新事件启动，每秒一次，处理后停止。[会话滚动](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/NotchPanelView.swift#L4275-L4444)区分精确输入和滚轮，滚动期间减少文字和位置变化。
- [屏幕检测](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/ScreenDetector.swift#L185-L195)与[窗口定位](https://github.com/wxtsky/CodeIsland/blob/cf5b429ca715d9240ca5fea9839d375c991733fb/Sources/CodeIsland/PanelWindowController.swift#L673-L707)依据显示器物理顶边和摄像头两侧辅助区域宽度。AgentHub 将状态和额度放在两翼，中央留给摄像头，侧边停靠则使用可用工作区。

### 连续滚动与反向验证

- Windows 每格滚轮按各自起始时刻缓动 155 毫秒。连续输入叠加，反向直接清除未走完的距离。精细滚动仍跟随输入。测试两次滚动中第一步按期结束、第二步保持进度，并检查首尾和点击中断。
- Mac 鼠标滚轮在同方向输入时继承当前速度，反向时从实际可见位置出发。按显示器刷新率安排 60 至 120 Hz 的更新，触控板沿用 AppKit 的惯性。检查速度连续、位置单调、末端停止和反向响应。
- Mac 卡片从 96% 尺寸轻弹展开，顶部工具按钮悬停以 120 毫秒缓出。收起时保持悬浮条和原生编辑区域的不透明背景。
