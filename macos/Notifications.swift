import AppKit
import SwiftUI

/// A new live alert gets a short animation. Re-layout, history updates and
/// remounting the strip all refer to the original monotonic start time.
struct NoticePulse: Equatable {
    static let duration: UInt64 = 3_000_000_000
    let seq: UInt64
    let effect: String
    let start: UInt64

    init?(seq: UInt64, effect: String, policy: MotionPolicy,
          start: UInt64 = DispatchTime.now().uptimeNanoseconds) {
        guard policy == .normal, effect == "bounce" || effect == "breathe" else { return nil }
        self.seq = seq
        self.effect = effect
        self.start = start
    }

    struct Sample: Equatable {
        var lift: CGFloat = 0
        var glow: Double = 0
    }

    func sample(at now: UInt64) -> Sample {
        guard now >= start, now - start < Self.duration else { return Sample() }
        let t = Double(now - start) / Double(Self.duration)
        if effect == "bounce" {
            // Three small double jumps, with a pause between each pair.
            let phase = (t * 3).truncatingRemainder(dividingBy: 1)
            if phase >= 0.64 { return Sample() }
            let height = sin(.pi * phase / 0.32)
            let amount = height * height * (phase < 0.32 ? 1.0 : 0.48)
            return Sample(lift: CGFloat(3.5 * amount), glow: amount)
        }
        return Sample(glow: 0.5 - 0.5 * cos(4 * .pi * t))
    }
}

/// Animate only the symbol and its highlight. The surrounding circle, count,
/// hit target, drag surface and panel geometry stay fixed and opaque.
struct NoticeGlyph: View {
    let pulse: NoticePulse?
    let tint: Color
    let hovering: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func symbol(_ sample: NoticePulse.Sample) -> some View {
        Image(systemName: "bubble.left")
            .font(.system(size: 17, weight: .medium))
            .foregroundColor(hovering ? .running : .white)
            .offset(y: -sample.lift)
            .frame(width: 37, height: 37)
            .background(Circle().fill(tint.opacity(sample.glow * 0.30)))
            .background(hovering ? Color.card : .shell, in: Circle())
            .overlay(Circle().strokeBorder(Color.white.opacity(0.11)))
            .overlay(Circle().strokeBorder(tint.opacity(sample.glow * 0.95), lineWidth: 1.6))
    }

    var body: some View {
        if let pulse, !reduceMotion {
            TimelineView(.animation(minimumInterval: 1.0 / 30.0)) { _ in
                symbol(pulse.sample(at: DispatchTime.now().uptimeNanoseconds))
            }
        } else { symbol(.init()) }
    }
}

@MainActor
struct NoticePreferences: View {
    @ObservedObject var hub: HubState

    private func option(_ field: String, _ key: KeyPath<NotificationOptions, Bool>) -> Binding<Bool> {
        Binding(get: { hub.snapshot.options[keyPath: key] },
                set: { _ = hub.perform("notificationSettings", [field: $0]) })
    }

    private var behavior: String {
        if hub.muted { return "专注模式已开启。只保留待答和未读标记，关闭时不补播通知。" }
        return "仅在待回复、待审批或任务完成时提醒。关闭对话框和轻提醒后，可点击消息气泡查看。"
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
                Picker("消息动效", selection: Binding(
                    get: { hub.snapshot.options.effect },
                    set: { _ = hub.perform("notificationSettings", ["effect": $0]) }
                )) {
                    Text("关闭").tag("off")
                    Text("跳动").tag("bounce")
                    Text("呼吸").tag("breathe")
                }.pickerStyle(.segmented)
                Toggle("播放提示音", isOn: option("sound", \.sound))
                Toggle("自动弹出对话框", isOn: option("popup", \.popup))
                HStack(spacing: 16) {
                    Toggle("待回复或待审批", isOn: option("popupWaiting", \.popupWaiting))
                    Toggle("任务完成", isOn: option("popupDone", \.popupDone))
                }.padding(.leading, 21).disabled(!hub.snapshot.options.popup)
                Toggle("未自动展开时显示角落轻提醒", isOn: option("banner", \.banner))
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
