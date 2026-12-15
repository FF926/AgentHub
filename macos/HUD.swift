import AppKit
import SwiftUI

private extension Color {
    init(rgb value: UInt32) {
        self.init(.sRGB, red: Double((value >> 16) & 255) / 255,
                  green: Double((value >> 8) & 255) / 255, blue: Double(value & 255) / 255, opacity: 1)
    }
    static let shell = Color(rgb: 0x080809)
    static let card = Color(rgb: 0x151517)
    static let dim = Color(rgb: 0xa9a9b3)
    static let sky = Color(rgb: 0xa5c7ff)
    static let honey = Color(rgb: 0xffb45b)
    static let running = Color(rgb: 0x5fe2ab)
    static let coral = Color(rgb: 0xff8b87)
}

private extension Session {
    var tint: Color {
        switch status {
        case "question", "approval": return .honey
        case "running": return .running
        case "error": return .coral
        default: return .dim
        }
    }
    var symbol: String {
        switch status {
        case "question": return "ellipsis.bubble"
        case "approval": return "checkmark.shield"
        case "running": return "waveform.path.ecg"
        case "error": return "exclamationmark.circle"
        case "done": return "checkmark.circle"
        default: return "link.badge.plus"
        }
    }
    var iconName: String {
        switch agent.lowercased() {
        case "claude code": return "claude"
        case "zcode": return "zcode"
        case "antigravity": return "antigravity"
        default: return "codex"
        }
    }
    var agentTint: Color { agent.lowercased().contains("claude") ? .orange : .sky }
}

private struct Chip: ButtonStyle {
    var fg: Color = .white
    var bg: Color = Color.white.opacity(0.10)
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 12, weight: .medium))
            .padding(.horizontal, 11).padding(.vertical, 7)
            .foregroundColor(fg)
            .background(bg, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            .opacity(configuration.isPressed ? 0.6 : 1)
            .contentShape(Rectangle())
    }
}

@MainActor
private struct Tool: View {
    let system: String
    let text: String
    var active = false
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            Image(systemName: system)
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(active ? .sky : .dim)
                .frame(width: 29, height: 29)
                .background(active ? Color.sky.opacity(0.16) : Color.clear, in: Circle())
                .contentShape(Circle())
        }
        .buttonStyle(.plain).help(text).accessibilityLabel(Text(text))
    }
}

