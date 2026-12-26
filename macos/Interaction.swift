import AppKit
import SwiftUI

extension Session {
    var interactionTarget: String {
        if let target = approvalTarget, !target.isEmpty { return target }
        return "请核对下方参数"
    }

    // Match the exact request shown in the warning. A provider may revise
    // parameters without rotating the request key. Paths and command texts
    // are compared byte-for-byte, including Unicode normalization.
    func matchesHighRiskApproval(_ shown: Session) -> Bool {
        key == shown.key && sameConversation(as: shown) &&
        status == "approval" && interactive && remainingSeconds() != 0 &&
        AgentVisualState.from(session: self) == .highRisk &&
        turnId == shown.turnId && queueOrder == shown.queueOrder && deadlineMs == shown.deadlineMs &&
        summary.utf8.elementsEqual(shown.summary.utf8) &&
        interactionTarget.utf8.elementsEqual(shown.interactionTarget.utf8) &&
        cwd.utf8.elementsEqual(shown.cwd.utf8) && detail.utf8.elementsEqual(shown.detail.utf8)
    }

    var interactionNote: String {
        guard status == "question" else { return detail }
        if detail == summary { return "" }
        // Some adapters also supply a legacy transcript containing the
        // options, for clients without the separate descriptions field.
        if optionDescriptions?.count == options.count, !options.isEmpty {
            var bullets = ""
            var numbered = ""
            var plain = ""
            for i in options.indices {
                bullets += "\n• \(options[i])　\(explanation(i))"
                numbered += "\n\(i + 1). \(options[i])  \(explanation(i))"
                plain += "\n\(options[i])  \(explanation(i))"
            }
            for group in [bullets, numbered, plain] where detail.hasSuffix(group) {
                var rest = String(detail.dropLast(group.count))
                if rest.hasPrefix(summary) { rest.removeFirst(summary.count) }
                else if rest.hasSuffix(summary) { rest.removeLast(summary.count) }
                return rest.trimmingCharacters(in: .whitespacesAndNewlines)
            }
        }
        return detail
    }

    // Keep small questions compact and let longer commands and lists scroll.
    // No text is elided in the scrollable part of the card.
    func interactionHeight(width: CGFloat) -> CGFloat {
        func height(_ text: String, size: CGFloat, inset: CGFloat) -> CGFloat {
            guard !text.isEmpty else { return 0 }
            let font = NSFont.systemFont(ofSize: size, weight: .medium)
            let limit = NSSize(width: max(100, width - inset), height: 550)
            let rect = (text as NSString).boundingRect(with: limit, options: [.usesLineFragmentOrigin, .usesFontLeading],
                                                       attributes: [.font: font])
            return ceil(rect.height) + 3
        }
        var amount: CGFloat = 169 + height(summary, size: 16, inset: 54)
        if status == "approval" {
            amount += 36 + height(interactionTarget, size: 13, inset: 118)
            if !cwd.isEmpty { amount += 7 + height(cwd, size: 13, inset: 118) }
        }
        if !interactionNote.isEmpty {
            amount += height(interactionNote, size: 13, inset: 68) + (status == "approval" ? 27 : 9)
        }
        if status == "question" {
            for n in options.indices {
                amount += 26 + height(options[n], size: 14, inset: 102)
                let description = explanation(n)
                if !description.isEmpty { amount += height(description, size: 12, inset: 102) + 3 }
            }
            if canText { amount += 53 }
        }
        return min(540, max(224, amount))
    }
}

@MainActor
enum ApprovalWarning {
    static func present(_ row: Session) -> Bool {
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = "仅允许 \(row.agent) 执行本次高危操作？"
        var lines = [row.summary, "操作对象  \(row.interactionTarget)"]
        if !row.cwd.isEmpty { lines.append("工作目录  \(row.cwd)") }
        lines.append("请确认已核对完整参数。取消后可返回审批卡片查看。")
        alert.informativeText = lines.joined(separator: "\n\n")
        let cancel = alert.addButton(withTitle: "取消")
        let approve = alert.addButton(withTitle: "仅允许本次")
        approve.hasDestructiveAction = true
        // Return and Escape must never grant a permission.
        cancel.keyEquivalent = "\u{1b}"
        cancel.keyEquivalentModifierMask = []
        approve.keyEquivalent = ""
        alert.window.defaultButtonCell = nil
        alert.window.level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + 2)
        return alert.runModal() == .alertSecondButtonReturn
    }
}

