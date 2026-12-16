import AppKit
import SwiftUI

extension Session {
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
        var amount: CGFloat = 131 + height(summary, size: 15, inset: 98)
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

extension HubState {
    // The keyboard handler belongs only to the focused floating panel.
    // Never intercept keystrokes from other apps, editors or IME candidates.
    func interactionKey(code: UInt16, number: Int?, editing: Bool, repeated: Bool) -> Bool {
        guard expanded, case .interaction(let key) = page else { return false }
        if code == 53 { collapse(); return true }
        guard !editing, let row = snapshot.find(key), row.interactive, row.status == "question" else { return false }
        if code == 36 || code == 76 {
            if !repeated, answer(for: row) != nil { submit(key) }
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

@MainActor
private struct AnswerOption: View {
    let index: Int
    let title: String
    let description: String
    let selected: Bool
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        let tint = selected ? Color.running : Color.sky
        let surface = RoundedRectangle(cornerRadius: 10, style: .continuous)
        return Button(action: action) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text("\(index + 1).").font(.system(size: 13, weight: .semibold, design: .monospaced))
                    .foregroundColor(tint).frame(width: 24, alignment: .trailing)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title).font(.system(size: 14, weight: .medium)).foregroundColor(.white)
                    if !description.isEmpty {
                        Text(description).font(.system(size: 12)).foregroundColor(.dim)
                    }
                }
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 14))
                    .foregroundColor(selected ? .running : Color.white.opacity(hovered ? 0.5 : 0.17))
                    .accessibilityHidden(true)
            }
            .padding(.leading, 6).padding(.trailing, 12).padding(.vertical, 10)
            .background(selected ? tint.opacity(0.11) : Color.white.opacity(hovered ? 0.105 : 0.044), in: surface)
            .overlay(surface.strokeBorder(selected ? tint.opacity(0.46) : .clear, lineWidth: 1))
            .contentShape(Rectangle())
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
            hub.drafts[key] = value
        })
    }

    private var header: some View {
        let pending = hub.snapshot.requests
        return HStack(spacing: 6) {
            Button {
                hub.open(.detail(key))
            } label: {
                HStack(spacing: 8) {
                    Image(row.iconName).renderingMode(.original).resizable().scaledToFit().frame(width: 18, height: 18)
                    Text(row.agent).fontWeight(.semibold).fixedSize()
                    if !row.project.isEmpty && row.project != row.agent {
                        Text(row.project).foregroundColor(.dim).lineLimit(1).truncationMode(.middle)
                    }
                    Text("#" + row.threadTag).font(.system(size: 11, design: .monospaced))
                        .foregroundColor(.dim).fixedSize()
                    Image(systemName: "arrow.up.right.square").foregroundColor(.dim)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).help("查看会话详情和聊天记录")
            Spacer(minLength: 0)
            if hub.snapshot.demo { Text("演示").foregroundColor(.honey) }
            if pending.count > 1, let i = pending.firstIndex(where: { $0.key == key }) {
                Tool(system: "chevron.left", text: "上一条待办") { hub.turnInteraction(key, delta: -1) }
                Text("\(i + 1) / \(pending.count)").monospacedDigit().foregroundColor(.dim).fixedSize()
                Tool(system: "chevron.right", text: "下一条待办") { hub.turnInteraction(key, delta: 1) }
            }
            Tool(system: "list.bullet", text: "会话列表") { hub.filter = 0; hub.open(.list) }
        }.padding(.leading, 5).frame(height: 41)
    }

    private var heading: some View {
        let tag = row.questionHeader ?? ""
        let accent = approval ? Color.honey : Color.sky
        return HStack(alignment: .firstTextBaseline, spacing: 7) {
            Image(systemName: approval ? "checkmark.shield" : "questionmark")
                .font(.system(size: 14, weight: .bold)).foregroundColor(accent)
            if !tag.isEmpty || approval {
                Text(tag.isEmpty ? "待审批" : tag).font(.system(size: 12, weight: .semibold))
                    .foregroundColor(accent).lineLimit(1).truncationMode(.middle)
                    .padding(.horizontal, 7).padding(.vertical, 4)
                    .background(accent.opacity(0.14), in: RoundedRectangle(cornerRadius: 6))
                    .frame(maxWidth: 128, alignment: .leading).fixedSize(horizontal: true, vertical: false)
                    .help(tag)
            }
            Text(row.summary).font(.system(size: 15, weight: .semibold)).lineSpacing(2)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
            if let index = row.questionIndex, let total = row.questionCount, total > 1 {
                Text("第 \(index)/\(total) 题").font(.system(size: 11)).foregroundColor(.dim).fixedSize()
            }
        }.padding(.horizontal, 5).padding(.vertical, 5)
    }

    @ViewBuilder private var note: some View {
        if !row.interactionNote.isEmpty {
            if approval {
                Text(row.interactionNote).font(.system(size: 13, design: .monospaced)).lineSpacing(2)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12).background(Color.card, in: RoundedRectangle(cornerRadius: 10))
            } else {
                Text(row.interactionNote).font(.system(size: 13)).foregroundColor(.dim)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 6)
            }
        }
    }

    private var editor: some View {
        HStack(spacing: 8) {
            if !row.options.isEmpty {
                Text("\(row.options.count + 1).").foregroundColor(.running).monospacedDigit()
                Text("其他").foregroundColor(.dim)
            }
            TextField("输入你的回答…", text: text)
                .textFieldStyle(.plain).font(.system(size: 14)).focused($writing)
                .onSubmit { if ready { hub.submit(key) } }
                .simultaneousGesture(TapGesture().onEnded { hub.activateEditor() })
        }
        .padding(.horizontal, 12).frame(height: 43)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Color.running.opacity(writing ? 0.65 : 0.24)))
    }

    @ViewBuilder private var answers: some View {
        ForEach(row.options.indices, id: \.self) { i in
            AnswerOption(index: i, title: row.options[i], description: row.explanation(i), selected: i == current) {
                hub.selectInteraction(key, choice: i)
            }.id(i)
        }
        if row.canText {
            Group {
                if custom {
                    editor
                } else {
                    AnswerOption(index: row.options.count, title: "其他", description: "", selected: false) {
                        hub.selectInteraction(key, choice: row.options.count)
                    }
                }
            }.id(row.options.count)
        }
    }

    private var contents: some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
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

    private var footer: some View {
        let valid = hub.answer(for: row) != nil
        return HStack(spacing: 9) {
            if approval {
                Text("仅对本次生效").foregroundColor(.honey)
            } else if writing {
                Text("回车提交").foregroundColor(.dim)
            } else {
                Text(row.options.isEmpty ? "Esc 收起" : "数字或 ↑↓ 选择   ↩ 提交")
                    .foregroundColor(.dim).lineLimit(1)
            }
            Spacer(minLength: 0)
            Button("收起") { hub.collapse() }.buttonStyle(Chip(fg: .dim, bg: .clear))
                .help("保留待办与草稿（Esc）")
            if approval {
                if row.canSkip == true {
                    Button("交回原客户端") { hub.skip(key) }.buttonStyle(Chip()).disabled(!ready)
                        .help("交回原客户端，继续按原有权限规则处理")
                }
                Button("拒绝") { hub.submit(key, allow: false) }.buttonStyle(Chip(fg: .coral)).disabled(!ready)
                Button("仅允许本次") { hub.submit(key, allow: true) }
                    .buttonStyle(Chip(fg: .black, bg: .sky)).disabled(!ready)
            } else {
                if row.canSkip == true {
                    Button("跳过") { hub.skip(key) }.buttonStyle(Chip()).disabled(!ready)
                        .help("向原请求提交跳过")
                }
                if !row.options.isEmpty || row.canText {
                    Button("提交") { hub.submit(key) }
                        .buttonStyle(Chip(fg: valid ? .black : .dim, bg: valid ? .running : Color.card))
                        .disabled(!valid || !ready)
                }
            }
        }.font(.system(size: 12)).frame(height: 48)
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 20, style: .continuous)
        return VStack(alignment: .leading, spacing: 0) {
            header
            contents
            Divider()
            if !hub.message.isEmpty {
                Text(hub.message).font(.system(size: 12)).foregroundColor(.honey)
                    .lineLimit(2).help(hub.message).padding(.top, 5)
            }
            footer
        }
        .padding(.horizontal, 13)
        .frame(width: hub.panelWidth, height: hub.cardHeight)
        .background(Color.shell, in: shape).clipShape(shape)
        .overlay(shape.strokeBorder(Color.white.opacity(0.12), lineWidth: 1))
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