@MainActor
private struct Quota: View {
    let item: Session
    let compact: Bool
    var body: some View {
        let tint: Color = item.quota < 20 ? .coral : item.quota < 40 ? .honey : .running
        HStack(spacing: 5) {
            ZStack {
                Circle().stroke(Color.white.opacity(0.16), lineWidth: 2)
                Circle().trim(from: 0, to: CGFloat(item.quota / 100))
                    .stroke(tint, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                Image(item.iconName).renderingMode(.original).resizable().scaledToFit().frame(width: 15, height: 15)
            }.frame(width: 27, height: 27)
            if !compact {
                Text("\(Int(item.quota))%").monospacedDigit().foregroundColor(tint)
                    .font(.system(size: 12, weight: .semibold))
            }
        }.help("\(item.agent) · 剩余额度 \(Int(item.quota))%")
    }
}

@MainActor
private struct Bar: View {
    @ObservedObject var hub: HubState
    let vertical: Bool
    private var badge: some View {
        let count = hub.snapshot.pending
        let color: Color = count > 0 ? .honey : .running
        return Button {
            hub.focusPending()
        } label: {
            HStack(spacing: 4) {
                Image(systemName: count > 0 ? "bell.badge" : "waveform.path.ecg")
                if !vertical || hub.expanded {
                    Text(count > 0 ? "待处理" : "运行中")
                }
                Text("\(count > 0 ? count : hub.snapshot.running)").monospacedDigit()
            }.font(.system(size: 11, weight: .medium))
                .foregroundColor(color)
                .padding(.horizontal, vertical ? 5 : 8).padding(.vertical, 5)
                .background(color.opacity(0.13), in: Capsule())
        }.buttonStyle(.plain)
    }
    private var logo: some View {
        HStack(spacing: 7) {
            Image(nsImage: hub.icon).resizable().interpolation(.none).scaledToFit()
                .frame(width: 27, height: 27)
            if !vertical {
                Text(hub.snapshot.demo ? "演示模式" : "AgentHub")
                    .font(.system(size: 14, weight: .semibold))
            }
        }.overlay(DragSurface(click: { hub.toggle() }, moved: { hub.moveHUD(false) }))
            .help("点击展开或收回，拖动靠近屏幕边缘即可吸附")
    }
    private var usage: some View {
        let values = Array(hub.snapshot.latestQuota.prefix(2))
        return Group {
            if values.isEmpty {
                Tool(system: "chart.bar.fill", text: "查看用量") { hub.open(.usage) }
            } else {
                ForEach(values) { item in
                    Button { hub.open(.usage) } label: {
                        Quota(item: item, compact: vertical && !hub.expanded)
                    }.buttonStyle(.plain)
                }
            }
        }
    }
    private var foldIcon: String {
        if vertical { return hub.expanded == (hub.placement == .left) ? "chevron.left" : "chevron.right" }
        return hub.expanded ? "chevron.up" : "chevron.down"
    }
    private var fold: some View {
        Tool(system: foldIcon, text: hub.expanded ? "收起悬浮窗" : "展开悬浮窗") {
            if hub.expanded { hub.collapse() } else { hub.open(hub.page) }
        }
    }
    var body: some View {
        Group {
            if vertical {
                VStack(spacing: 11) {
                    logo
                    badge
                    Divider().frame(width: 30)
                    usage
                    fold
                }
                .padding(.vertical, 14)
                .frame(width: hub.expanded ? 102 : 51)
                .background(Color.shell, in: RoundedRectangle(cornerRadius: 25))
            } else {
                HStack(spacing: 0) {
                    HStack(spacing: 9) { logo; badge }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if hub.placement == .top {
                        Color.clear.frame(width: hub.cameraGap)
                    } else { Divider().frame(height: 20) }
                    HStack(spacing: 9) { usage; fold }
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }
                .padding(.horizontal, 14)
                .frame(height: hub.placement == .top ? 45 : 49)
                .background(Color.shell)
                .clipShape(RoundedRectangle(cornerRadius: hub.placement == .top ? 0 : 24))
            }
        }
    }
}

@MainActor
private struct SessionHeader: View {
    let item: Session
    var body: some View {
        HStack(spacing: 8) {
            Label(item.title, systemImage: item.symbol)
                .font(.system(size: 11, weight: .medium)).foregroundColor(item.tint)
                .padding(.horizontal, 6).padding(.vertical, 4)
                .background(item.tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 6))
                .fixedSize()
            Text(item.project).font(.system(size: 15, weight: .semibold))
                .lineLimit(1).truncationMode(.middle)
            Text("#" + String(item.id.suffix(6))).font(.system(size: 11, design: .monospaced))
                .foregroundColor(.dim).fixedSize()
            Spacer(minLength: 3)
            Text(item.agent).foregroundColor(.dim).lineLimit(1)
            Text(item.lastUpdate).foregroundColor(.dim).font(.system(size: 11))
                .padding(4).background(Color.white.opacity(0.07), in: RoundedRectangle(cornerRadius: 5))
        }.font(.system(size: 12))
    }
}

@MainActor
private struct SessionCard: View {
    let item: Session
    let action: () -> Void
    @State private var hover = false
    private var actionLabel: String {
        if item.readonly { return "仅查看" }
        switch item.status {
        case "question": return "回答问题"
        case "approval": return "查看请求"
        case "done": return item.canReply ? "继续对话" : "查看结果"
        default: return "查看详情"
        }
    }
    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 12) {
                Image(item.iconName).renderingMode(.original).resizable().scaledToFit()
                    .frame(width: 30, height: 29)
                VStack(alignment: .leading, spacing: 6) {
                    SessionHeader(item: item)
                    Text(item.summary.isEmpty ? item.title : item.summary)
                        .font(.system(size: 14)).foregroundColor(Color.white.opacity(0.92))
                        .lineLimit(2).multilineTextAlignment(.leading)
                    HStack(spacing: 6) {
                        if item.total > 0 {
                            Text("计划 \(item.step)/\(item.total)")
                            ProgressView(value: Double(max(0, min(item.step, item.total))),
                                         total: Double(item.total))
                                .progressViewStyle(.linear).tint(Color.running).frame(width: 72)
                        } else if !item.cwd.isEmpty {
                            Text(item.cwd).font(.system(size: 11, design: .monospaced))
                                .lineLimit(1).truncationMode(.middle)
                        }
                        Spacer(minLength: 4)
                        Text(actionLabel).foregroundColor(item.pending ? .honey : .sky)
                        Image(systemName: "chevron.right").font(.system(size: 10))
                    }.font(.system(size: 12)).foregroundColor(.dim)
                }
            }
            .padding(.leading, 16).padding(.trailing, 14).padding(.vertical, 12)
            .background(hover ? Color(rgb: 0x1c1c20) : Color.card)
            .overlay(alignment: .leading) { item.tint.frame(width: 3) }
            .clipShape(RoundedRectangle(cornerRadius: 14))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).onHover { hover = $0 }
    }
}

