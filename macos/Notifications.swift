import UserNotifications
import AppKit
import SwiftUI

/// A live alert starts the animation once. Re-layout, history updates and
/// remounting the strip all refer to the original monotonic start time.
struct NoticePulse: Equatable {
    let seq: UInt64
    let effect: String
    let start: UInt64
    let sustained: Bool
    var duration: UInt64 { effect == "bounce" ? 550_000_000 : 3_000_000_000 }

    init?(seq: UInt64, effect: String, policy: MotionPolicy,
          pendingWhileCollapsed: Bool = false, start: UInt64 = DispatchTime.now().uptimeNanoseconds) {
        guard policy == .normal, effect == "bounce" || effect == "breathe" else { return nil }
        self.seq = seq
        self.effect = effect
        self.start = start
        sustained = pendingWhileCollapsed && effect == "breathe"
    }

    struct Sample: Equatable {
        var lift: CGFloat = 0
        var glow: Double = 0
    }

    func sample(at now: UInt64) -> Sample {
        guard now >= start, sustained || now - start < duration else { return Sample() }
        let t = Double(now - start) / 1_000_000_000
        if effect == "bounce" {
            // Single damped impulse, response 0.30 s and damping 0.65.
            // Evaluate by elapsed time to avoid queued frames after a stall.
            let phase = 2 * Double.pi / 0.30 * t
            let amount = 2.1 * exp(-0.65 * phase) * sin(sqrt(1 - 0.65 * 0.65) * phase)
            return Sample(lift: CGFloat(4 * amount), glow: min(1, abs(amount)))
        }
        return Sample(glow: 0.725 - 0.275 * cos(2 * .pi * t))
    }
}

/// Layer 4 unclipped bottom-right badge: `2pt` `#050507` cutout border, `STATE_PALETTE`
/// fill, and strictly zero drop shadow.
struct MeterBadge: View {
    let count: Int
    let waiting, numbers: Bool
    let pulse: NoticePulse?
    var state: AgentVisualState? = nil
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var paletteColors: (bg: Color, fg: Color) {
        let effective = state ?? (waiting ? .pending : .done)
        switch effective {
        case .highRisk: return (Color(rgb: 0xEF4444), .white)
        case .pending:  return (Color(rgb: 0xF59E0B), Color(rgb: 0x120A00))
        case .thinking: return (Color(rgb: 0x6E8BFF), .white)
        case .running:  return (Color(rgb: 0x38BDF8), Color(rgb: 0x05263A))
        case .dialogue: return (Color(rgb: 0xA78BFA), .white)
        case .done:     return (Color(rgb: 0x10B981), .white)
        case .error:    return (Color(rgb: 0xF87171), Color(rgb: 0x1C0606))
        case .stardust: return (Color(rgb: 0xC4B5FD), Color(rgb: 0x1E1B4B))
        case .idle:     return (waiting ? Color(rgb: 0xF59E0B) : Color(rgb: 0x10B981),
                                waiting ? Color(rgb: 0x120A00) : .white)
        }
    }

    private func symbol(_ sample: NoticePulse.Sample) -> some View {
        let colors = paletteColors
        let label = !numbers ? "" : (state == .highRisk && count <= 1 ? "!" : (count > 99 ? "99+" : String(count)))
        return Text(label)
            .font(.system(size: 9, weight: .heavy, design: .monospaced)).monospacedDigit()
            .foregroundColor(colors.fg).padding(.horizontal, numbers ? 3.5 : 0)
            .frame(minWidth: numbers ? 16 : 11, minHeight: numbers ? 16 : 11)
            .background(colors.bg, in: Capsule())
            .overlay(Capsule().strokeBorder(Color(rgb: 0x050507), lineWidth: 2))
            .offset(y: -min(sample.lift, 2)).allowsHitTesting(false)
    }
    var body: some View {
        if let pulse, !reduceMotion {
            TimelineView(.animation(minimumInterval: pulse.effect == "bounce" ? 1.0 / 60 : 1.0 / 24)) { _ in
                symbol(pulse.sample(at: DispatchTime.now().uptimeNanoseconds))
            }
        } else { symbol(.init()) }
    }
}

