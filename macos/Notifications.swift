import AppKit
import SwiftUI

@MainActor
struct NoticePreferences: View {
    @ObservedObject var hub: HubState

    private func option(_ field: String, _ key: KeyPath<NotificationOptions, Bool>) -> Binding<Bool> {
        Binding(get: { hub.snapshot.options[keyPath: key] },
                set: { _ = hub.perform("notificationSettings", [field: $0]) })
    }

    private var behavior: String {
        if hub.muted { return "专注模式已开启。只保留待答和未读标记，关闭时不补播通知。" }
        return "只在等待你回答、审批或任务完成时提醒。关闭自动展开后，点轻提醒或消息气泡即可查看。"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("通知与声音", systemImage: "bell")
                    .font(.headline)
                Spacer()
                Toggle("专注模式", isOn: $hub.muted).fixedSize()
            }
            Text(behavior).font(.callout).foregroundColor(.dim)
                .fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 9) {
                Toggle("播放提示音", isOn: option("sound", \.sound))
                Toggle("等待回复或审批时展开对话框", isOn: option("popupWaiting", \.popupWaiting))
                Toggle("任务完成时展开对话框", isOn: option("popupDone", \.popupDone))
            }.disabled(hub.muted)
            Divider()
            Toggle("灵动岛显示任务状态和进度", isOn: option("island", \.island))
            Toggle("显示角标数字，关闭后显示圆点", isOn: option("showCounts", \.showCounts))
            Toggle("显示悬浮条用量数字", isOn: option("showUsage", \.showUsage))
            if hub.snapshot.demo {
                Text("演示中的设置仅供预览。").font(.caption).foregroundColor(.honey)
            }
        }
        .padding(13)
        .background(Color.card, in: RoundedRectangle(cornerRadius: 15, style: .continuous))
    }
}

/// A short-lived, non-activating notice. It neither requests notification
/// permissions nor hands conversation contents to a system notification log.
@MainActor
struct NoticeView: View {
    @ObservedObject var hub: HubState
    let event: HubAlert
    @State private var hovering = false
    @State private var openError = ""

    var body: some View {
        let color: Color = event.resolve(hub.snapshot)?.tint ?? .running
        let surface = RoundedRectangle(cornerRadius: 18, style: .continuous)
        return Group {
            if let row = event.resolve(hub.snapshot) {
                HStack(spacing: 10) {
                    Button { hub.openCompact(event) } label: {
                        HStack(spacing: 10) {
                            Image(row.iconName).renderingMode(.original).resizable()
                                .scaledToFit().frame(width: 23, height: 23)
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 5) {
                                    Text(row.agent).foregroundColor(.white)
                                    Text(event.waiting ? row.statusTitle : "任务完成")
                                        .foregroundColor(color)
                                }.font(.system(size: 13, weight: .semibold))
                                let hint = openError.isEmpty ? (row.nativeHint ?? "") : openError
                                Text(hint.isEmpty ? row.conversationTitle : hint)
                                    .foregroundColor(hint.isEmpty ? .dim : .honey)
                                    .lineLimit(1).truncationMode(.middle)
                                    .font(.system(size: 12))
                            }
                            Spacer(minLength: 0)
                        }.contentShape(Rectangle())
                    }.buttonStyle(.plain).help("打开此会话")
                    if row.canOpenOriginal && !hub.snapshot.demo {
                        Button("回原会话") {
                            guard hub.compact == event else { return }
                            openError = hub.openOriginal(row) ? "" : hub.message
                        }.buttonStyle(Chip(fg: .sky)).fixedSize()
                    }
                    Tool(system: "xmark", text: "关闭提醒") { hub.closeCompact(event) }
                }
                .padding(.leading, 14).padding(.trailing, 8)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Color.shell, in: surface)
                .overlay(surface.strokeBorder(color.opacity(0.34), lineWidth: 1))
                .environment(\.colorScheme, .dark)
                .onHover { hovering = $0 }
                .task(id: hovering) {
                    guard !hovering else { return }
                    do { try await Task.sleep(nanoseconds: 7_000_000_000) } catch { return }
                    if !Task.isCancelled { hub.closeCompact(event) }
                }
            }
        }
    }
}