@MainActor
private struct SessionList: View {
    @ObservedObject var hub: HubState
    var body: some View {
        let rows = hub.snapshot.sorted.filter {
            hub.filter == 1 ? $0.pending : hub.filter == 2 ? $0.status == "running" : true
        }
        return Group {
            if rows.isEmpty {
                VStack(spacing: 15) {
                    Image(nsImage: hub.icon).resizable().interpolation(.none)
                        .scaledToFit().frame(width: 68, height: 68)
                    Text(hub.filter == 1 ? "没有待处理事项" : hub.filter == 2 ? "暂无运行中的任务" : "开始你的第一个会话")
                        .font(.system(size: 17, weight: .semibold))
                    if hub.filter == 0 {
                        Text("启动 Codex，或在设置中开启本机只读观察。")
                            .foregroundColor(.dim)
                        HStack(spacing: 10) {
                            if !hub.snapshot.demo {
                                Button("新建 Codex 任务") { hub.open(.start) }
                                    .buttonStyle(Chip(fg: .black, bg: .sky))
                            }
                            Button("连接设置") { hub.open(.settings) }.buttonStyle(Chip())
                            if !hub.snapshot.demo {
                                Button("体验演示") { hub.demonstration(true) }.buttonStyle(Chip())
                            }
                        }
                    } else {
                        Button("查看全部会话") { hub.filter = 0 }.buttonStyle(Chip())
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Color.card, in: RoundedRectangle(cornerRadius: 14))
            } else {
                ScrollView {
                    LazyVStack(spacing: 6) {
                        ForEach(rows) { row in
                            SessionCard(item: row) { hub.open(.detail(row.key)) }
                        }
                    }
                }
            }
        }
    }
}

@MainActor
private struct ReplyEditor: View {
    @Binding var text: String
    let label: String
    let valid: Bool
    let action: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextEditor(text: $text)
                .font(.system(size: 14)).scrollContentBackground(.hidden)
                .frame(height: 65).padding(7)
                .background(Color.black.opacity(0.4), in: RoundedRectangle(cornerRadius: 9))
                .accessibilityLabel(Text(label))
            HStack {
                Text("⌘ + Enter").font(.caption).foregroundColor(.dim)
                Spacer()
                Button(label, action: action)
                    .buttonStyle(Chip(fg: .black, bg: .sky))
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(!valid).opacity(valid ? 1 : 0.43)
            }
        }
    }
}

@MainActor
private struct Detail: View {
    @ObservedObject var hub: HubState
    let key: RequestKey