extension HubState {
    // The keyboard handler belongs only to the focused floating panel.
    // Never intercept keystrokes from other apps, editors or IME candidates.
    func interactionKey(code: UInt16, number: Int?, editing: Bool, repeated: Bool) -> Bool {
        guard expanded, case .interaction(let key) = page else { return false }
        if code == 53 { collapse(); return true }
        // Suppress repeats before dispatching to a newly focused button or
        // text field. The panel has already excluded marked IME text.
        if repeated && (code == 36 || code == 76 || (code == 49 && !editing)) { return true }
        guard !editing, let row = snapshot.find(key), row.interactive, row.status == "question" else { return false }
        if code == 36 || code == 76 {
            if answer(for: row) != nil { submit(key) }
            return true
        }
        let count = row.answerCount
        guard count > 0 else { return false }
        let index: Int
        if code == 125 || code == 126 {
            let down = code == 125
            let old = choices[key] ?? (down ? -1 : 0)
            index = (old + (down ? 1 : -1) + count) % count
        } else if let n = number, (1...8).contains(n), n <= count {
            index = n - 1
        } else { return false }
        choices[key] = index
        return true
    }

    func selectInteraction(_ key: RequestKey, choice: Int) {
        guard expanded, page == .interaction(key), let row = snapshot.find(key),
              row.status == "question", row.interactive, (0..<row.answerCount).contains(choice) else { return }
        activateEditor()
        choices[key] = choice
    }

    func turnInteraction(_ key: RequestKey, delta: Int) {
        let rows = snapshot.requests
        guard expanded, page == .interaction(key), let i = rows.firstIndex(where: { $0.key == key }),
              rows.count > 1, delta == 1 || delta == -1 else { return }
        openSession(rows[(i + delta + rows.count) % rows.count])
    }
}

private struct AnswerIndex: View {
    let index: Int
    let selected: Bool
    var body: some View {
        Text("\(index + 1)")
            .font(.system(size: 12, weight: .semibold, design: .monospaced))
            .foregroundColor(selected ? Color.onAccent : Color.dim)
            .frame(width: 22, height: 22)
            .background(selected ? AgentVisualState.question.palette.color : Color.iconWell,
                        in: RoundedRectangle(cornerRadius: 6))
            .accessibilityHidden(true)
    }
}

private struct AnswerRadio: View {
    let selected: Bool
    var body: some View {
        let accent = AgentVisualState.question.palette.color
        Circle().strokeBorder(selected ? accent : Color.hairlineStrong, lineWidth: 1.5)
            .frame(width: 16, height: 16)
            .overlay { if selected { Circle().fill(accent).frame(width: 8, height: 8) } }
            .accessibilityHidden(true)
    }
}

