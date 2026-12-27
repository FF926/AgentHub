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
        return (effective.palette.color, .onAccent)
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
    let section: Int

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

    // The two top forms share a dock. Keep the last top shape when docking
    // elsewhere, so returning via the menu or dragging restores it.
    private let positions: [(place: Placement, notch: Int?, label: String)] = [
        (.top, 1, "刘海"), (.top, 0, "顶部"), (.floating, nil, "自由"),
        (.left, nil, "左侧"), (.right, nil, "右侧"), (.bottom, nil, "底部")
    ]

    private var position: Binding<Int> {
        Binding(get: {
            positions.firstIndex {
                $0.place == hub.placement && ($0.notch == nil || $0.notch == hub.option("notch"))
            } ?? 1
        }, set: { index in
            guard positions.indices.contains(index) else { return }
            let choice = positions[index]
            if let notch = choice.notch, notch != hub.option("notch"),
               !hub.perform("displaySettings", ["notch": notch]) { return }
            if let choose = hub.choosePlacement { choose(choice.place) }
            else { hub.setPlacement(choice.place) }
        })
    }

    private var systemNotifications: Binding<Bool> {
        Binding(get: { hub.option("system") == 1 }, set: { enabled in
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
        })
    }

    var body: some View {
        switch section {
        case 0:
            SettingSegments(title: "悬浮位置", selection: position,
                            options: positions.indices.map { ($0, positions[$0].label) }, theme: hub.theme)
                .help("拖动悬浮条可自由定位，拖到屏幕边缘可自动吸附。")
                .settingRow(height: 48)
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("显示器")
                    Text("拖动悬浮条到其他显示器即可切换。")
                        .font(.system(size: 11)).foregroundColor(.muted)
                }
                Spacer()
                Text("自动").foregroundColor(.dim)
            }.settingRow(height: 54)
        case 1:
            SettingSwitch(title: "系统通知中心", isOn: systemNotifications)
        case 2:
            VStack(alignment: .leading, spacing: 10) {
                picker("桌宠角色", "character", ["水獭", "大肥鱼", "小码", "橘团", "双星"])
                picker("桌宠动作", "action", ["跟随任务", "打字", "巡视", "忙碌"])
            }
            .padding(12).background(hub.theme.settingsFill, in: RoundedRectangle(cornerRadius: 11))
        case 3:
            picker("呼吸效果", "breath_when", ["关闭", "待处理", "运行中", "两者"])
                .settingRow(height: 46)
            adjust("光晕大小", .radius, "pt")
                .disabled(hub.option("breath_when") == 0).settingRow()
        case 4:
            adjust("悬停展开", .enter, "ms").settingRow(first: true)
            adjust("移出收起", .leave, "ms").settingRow()
            adjust("完成后收起", .dismiss, "秒").settingRow()
        default:
            EmptyView()
        }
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
        hub.muted ? "仅保留待办和未读标记，关闭后不补发通知。" : "开启后暂停自动展开、提示音和轻提醒。"
    }

    private var effect: Binding<String> {
        Binding(get: { hub.snapshot.options.effect },
                set: { _ = hub.perform("notificationSettings", ["effect": $0]) })
    }

    var body: some View {
        SettingsGroup(hub.theme) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("专注模式")
                    Text(behavior).font(.system(size: 11)).foregroundColor(.muted)
                }
                Spacer()
                Toggle("专注模式", isOn: $hub.muted).labelsHidden().controlSize(.small)
            }.settingRow(first: true, height: 54)
            DisplayChoices(hub: hub, section: 1).disabled(hub.muted).settingRow()
            SettingSwitch(title: "播放提示音", isOn: option("sound", \.sound))
                .disabled(hub.muted).settingRow()
        }
        SettingsGroup(hub.theme) {
            SettingSwitch(title: "自动展开悬浮窗", isOn: option("popup", \.popup))
                .settingRow(first: true)
            SettingSwitch(title: "待审批或待回答时展开", isOn: option("popupWaiting", \.popupWaiting))
                .padding(.leading, 16).disabled(!hub.snapshot.options.popup).settingRow()
            SettingSwitch(title: "任务完成时展开", isOn: option("popupDone", \.popupDone))
                .padding(.leading, 16).disabled(!hub.snapshot.options.popup).settingRow()
            SettingSwitch(title: "未自动展开时显示角落轻提醒", isOn: option("banner", \.banner))
                .settingRow()
        }.disabled(hub.muted)
        SettingsGroup(hub.theme) {
            SettingSegments(title: "角标动效", selection: effect,
                            options: [("off", "关闭"), ("bounce", "跳动"), ("breathe", "呼吸")], theme: hub.theme)
                .disabled(hub.muted).settingRow(first: true, height: 46)
            SettingSwitch(title: "灵动岛显示任务状态和进度", isOn: option("island", \.island)).settingRow()
            SettingSwitch(title: "显示角标数字", isOn: option("showCounts", \.showCounts)).settingRow()
            SettingSwitch(title: "显示悬浮条用量数字", isOn: option("showUsage", \.showUsage)).settingRow()
        }
        if hub.snapshot.demo {
            Text("演示中的通知设置仅供预览。").font(.callout).foregroundColor(.honey)
        }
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
        let color: Color = event.resolve(hub.snapshot).map { hub.visualState(for: $0).palette.color } ?? .dim
        let surface = RoundedRectangle(cornerRadius: 13, style: .continuous)
        return Group {
            if let row = event.resolve(hub.snapshot) {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 7) {
                        AgentLogo(agent: row.agent, side: 16)
                        Text(row.agent).foregroundColor(hub.theme.ink)
                            .font(.system(size: 12, weight: .semibold)).lineLimit(1)
                        SessionStatus(item: row, state: hub.visualState(for: row))
                        Spacer(minLength: 0)
                        Tool(system: "xmark", text: "关闭提醒", borderless: true) { hub.closeCompact(event) }
                    }
                    let hint = openError.isEmpty ? (row.nativeHint ?? "") : openError
                    Button { hub.openCompact(event) } label: {
                        Text(hint.isEmpty ? row.conversationTitle : hint)
                            .font(.system(size: 12)).foregroundColor(hint.isEmpty ? hub.theme.ink : .honey)
                            .lineLimit(1).truncationMode(.middle)
                            .frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                    }.buttonStyle(.plain).help("打开此会话")
                    HStack(spacing: 6) {
                        Text(row.project.isEmpty ? "#" + row.threadTag : row.project)
                            .font(.system(size: 10.5, design: .monospaced)).foregroundColor(.muted)
                            .lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: 0)
                        if row.canOpenOriginal && !hub.snapshot.demo {
                            Button("↗ 回到原会话") {
                                guard hub.compact == event else { return }
                                openError = hub.openOriginal(row) ? "" : hub.message
                            }.buttonStyle(Chip()).fixedSize()
                        }
                        Button("打开会话") { hub.openCompact(event) }
                            .buttonStyle(Chip(fg: .white, bg: .actionBlue)).fixedSize()
                    }
                }
                .padding(.leading, 16).padding(.trailing, 12)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(HubSurface(theme: hub.theme, accent: IslandActivity.accent(row.agent)))
                .overlay(alignment: .leading) { Rectangle().fill(color).frame(width: 4) }
                .environment(\.materialAlpha, cardAlpha)
                .clipShape(surface)
                .overlay(surface.strokeBorder(color.opacity(hovering ? 0.60 : 0.23)))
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