    @ViewBuilder private func answerControls(_ row: Session) -> some View {
        if row.readonly {
            Label("只读连接，请回到原客户端处理。", systemImage: "eye")
                .font(.callout).foregroundColor(.dim)
        } else if row.status == "approval" {
            if row.detail.isEmpty {
                Text("缺少完整操作说明，请在原客户端核对。").foregroundColor(.honey)
            } else {
                HStack {
                    Button("拒绝") { hub.submit(key, allow: false) }
                        .buttonStyle(Chip(fg: .coral))
                    Spacer()
                    Button("仅允许本次") { hub.submit(key, allow: true) }
                        .buttonStyle(Chip(fg: .black, bg: .sky))
                }
            }
        } else if row.status == "question" || row.editable {
            if row.status == "question" {
                ForEach(row.options.indices, id: \.self) { index in
                    let selected = hub.choices[key] == index
                    Button {
                        if selected { hub.choices.removeValue(forKey: key) }
                        else { hub.choices[key] = index }
                    } label: {
                        HStack {
                            Text("\(index + 1)").foregroundColor(.sky)
                            Text(row.options[index]).fixedSize(horizontal: false, vertical: true)
                                .multilineTextAlignment(.leading)
                            Spacer()
                            Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                        }
                    }.buttonStyle(Chip(fg: selected ? .sky : .white,
                                       bg: selected ? Color.sky.opacity(0.13) : Color.white.opacity(0.07)))
                }
            }
            if row.editable && hub.choices[key] == nil {
                Text(row.status == "question" ? "自定义回复" : "下一条消息").foregroundColor(.dim)
                ReplyEditor(text: Binding(get: { hub.drafts[key] ?? "" }, set: { hub.drafts[key] = $0 }),
                            label: row.status == "question" ? "提交回答" : "发送消息",
                            valid: hub.answer(for: row) != nil) {
                    hub.submit(key)
                }
            } else if !row.options.isEmpty {
                HStack {
                    if hub.choices[key] != nil && hub.drafts[key]?.isEmpty == false {
                        Text("将提交所选项，取消选择可恢复草稿。").foregroundColor(.dim)
                    }
                    Spacer()
                    Button("提交回答") { hub.submit(key) }
                        .buttonStyle(Chip(fg: .black, bg: .sky))
                        .disabled(hub.answer(for: row) == nil)
                }
            } else { Text("请在原客户端回答。").foregroundColor(.dim) }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 13) {
                if let item = hub.snapshot.find(key) {
                    SessionHeader(item: item)
                    Text("会话 " + item.id).font(.system(size: 11, design: .monospaced))
                        .foregroundColor(.dim).textSelection(.enabled)
                    if let source = item.sourceId, !source.isEmpty {
                        Text("来源 " + source).font(.system(size: 11, design: .monospaced))
                            .fixedSize(horizontal: false, vertical: true)
                            .foregroundColor(.dim).textSelection(.enabled)
                    }
                    if !item.cwd.isEmpty {
                        Text(item.cwd).foregroundColor(.dim).textSelection(.enabled)
                    }
                    Divider()
                    Text(item.summary).font(.system(size: 16, weight: .semibold))
                        .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    if !item.detail.isEmpty {
                        Text(item.detail).font(.system(size: 13, design: .monospaced))
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                            .padding(12).background(Color.black.opacity(0.4), in: RoundedRectangle(cornerRadius: 9))
                    }
                    answerControls(item)
                    if item.removable {
                        HStack {
                            if !item.cwd.isEmpty && item.cwd.hasPrefix("/") {
                                Button("在访达中显示目录") {
                                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: item.cwd)])
                                }.buttonStyle(Chip())
                            }
                            Spacer()
                            Button("移出列表") { hub.remove(item) }.buttonStyle(Chip())
                        }
                    }
                } else {
                    Label("此请求已更新或失效", systemImage: "exclamationmark.circle")
                        .font(.headline).foregroundColor(.honey)
                    if let old = hub.drafts[key], !old.isEmpty {
                        Text("原草稿仅供复制。").foregroundColor(.dim)
                        Text(old).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    }
                    Button("返回会话列表") { hub.open(.list) }.buttonStyle(Chip())
                }
            }.frame(maxWidth: .infinity, alignment: .leading).padding(17)
        }.background(Color.card, in: RoundedRectangle(cornerRadius: 14))
    }
}

@MainActor
private struct UsageView: View {
    let data: Snapshot
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("最近报告的剩余额度").font(.headline)
                if data.latestQuota.isEmpty {
                    Text("暂未收到可用额度数据。").foregroundColor(.dim)
                }
                ForEach(data.latestQuota) { item in
                    HStack {
                        Text(item.agent).frame(width: 105, alignment: .leading)
                        ProgressView(value: item.quota, total: 100)
                            .progressViewStyle(.linear).tint(item.quota < 40 ? Color.honey : Color.running)
                        Text("余 \(Int(item.quota))%").monospacedDigit().frame(width: 60)
                        Text(item.lastUpdate).foregroundColor(.dim)
                    }
                }
                Divider()
                Text("会话 Token").font(.headline)
                ForEach(data.sorted) { row in
                    HStack {
                        Text(row.agent).foregroundColor(row.agentTint).lineLimit(1)
                        Text(row.project).lineLimit(1).truncationMode(.middle)
                        Text("#" + String(row.id.suffix(6))).foregroundColor(.dim).font(.caption)
                        Spacer()
                        Text(row.tokens > 0 ? row.tokens.formatted() : "未报告").monospacedDigit()
                    }
                }
                Text("按来源展示最后一次读数。相同来源的多条会话可能共享同一额度，未报告的用量不计为零。")
                    .font(.callout).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
            }.frame(maxWidth: .infinity, alignment: .leading).padding(17)
        }.background(Color.card, in: RoundedRectangle(cornerRadius: 14))
    }
}