@MainActor
private struct AnswerOption: View {
    let index: Int
    let title: String
    let description: String
    let selected: Bool
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        let surface = RoundedRectangle(cornerRadius: 10, style: .continuous)
        let accent = AgentVisualState.question.palette.color
        return Button(action: action) {
            HStack(spacing: 11) {
                AnswerIndex(index: index, selected: selected)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).font(.system(size: 14, weight: .medium)).foregroundColor(.primary)
                    if !description.isEmpty {
                        Text(description).font(.system(size: 12))
                            .foregroundColor(selected ? Color(rgb: 0x7DD3FC) : .dim)
                    }
                }
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                AnswerRadio(selected: selected)
            }
            .padding(.horizontal, 13).padding(.vertical, 8)
            .background(selected ? accent.opacity(0.10) : (hovered ? Color.iconWell : Color.card), in: surface)
            .overlay(surface.strokeBorder(selected ? accent : (hovered ? Color.hairlineStrong : Color.hairline)))
            .contentShape(surface)
        }.buttonStyle(.plain).onHover { hovered = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

@MainActor
struct InteractionCard: View {
    @ObservedObject var hub: HubState
    let row: Session
    @FocusState private var writing: Bool
    @State private var ready = false
    init(hub: HubState, row: Session) {
        self.hub = hub
        self.row = row
    }

    private var key: RequestKey { row.key }
    private var approval: Bool { row.status == "approval" }
    private var current: Int? { hub.choices[key] }
    private var custom: Bool { row.canText && (row.options.isEmpty || current == row.options.count) }
    private var text: Binding<String> {
        Binding(get: { hub.drafts[key] ?? "" }, set: { value in
            guard hub.expanded, hub.page == .interaction(key), hub.snapshot.find(key)?.canText == true else { return }
            if !custom { hub.selectInteraction(key, choice: row.options.count) }
            hub.drafts[key] = value
        })
    }

    private var header: some View {
        let pending = hub.snapshot.requests
        let compact = hub.panelWidth < 580
        return HStack(spacing: 8) {
            Button { hub.open(.list) } label: {
                if compact { Image(systemName: "arrow.left") }
                else { Label("会话列表", systemImage: "arrow.left") }
            }.buttonStyle(Chip()).fixedSize().accessibilityLabel("会话列表")
            Button { hub.open(.detail(key)) } label: {
                HStack(spacing: 7) {
                    AgentLogo(agent: row.agent, side: 18)
                    Text(row.agent).fontWeight(.semibold).lineLimit(1)
                    SessionStatus(item: row, state: hub.visualState(for: row))
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).help("查看会话详情和聊天记录")
            if pending.count > 1, let i = pending.firstIndex(where: { $0.key == key }) {
                HStack(spacing: 1) {
                    Tool(system: "chevron.left", text: "上一条待办", borderless: true) { hub.turnInteraction(key, delta: -1) }
                    Text("\(i + 1) / \(pending.count)").monospacedDigit().foregroundColor(.dim).fixedSize()
                    Tool(system: "chevron.right", text: "下一条待办", borderless: true) { hub.turnInteraction(key, delta: 1) }
                }
                .font(.system(size: 11)).background(Color.card, in: RoundedRectangle(cornerRadius: 8))
            }
            Spacer(minLength: 0)
            if hub.snapshot.demo { Text("演示").foregroundColor(.honey) }
            if row.canOpenOriginal && !hub.snapshot.demo {
                Button { hub.openOriginal(row) } label: {
                    if compact { Image(systemName: "arrow.up.right") }
                    else { Label("回到原会话", systemImage: "arrow.up.right") }
                }.buttonStyle(Chip(fg: .sky, bg: Color.actionBlue.opacity(0.12)))
                    .fixedSize().accessibilityLabel("回到原会话")
            }
        }.frame(height: 52)
    }

    @ViewBuilder private var progress: some View {
        if let index = row.questionIndex, let total = row.questionCount, total > 1, (1...total).contains(index) {
            let accent = AgentVisualState.question.palette.color
            if total <= 12 {
                HStack(spacing: 3) {
                    ForEach(1...total, id: \.self) { step in
                        Capsule().fill(step < index ? Color.success : (step == index ? accent : Color.hairlineStrong))
                            .frame(width: 14, height: 3)
                    }
                }.accessibilityHidden(true)
            } else {
                ProgressView(value: Double(index), total: Double(total)).tint(accent).frame(width: 68)
            }
            Text("第 \(index)/\(total) 题").monospacedDigit().font(.system(size: 11)).foregroundColor(.dim)
        }
    }

    private var heading: some View {
        let state = hub.visualState(for: row)
        let accent = state.palette.color
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Label(state.palette.label, systemImage: approval ? "checkmark.shield.fill" : "questionmark.bubble.fill")
                    .font(.system(size: 13, weight: .semibold)).foregroundColor(accent)
                if let tag = row.questionHeader, !tag.isEmpty {
                    Text(tag).font(.system(size: 12)).lineLimit(1).help(tag)
                }
                Spacer(minLength: 4)
                progress
            }
            Text(row.summary).font(.system(size: 16, weight: .semibold)).lineSpacing(2)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
        }
        .padding(12).background(accent.opacity(0.09), in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(accent.opacity(0.27)))
    }

    private func metadata(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label).font(.system(size: 11)).foregroundColor(.muted)
            Text(verbatim: value).font(.system(size: 12, design: .monospaced))
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .padding(.horizontal, 12).padding(.vertical, 9)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 9))
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Color.hairline))
    }

    @ViewBuilder private var note: some View {
        if approval {
            VStack(spacing: 8) {
                HStack(alignment: .top, spacing: 8) {
                    metadata("智能体", row.agent)
                    metadata("工作目录", row.cwd.isEmpty ? "未提供" : row.cwd)
                }
                HStack(alignment: .top, spacing: 8) {
                    metadata("操作对象", row.interactionTarget)
                    metadata("会话编号", "#" + row.threadTag)
                }
            }
        }
        if !row.interactionNote.isEmpty {
            if approval {
                HStack {
                    Text("完整参数").font(.system(size: 12)).foregroundColor(.dim)
                    Spacer()
                    Button {
                        NSPasteboard.general.clearContents()
                        if !NSPasteboard.general.setString(row.interactionNote, forType: .string) {
                            hub.message = "无法复制，请选中参数按 ⌘C。"
                        }
                    } label: {
                        Label("复制", systemImage: "doc.on.doc")
                    }.buttonStyle(.plain).font(.system(size: 11)).foregroundColor(.sky)
                }.padding(.horizontal, 3)
                Text(verbatim: row.interactionNote).font(.system(size: 13, design: .monospaced)).lineSpacing(2)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .background(Color.card, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 11, style: .continuous)
                        .strokeBorder(Color.white.opacity(0.09), lineWidth: 0.9))
            } else {
                Text(row.interactionNote).font(.system(size: 13)).foregroundColor(.dim)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 6)
            }
        }
    }

    private var editor: some View {
        let accent = AgentVisualState.question.palette.color
        return HStack(spacing: 11) {
            if !row.options.isEmpty { AnswerIndex(index: row.options.count, selected: custom) }
            VStack(alignment: .leading, spacing: 7) {
                if !row.options.isEmpty {
                    HStack {
                        Text("其他自定义方案").font(.system(size: 13, weight: .medium))
                        Text("输入即选中").foregroundColor(.muted).font(.system(size: 11))
                    }
                }
                TextField("输入你的回答…", text: text)
                    .textFieldStyle(.plain).font(.system(size: 14)).focused($writing)
                    .padding(.horizontal, 9).frame(height: 29)
                    .background(Color.track, in: RoundedRectangle(cornerRadius: 6))
                    .onChange(of: writing) { active in
                        if active && !custom { hub.selectInteraction(key, choice: row.options.count) }
                    }
                    .onSubmit {
                        if let editor = NSApp.keyWindow?.firstResponder as? NSTextView, editor.hasMarkedText() { return }
                        if ready && custom && hub.answer(for: row) != nil { hub.submit(key) }
                    }
            }
            if !row.options.isEmpty { AnswerRadio(selected: custom) }
        }
        .padding(.horizontal, 13).padding(.vertical, 10)
        .background(custom ? accent.opacity(0.1) : Color.card, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(writing || custom ? accent : Color.hairline))
        .contentShape(Rectangle())
        .simultaneousGesture(TapGesture().onEnded {
            hub.activateEditor()
            if !custom { hub.selectInteraction(key, choice: row.options.count) }
            writing = true
        })
    }

    @ViewBuilder private var answers: some View {
        ForEach(row.options.indices, id: \.self) { i in
            AnswerOption(index: i, title: row.options[i], description: row.explanation(i), selected: i == current) {
                hub.selectInteraction(key, choice: i)
            }.id(i)
        }
        if row.canText { editor.id(row.options.count) }
    }

    private var contents: some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: approval ? 9 : 8) {
                    heading
                    note
                    if !approval { answers }
                }.frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, 7)
            }
            .onChange(of: current) { index in
                guard let index else { return }
                writing = custom
                scroll.scrollTo(index)
            }
        }
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 20, style: .continuous)
        return VStack(alignment: .leading, spacing: 0) {
            header
                .background {
                    if hub.placement == .floating {
                        DragSurface(click: {}, moved: { hub.moveHUD(false) })
                    }
                }
            Divider()
            contents.padding(.vertical, 12)
            let notice = hub.message.isEmpty ? (row.nativeHint ?? "") : hub.message
            if !notice.isEmpty {
                Text(notice).font(.system(size: 12)).foregroundColor(.honey)
                    .lineLimit(2).help(notice).padding(.top, 5)
            }
            Divider()
            DecisionFooter(hub: hub, row: row, ready: ready, writing: writing)
        }
        .padding(.horizontal, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(HubSurface(theme: hub.theme, accent: IslandActivity.accent(row.agent))).clipShape(shape)
        .simultaneousGesture(TapGesture().onEnded {
            if hub.expanded && hub.page == .interaction(key) { hub.activateEditor() }
        })
        .task {
            // A double-click on a completed request must not authorize the
            // next card rendered at exactly the same screen position.
            do { try await Task.sleep(nanoseconds: 360_000_000) } catch { return }
            ready = true
        }
    }
}

