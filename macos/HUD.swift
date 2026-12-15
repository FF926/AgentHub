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

private func levelTint(_ value: Int?) -> Color {
    guard let value else { return .dim }
    return value < 20 ? .coral : value < 40 ? .honey : .running
}

@MainActor
private struct Quota: View {
    let item: AgentInfo
    let compact: Bool

    private var meter: some View {
        let value = item.primary ?? item.secondary
        return ZStack {
            Circle().stroke(Color.white.opacity(0.15), lineWidth: 2)
            if let value, value > 0 {
                Circle().trim(from: 0, to: CGFloat(value) / 100)
                    .stroke(levelTint(value), style: StrokeStyle(lineWidth: 2, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            Image(item.iconName).renderingMode(.original).resizable().scaledToFit()
                .frame(width: 16, height: 16)
        }.frame(width: 26, height: 26)
    }

    private var reading: some View {
        VStack(spacing: 0) {
            if let primary = item.primary {
                Text("\(primary)%").foregroundColor(levelTint(primary))
            }
            if let secondary = item.secondary {
                Text("周\(secondary)%").foregroundColor(levelTint(secondary))
                    .font(.system(size: 10, weight: .medium))
            }
            if item.primary == nil && item.secondary == nil {
                Text(item.price ?? "—").foregroundColor(item.price == nil ? .dim : .white)
            }
        }
        .font(.system(size: 12, weight: .semibold)).monospacedDigit()
        .lineLimit(1).minimumScaleFactor(0.72)
        .frame(width: 36)
    }
    var body: some View {
        Group {
            if compact {
                VStack(spacing: 3) { meter; reading }
            } else {
                HStack(spacing: 4) { meter; reading }
            }
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(item.summary))
        .help(item.summary)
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
                if (vertical ? hub.expanded : (hub.cameraGap == 0 && hub.panelWidth >= 460)) {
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
            if !vertical && hub.cameraGap == 0 && hub.placement == .top && hub.panelWidth >= 550 {
                Text(hub.snapshot.demo ? "演示模式" : "AgentHub")
                    .font(.system(size: 14, weight: .semibold))
            }
        }.overlay(DragSurface(click: { hub.toggle() }, moved: { hub.moveHUD(false) }))
            .help("点击展开或收回，拖动靠近屏幕边缘即可吸附")
    }
    private func usage(_ entries: [AgentInfo]) -> some View {
        ForEach(entries) { item in
            Button {
                hub.usageAnchor = item.agent
                hub.open(.usage)
            } label: {
                Quota(item: item, compact: vertical && !hub.expanded)
            }.buttonStyle(.plain)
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
        let entries = hub.snapshot.agents
        return Group {
            if vertical {
                VStack(spacing: 8) {
                    logo
                    badge
                    Divider().frame(width: 30)
                    usage(entries)
                    fold
                }
                .padding(.vertical, 12)
                .frame(width: hub.expanded ? 102 : 51)
                .background(Color.shell, in: RoundedRectangle(cornerRadius: 25))
            } else {
                HStack(spacing: 8) {
                    if hub.cameraGap > 0 {
                        HStack(spacing: 7) {
                            logo
                            badge
                            usage(Array(entries.prefix(2)))
                        }.frame(maxWidth: .infinity, alignment: .leading)
                        Color.clear.frame(width: hub.cameraGap)
                        HStack(spacing: 7) {
                            usage(Array(entries.dropFirst(2)))
                            if !hub.snapshot.demo {
                                Tool(system: "plus", text: "新建会话") { hub.open(.start) }
                            }
                            fold
                        }.frame(maxWidth: .infinity, alignment: .trailing)
                    } else {
                        logo
                        badge
                        Spacer(minLength: 0)
                        usage(entries)
                        fold
                    }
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
                        Text(item.replyTitle).fixedSize().foregroundColor(item.pending ? .honey : .sky)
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
                        Text(hub.snapshot.watching ? "正在观察本机会话，可在用量页查看各智能体的接入状态。" :
                             "开启本机观察，查看已有会话的进度、用量和可用回复方式。")
                            .foregroundColor(.dim).multilineTextAlignment(.center)
                        HStack(spacing: 10) {
                            if !hub.snapshot.demo && !hub.snapshot.watching {
                                Button("开启本机观察") { _ = hub.perform("watch", ["enabled": true]) }
                                    .buttonStyle(Chip(fg: .black, bg: .running))
                            } else {
                                Button("接入状态") { hub.open(.usage) }.buttonStyle(Chip())
                            }
                            if !hub.snapshot.demo {
                                Button("新建会话") { hub.open(.start) }
                                    .buttonStyle(Chip(fg: .black, bg: .sky))
                            }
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
    @ObservedObject var hub: HubState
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
                .simultaneousGesture(TapGesture().onEnded { hub.activateEditor() })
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
    @State private var draftToConfirm: String?

    private func confirmation(_ row: Session, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            Label(row.relay == "queue" ? "确认排队" : "确认继续会话", systemImage: "bubble.left.and.bubble.right")
                .font(.headline).foregroundColor(.honey)
            Text("\(row.agent) · \(row.project) · #\(String(row.id.suffix(6)))")
            Text(row.relay == "queue" ?
                 "当前任务完成后，将自动调用本机 CLI 向此会话发送下一条消息，可能消耗额度。" :
                 "将立即调用本机 CLI 继续此会话，可能消耗额度。")
                .foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
            Text(text).fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled).padding(.vertical, 4)
            HStack {
                Button("返回编辑") { draftToConfirm = nil }.buttonStyle(Chip())
                Spacer()
                Button(row.relay == "queue" ? "确认完成后发送" : "确认发送") {
                    hub.submit(key, confirmedText: text)
                }.buttonStyle(Chip(fg: .black, bg: .sky))
                    .disabled(hub.answer(for: row) != text)
            }
        }.padding(12).background(Color.sky.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
    }

    @ViewBuilder private func answerControls(_ row: Session) -> some View {
        if row.relay == "queued" {
            Label(row.guidance, systemImage: "clock").foregroundColor(.honey)
            Button("取消排队") { hub.cancelQueue(key) }.buttonStyle(Chip(fg: .coral))
        } else if row.readonly {
            Label(row.guidance, systemImage: "eye")
                .font(.callout).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
            Button("检查接入状态") { hub.open(.usage) }.buttonStyle(Chip())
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
                if let draftToConfirm, row.needsConfirmation {
                    confirmation(row, draftToConfirm)
                } else {
                    if !row.guidance.isEmpty {
                        Text(row.guidance).foregroundColor(.sky).fixedSize(horizontal: false, vertical: true)
                    }
                    Text(row.status == "question" ? "自定义回复" : "下一条消息").foregroundColor(.dim)
                    ReplyEditor(hub: hub, text: Binding(get: { hub.drafts[key] ?? "" }, set: { hub.drafts[key] = $0 }),
                                label: row.status == "question" ? "提交回答" : row.replyTitle,
                                valid: hub.answer(for: row) != nil) {
                        if row.needsConfirmation { self.draftToConfirm = hub.answer(for: row) }
                        else { hub.submit(key) }
                    }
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
                    if item.editable && item.status != "question" { answerControls(item) }
                    if !item.detail.isEmpty {
                        Text(item.detail).font(.system(size: 13, design: .monospaced))
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                            .padding(12).background(Color.black.opacity(0.4), in: RoundedRectangle(cornerRadius: 9))
                    }
                    if !item.editable || item.status == "question" { answerControls(item) }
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
private struct PeriodMeter: View {
    let title: String
    let value: Int?
    let reset: Double?

    var body: some View {
        HStack(spacing: 6) {
            Text(title).foregroundColor(.dim)
            if let value {
                ProgressView(value: Double(value), total: 100)
                    .progressViewStyle(.linear).tint(levelTint(value))
                    .frame(minWidth: 38, maxWidth: 85)
                Text("\(value)%").monospacedDigit().foregroundColor(levelTint(value))
            } else {
                Text("—").foregroundColor(.dim)
            }
            if let reset = AgentInfo.time(reset) {
                Text("\(reset) 重置").foregroundColor(.dim).font(.caption)
            }
        }.font(.system(size: 12))
    }
}

@MainActor
private struct AgentUsage: View {
    @ObservedObject var hub: HubState
    let item: AgentInfo

    private var heading: some View {
        HStack(spacing: 8) {
            Image(item.iconName).renderingMode(.original).resizable().scaledToFit()
                .frame(width: 21, height: 21)
            Text(item.agent).font(.headline)
            Text(hub.snapshot.demo ? "演示" : item.subtitle)
                .font(.caption).foregroundColor(item.available == true ? .running : .dim)
            Spacer()
            if let price = item.price {
                Text("费用 " + price).foregroundColor(.honey).monospacedDigit()
            }
            if item.canStart == true && !hub.snapshot.demo {
                Button("新建") {
                    hub.selectedAgent = item.agent
                    hub.open(.start)
                }.buttonStyle(Chip(fg: .sky, bg: Color.sky.opacity(0.12)))
            }
        }
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            heading
            if item.primary != nil || item.secondary != nil ||
                item.agent == "Codex" || item.agent == "Claude Code" {
                HStack(spacing: 10) {
                    PeriodMeter(title: "5 小时", value: item.primary, reset: item.resetAt)
                    Spacer(minLength: 0)
                    PeriodMeter(title: "周额度", value: item.secondary, reset: item.weeklyResetAt)
                }
            }
            HStack(spacing: 8) {
                if let source = item.source, !source.isEmpty { Text(source) }
                if let at = AgentInfo.time(max(item.quotaAt ?? 0, item.weeklyAt ?? 0)) {
                    Text("\(at) 更新")
                }
                Spacer(minLength: 0)
                if let tokens = item.tokens, tokens > 0 {
                    Text("\(tokens.formatted()) tokens").monospacedDigit()
                }
            }.font(.caption).foregroundColor(.dim)
            if let error = item.usageError, !error.isEmpty {
                Text(error).foregroundColor(.honey).font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let hint = item.hint, !hint.isEmpty {
                Text(hint).foregroundColor(.dim).font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            } else if item.primary == nil && item.secondary == nil && item.price == nil {
                Text("尚未收到额度或费用数据。").foregroundColor(.dim).font(.callout)
            }
        }
        .padding(.horizontal, 13).padding(.vertical, 10)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 12))
    }
}

@MainActor
private struct UsageView: View {
    @ObservedObject var hub: HubState
    private var accountList: some View {
        ScrollViewReader { scroller in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 6) {
                    ForEach(hub.snapshot.agents) { item in
                        AgentUsage(hub: hub, item: item).id(item.agent)
                    }
                    Text("百分比是各周期剩余额度。横线表示尚无有效读数，Token 计数仅反映本机记录。")
                        .font(.callout).foregroundColor(.dim).padding(.horizontal, 10)
                        .fixedSize(horizontal: false, vertical: true)
                    if !hub.snapshot.sessions.isEmpty {
                        Text("会话 Token").font(.headline).padding(.top, 8)
                        ForEach(hub.snapshot.sorted) { row in
                            HStack {
                                Text(row.agent).foregroundColor(row.agentTint).lineLimit(1)
                                Text(row.project).lineLimit(1).truncationMode(.middle)
                                Text("#" + String(row.id.suffix(6))).foregroundColor(.dim).font(.caption)
                                Spacer()
                                Text(row.tokens > 0 ? row.tokens.formatted() : "未报告").monospacedDigit()
                            }
                        }
                    }
                }.padding(.bottom, 10)
            }
            .onAppear {
                if let agent = hub.usageAnchor { scroller.scrollTo(agent, anchor: .top) }
            }
            .onChange(of: hub.usageAnchor) { agent in
                if let agent { scroller.scrollTo(agent, anchor: .top) }
            }
        }
    }
    var body: some View {
        let busy = hub.snapshot.refreshing == true
        return VStack(spacing: 6) {
            HStack {
                Text("剩余额度与费用").font(.headline)
                Spacer()
                if !hub.snapshot.demo {
                    if !hub.snapshot.watching {
                        Button("开启本机观察") { _ = hub.perform("watch", ["enabled": true]) }
                            .buttonStyle(Chip(fg: .sky))
                    }
                    Button(busy ? "刷新中…" : "刷新用量") { _ = hub.perform("refresh") }
                        .buttonStyle(Chip(fg: .black, bg: .sky)).disabled(busy)
                }
            }.padding(.horizontal, 10)
            accountList
        }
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
                Toggle("观察本机会话", isOn: Binding(
                    get: { hub.snapshot.watching },
                    set: { _ = hub.perform("watch", ["enabled": $0]) }
                )).disabled(hub.snapshot.demo)
                Text("读取本机任务日志并刷新用量。在支持的已有会话中可继续对话或排队发送，审批仅对接入的实时请求开放。")
                    .foregroundColor(.dim).font(.callout).fixedSize(horizontal: false, vertical: true)
                if !hub.snapshot.demo {
                    Button("查看智能体接入状态") { hub.open(.usage) }.buttonStyle(Chip(fg: .sky))
                    Label(hub.hooksReady ? "本机监听已就绪，外部客户端的交互请求需配置对应 Hook。" : "本机监听未启动，请检查是否有其他实例。",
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
    private func agentButton(_ item: AgentInfo) -> some View {
        let chosen = hub.selectedAgent == item.agent
        return Button {
            hub.selectedAgent = item.agent
        } label: {
            HStack(spacing: 5) {
                Image(item.iconName).renderingMode(.original).resizable().scaledToFit()
                    .frame(width: 18, height: 18)
                Text(item.agent).lineLimit(1).minimumScaleFactor(0.75)
            }
        }.buttonStyle(Chip(fg: chosen ? .sky : .white,
                           bg: chosen ? Color.sky.opacity(0.17) : Color.white.opacity(0.06)))
            .help(item.subtitle)
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 13) {
                HStack(spacing: 6) {
                    ForEach(hub.snapshot.agents) { item in agentButton(item) }
                }
                if let item = hub.selectedProvider {
                    if let hint = item.hint, !hint.isEmpty {
                        Text(hint).foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                    }
                    if item.canStart == true && !hub.snapshot.demo {
                        Text("通过本机 \(item.agent) 启动。任务和项目内容将按该客户端配置处理，可能消耗额度。")
                            .foregroundColor(.dim).fixedSize(horizontal: false, vertical: true)
                        Button("选择工作目录…") { hub.selectFolder() }.buttonStyle(Chip())
                        if !hub.folder.isEmpty {
                            Text(hub.folder).textSelection(.enabled).font(.system(size: 12, design: .monospaced))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Text("交给 \(item.agent) 的任务").font(.headline)
                        ReplyEditor(hub: hub, text: Binding(
                            get: { hub.prompts[item.agent] ?? "" },
                            set: { hub.prompts[item.agent] = $0 }
                        ), label: "启动任务", valid: hub.canLaunch) {
                            if hub.selectedAgent == item.agent { hub.launch() }
                        }.id(item.agent)
                    } else {
                        Text(hub.snapshot.demo ? "退出演示后可启动真实任务。" :
                             "当前无法直接新建 \(item.agent) 会话。")
                            .foregroundColor(.honey)
                        Button("查看接入状态") { hub.open(.usage) }.buttonStyle(Chip(fg: .sky))
                    }
                }
            }.frame(maxWidth: .infinity, alignment: .leading).padding(17)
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
        case .usage: UsageView(hub: hub)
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
                    } else if hub.snapshot.refreshing == true {
                        Text("正在刷新用量…")
                    } else if let latest = hub.snapshot.agents.first(where: {
                        $0.primary != nil || $0.secondary != nil || $0.price != nil
                    }) {
                        Text(latest.summary).lineLimit(1)
                    } else {
                        Text("查看四个智能体的接入状态")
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
                        .frame(width: hub.placement == .top ? hub.panelWidth : min(hub.panelWidth, 490))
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