@MainActor
private struct Preferences: View {
    @ObservedObject var hub: HubState
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 15) {
                Picker("悬浮位置", selection: Binding(get: { hub.placement }, set: { hub.setPlacement($0) })) {
                    ForEach(Placement.allCases, id: \.self) { place in Text(place.rawValue).tag(place) }
                }.pickerStyle(.segmented)
                Toggle("显示桌面宠物", isOn: $hub.pet)
                Toggle("专注模式，仅保留待办计数", isOn: $hub.muted)
                Divider()
                Toggle("只读观察本机会话", isOn: Binding(
                    get: { hub.snapshot.watching },
                    set: { _ = hub.perform("watch", ["enabled": $0]) }
                )).disabled(hub.snapshot.demo)
                Text("开启后会读取本机受支持的任务日志，用于显示状态和用量。只读会话无法代为回答或审批。")
                    .foregroundColor(.dim).font(.callout).fixedSize(horizontal: false, vertical: true)
                if !hub.snapshot.demo {
                    Label(hub.hooksReady ? "Claude Code 本机监听已启动，需另行配置 Hook。" : "Claude Code 本机监听未启动。",
                          systemImage: hub.hooksReady ? "link" : "link.badge.plus")
                        .foregroundColor(.dim).font(.callout)
                }
                Divider()
                HStack {
                    Button(hub.snapshot.demo ? "退出演示" : "进入演示") {
                        hub.demonstration(!hub.snapshot.demo)
                    }.buttonStyle(Chip())
                    Spacer()
                    Button("退出 AgentHub") { NSApp.terminate(nil) }.buttonStyle(Chip(fg: .coral))
                }
            }
            .toggleStyle(.switch).frame(maxWidth: .infinity, alignment: .leading).padding(17)
        }.background(Color.card, in: RoundedRectangle(cornerRadius: 14))
    }
}

@MainActor
private struct StartView: View {
    @ObservedObject var hub: HubState
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("新建托管会话").font(.headline)
                Text("使用已安装、已登录的 Codex。开始后，提示词和项目内容将按本机 Codex 配置处理，可能产生用量。")
                    .foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                Button("选择工作目录…") { hub.selectFolder() }.buttonStyle(Chip())
                if !hub.folder.isEmpty {
                    Text(hub.folder).textSelection(.enabled).font(.system(size: 12, design: .monospaced))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text("要交给 Codex 的任务").font(.headline)
                ReplyEditor(text: $hub.prompt, label: "启动任务",
                            valid: !hub.folder.isEmpty && !hub.prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) {
                    hub.launch()
                }
            }.padding(17)
        }.background(Color.card, in: RoundedRectangle(cornerRadius: 14))
    }
}

@MainActor
private struct Cards: View {
    @ObservedObject var hub: HubState

    private func tab(_ name: String, count: Int, index: Int) -> some View {
        Button {
            hub.filter = index
            hub.open(.list)
        } label: {
            HStack(spacing: 6) {
                Text(name)
                Text("\(count)").monospacedDigit().foregroundColor(index == 1 ? .honey : index == 2 ? .running : .dim)
            }
        }.buttonStyle(Chip(fg: hub.filter == index ? .white : .dim,
                           bg: hub.filter == index ? Color.white.opacity(0.15) : .clear))
    }

    private var header: some View {
        HStack(spacing: 3) {
            if hub.page == .list {
                tab("全部", count: hub.snapshot.sessions.count, index: 0)
                tab("待处理", count: hub.snapshot.pending, index: 1)
                tab("运行中", count: hub.snapshot.running, index: 2)
            } else {
                Tool(system: "arrow.left", text: "返回会话") { hub.open(.list) }
                Text(hub.page.title).font(.headline)
            }
            Spacer(minLength: 3)
            if hub.snapshot.demo {
                Button("退出演示") { hub.demonstration(false) }.buttonStyle(Chip(fg: .honey))
            } else {
                Tool(system: "plus", text: "新建托管会话") { hub.open(.start) }
            }
            Tool(system: hub.muted ? "bell.slash" : "bell", text: "专注模式", active: hub.muted) { hub.muted.toggle() }
            Tool(system: hub.pinned ? "pin.fill" : "pin", text: "固定悬浮窗", active: hub.pinned) { hub.pin() }
            Tool(system: "gearshape", text: "设置") { hub.open(.settings) }
        }.padding(.horizontal, 5).frame(height: 46)
    }