// Only the visible footer ticks. Updating it must not remeasure the command
// body, move the scroll position, or poll the service.
@MainActor
private struct DecisionFooter: View {
    @ObservedObject var hub: HubState
    let row: Session
    let ready, writing: Bool
    @State private var now = Date()

    var body: some View {
        let key = row.key
        let approval = row.status == "approval"
        let highRisk = hub.visualState(for: row) == .highRisk
        let valid = hub.answer(for: row) != nil
        let remaining = row.remainingSeconds(at: now)
        let enabled = ready && !hub.panelAsleep && remaining != 0
        let permit: Color = highRisk ? .coral : .success
        let mutedRed = Color(rgb: 0xE89A97)
        let mutedGreen = Color(rgb: 0x92D4A9)
        return HStack(spacing: 8) {
            if let remaining {
                Text(remaining == 0 ? "已到期" : "剩余 \(remaining) 秒")
                    .monospacedDigit().foregroundColor(remaining <= 10 ? .coral : .honey)
            } else if approval {
                Text("以原端为准").foregroundColor(.honey).help("原客户端未提供截止时间")
            } else if hub.panelWidth >= 580 {
                Text(row.cwd.isEmpty ? "#" + row.threadTag : row.cwd)
                    .lineLimit(1).truncationMode(.middle).font(.system(size: 11, design: .monospaced))
                    .foregroundColor(.muted).layoutPriority(-1)
            }
            Spacer(minLength: 0)
            if hub.panelWidth >= 560 {
                Button("收起") { hub.collapse() }.buttonStyle(Chip(fg: .dim, bg: .clear))
                    .help("保留待办与草稿（Esc）")
            }
            Group {
                if row.canReturn == true {
                    Button("交回原客户端") { hub.returnNative(key) }.buttonStyle(Chip(fg: enabled ? .primary : .dim))
                        .help("由原客户端处理，此处不提交允许或拒绝")
                }
                if approval {
                    Button("拒绝") { hub.submit(key, allow: false) }
                        .buttonStyle(Chip(fg: enabled ? .coral : mutedRed, bg: Color.coral.opacity(enabled ? 0.14 : 0.08)))
                    Button(highRisk ? "允许本次…" : "仅允许本次") { hub.submit(key, allow: true) }
                        .buttonStyle(Chip(fg: enabled ? .onAccent : (highRisk ? mutedRed : mutedGreen),
                                          bg: enabled ? permit : permit.opacity(0.12)))
                        .help(highRisk ? "再次核对高危操作后确认" : "仅允许当前请求")
                } else {
                    if row.canSkipQuestion {
                        HStack(spacing: 7) {
                            if hub.panelWidth >= 580 {
                                Text(row.skipExplanation).font(.system(size: 11)).foregroundColor(.dim)
                                    .lineLimit(2).multilineTextAlignment(.trailing)
                                    .frame(maxWidth: 150, alignment: .trailing).help(row.skipExplanation)
                            }
                            Button("跳过") { hub.skip(key) }
                                .buttonStyle(Chip(fg: enabled ? .primary : .dim)).fixedSize()
                                .help(row.skipExplanation).accessibilityHint(Text(row.skipExplanation))
                        }
                    }
                    if !row.options.isEmpty || row.canText {
                        Button("提交回答") { hub.submit(key) }
                            .buttonStyle(Chip(fg: enabled && valid ? .white : Color(rgb: 0xA4C7EA),
                                              bg: enabled && valid ? .actionBlue : Color.actionBlue.opacity(0.18)))
                            .help(writing ? "回车提交" : "数字或方向键选择，回车提交")
                            .disabled(!valid)
                    }
                }
            }.disabled(!enabled)
        }.font(.system(size: 12)).frame(height: 55)
        // A quick reopen can reuse the same card during its exit animation.
        .task(id: !hub.expanded || hub.panelAsleep ? nil : row.deadlineMs) {
            guard let deadline = row.deadlineMs, deadline > 0 else { return }
            while !Task.isCancelled && hub.expanded && !hub.panelAsleep && hub.page == .interaction(key) {
                now = Date()
                let left = Double(deadline) / 1_000 - now.timeIntervalSince1970
                guard left > 0 else { return }
                // Wake on the next displayed second, including a partial one.
                let delay = max(0.01, left - ceil(left) + 1)
                do { try await Task.sleep(nanoseconds: UInt64(delay * 1e9)) }
                catch { return }
            }
        }
    }
}