@MainActor
struct DisplayChoices: View {
    @ObservedObject var hub: HubState
    var section = -1
    private func field(_ key: String) -> Binding<Int> {
        Binding(get: { hub.option(key) }, set: { index in
            _ = hub.perform("displaySettings", [key: index])
        })
    }
    private func picker(_ title: String, _ key: String, _ labels: [String]) -> some View {
        SettingSegments(title: title, selection: field(key),
                        options: labels.indices.map { ($0, labels[$0]) }, theme: hub.theme)
    }
    private func adjust(_ title: String, _ key: HUDAdjustment, _ unit: String) -> some View {
        let current = hub.adjustment(key)
        let selected = Binding<Double>(get: { Double(hub.adjustment(key)) },
                                       set: { hub.setAdjustments([key: Int($0.rounded())]) })
        let label = key == .dismiss && current == 0 ? "手动" : "\(current) \(unit)"
        return SettingSlider(title: title, value: selected, limits: key.limits,
                             step: key.step, readout: label)
    }
    var body: some View {
        VStack(alignment: .leading,spacing: 10) {
            if section <= 0 {
                adjust("光晕大小", .radius, "pt")
                    .disabled(hub.option("breath_when") == 0)
                Divider()
                SettingSegments(title: "悬浮位置", selection: Binding(get: { hub.placement }, set: { side in
                    if let choose = hub.choosePlacement { choose(side) } else { hub.setPlacement(side) }
                }), options: Placement.allCases.map { ($0, $0.rawValue) }, theme: hub.theme,
                   symbols: ["rectangle.topthird.inset.filled", "arrow.up.and.down.and.arrow.left.and.right",
                             "rectangle.lefthalf.inset.filled", "rectangle.righthalf.inset.filled",
                             "rectangle.bottomthird.inset.filled"])
                    .help("拖动图标到屏幕边缘可自动吸附。支持刘海、顶部悬浮、自由悬浮、左右及底部停靠。")
                SettingSegments(title: "顶部外形", selection: field("notch"),
                                options: [(0, "胶囊"), (1, "刘海")], theme: hub.theme,
                                symbols: ["capsule.fill", "rectangle.tophalf.inset.filled"])
                picker("呼吸效果", "breath_when", ["关闭", "待处理", "运行中", "两者"])
                Divider()
                SettingSwitch(title: "在 Dock 显示 AgentHub", isOn: Binding(
                    get: { hub.showInDock }, set: { hub.setDockVisible($0) }
                )).help("关闭后仍可点击菜单栏中的水獭图标。")
            }
            if section == 4 {
                adjust("悬停展开", .enter, "ms")
                adjust("移出收起", .leave, "ms")
                adjust("完成后收起", .dismiss, "秒")
            }
            if section < 0 || section == 2 {
            picker("桌宠角色", "character", ["水獭","大肥鱼","小码","橘团","双星"])
            picker("桌宠动作", "action", ["跟随任务","打字","巡视","忙碌"])
            }
            if section < 0 || section == 1 {
            SettingSwitch(title: "系统通知中心", isOn: Binding(get: { hub.option("system") == 1 }, set: { enabled in
                if !enabled || hub.snapshot.demo {
                    field("system").wrappedValue = enabled ? 1 : 0
                } else {
                    UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) { allowed, _ in
                        DispatchQueue.main.async {
                            if allowed { _ = hub.perform("displaySettings", ["system": 1]) }
                            else { hub.message = "请在系统设置的通知中允许 AgentHub 发出提醒。" }
                        }
                    }
                }
            }))
            }
        }
        .padding(section == 0 || section == 4 ? 0 : 12)
        .background(section == 0 || section == 4 ? Color.clear : Color.card, in: RoundedRectangle(cornerRadius: 14))
    }
}

// Keep conversation text and request identifiers out of Notification Center.
@MainActor
final class SystemNotices: NSObject, UNUserNotificationCenterDelegate {
    weak var hub: HubState?
    private var routes: [String: HubAlert] = [:]
    func deliver(_ event: HubAlert, _ agent: String) {
        let content = UNMutableNotificationContent()
        content.title = agent
        content.body = event.waiting ? "有一项提问或审批等待处理" : "本轮任务已完成"
        let id = UUID().uuidString
        if routes.count >= 64, let first = routes.min(by: { $0.value.seq < $1.value.seq })?.key {
            routes.removeValue(forKey: first)
        }
        routes[id] = event
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil), withCompletionHandler: nil)
    }
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler complete: @escaping (UNNotificationPresentationOptions) -> Void) {
        complete([.banner, .list])
    }
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler complete: @escaping () -> Void) {
        let id = response.notification.request.identifier
        DispatchQueue.main.async { [weak self] in
            defer { complete() }
            guard let self, let hub = self.hub else { return }
            if let event = self.routes.removeValue(forKey: id), let row = event.resolve(hub.snapshot) {
                hub.openSession(row)
            } else { hub.openList(nil) }
        }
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
        return "仅在待回复、待审批或任务完成时提醒。关闭对话框和轻提醒后，可点击智能体图标查看。"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Label("通知与声音", systemImage: "bell")
                    .font(.headline)
                Spacer()
                Toggle("专注模式", isOn: $hub.muted).fixedSize()
            }
            .help(behavior)
            VStack(alignment: .leading, spacing: 9) {
                Picker("角标动效", selection: Binding(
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
            Toggle("显示角标数字", isOn: option("showCounts", \.showCounts))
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
    @AppStorage("cardAlpha") private var cardAlpha = 1.0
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
                            AgentLogo(agent: row.agent, side: 23)
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 5) {
                                    Text(row.agent).foregroundColor(hub.theme.ink)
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
                .background(HubSurface(theme: hub.theme, accent: IslandActivity.accent(row.agent)))
                .clipShape(surface)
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