    @ViewBuilder private var bodyPage: some View {
        switch hub.page {
        case .list: SessionList(hub: hub)
        case .detail(let key): Detail(hub: hub, key: key).id(key)
        case .start: StartView(hub: hub)
        case .usage: UsageView(data: hub.snapshot)
        case .settings: Preferences(hub: hub)
        }
    }

    var body: some View {
        let visibleMessage = hub.message.isEmpty ? hub.snapshot.notice : hub.message
        return VStack(spacing: 0) {
            header
            if !visibleMessage.isEmpty {
                HStack {
                    Text(visibleMessage).font(.callout).foregroundColor(.honey)
                        .lineLimit(3).help(visibleMessage).textSelection(.enabled)
                    Spacer()
                    if !hub.message.isEmpty {
                        Tool(system: "xmark", text: "关闭提示") { hub.message = "" }
                    }
                }.padding(.horizontal, 9).padding(.bottom, 8)
            }
            bodyPage.frame(maxWidth: .infinity, maxHeight: .infinity)
            Button {
                hub.open(hub.page == .usage ? .list : .usage)
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chart.bar.fill")
                    Text(hub.page == .usage ? "返回会话" : "查看用量")
                    Spacer()
                    if hub.snapshot.demo {
                        Text("演示数据").foregroundColor(.honey)
                    } else if let latest = hub.snapshot.sessions.filter({ $0.tokens > 0 }).max(by: { $0.updated < $1.updated }) {
                        Text("最近会话 · \(latest.agent) · \(latest.tokens.formatted()) tokens").lineLimit(1)
                    }
                    Image(systemName: "chevron.right")
                }.font(.system(size: 12)).foregroundColor(.dim).contentShape(Rectangle())
            }.buttonStyle(.plain).frame(height: 39).padding(.horizontal, 11)
        }
        .padding(.horizontal, 9)
        .frame(width: hub.panelWidth, height: hub.cardHeight)
        .background(Color.shell)
        .clipShape(RoundedRectangle(cornerRadius: hub.placement == .top ? 0 : 22, style: .continuous))
    }
}

@MainActor
struct HUD: View {
    @ObservedObject var hub: HubState
    var body: some View {
        Group {
            if hub.placement.vertical {
                HStack(spacing: 9) {
                    if hub.expanded && hub.placement == .right { Cards(hub: hub) }
                    Bar(hub: hub, vertical: true)
                    if hub.expanded && hub.placement == .left { Cards(hub: hub) }
                }
            } else {
                VStack(spacing: hub.placement == .top ? 0 : 9) {
                    Bar(hub: hub, vertical: false)
                        .frame(width: hub.placement == .top ? hub.panelWidth : min(hub.panelWidth, 428))
                    if hub.expanded { Cards(hub: hub) }
                }.clipShape(RoundedRectangle(cornerRadius: hub.placement == .top ? 17 : 0))
            }
        }
        .font(.system(size: 13)).foregroundColor(.white)
        .environment(\.colorScheme, .dark)
        .onHover { hub.hover($0) }
    }
}

@MainActor
struct Companion: View {
    @ObservedObject var hub: HubState
    @Environment(\.accessibilityReduceMotion) private var reducedMotion
    @State private var lifted = false

    var body: some View {
        ZStack(alignment: .topTrailing) {
            Image(nsImage: hub.icon).resizable().interpolation(.none).scaledToFit()
                .frame(width: 89, height: 89)
                .offset(y: lifted && !reducedMotion ? -5 : 0)
                .animation(.easeOut(duration: 0.15), value: lifted)
            if hub.snapshot.pending > 0 {
                Text("\(hub.snapshot.pending)").font(.system(size: 12, weight: .bold))
                    .foregroundColor(.black).padding(6).background(Color.honey, in: Circle())
            }
        }
        .frame(width: 102, height: 102)
        .overlay(DragSurface(click: { hub.focusPending() }, moved: { hub.moveHUD(true) }))
        .onHover { lifted = $0 }
        .help("拖动小水獭，或点击查看待办")
    }
}
