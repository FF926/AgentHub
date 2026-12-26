import AppKit
import SwiftUI

/// Exercise the shipping SwiftUI hierarchies using only the in-memory demo.
/// Both architectures perform layout. CI captures pixels on Apple Silicon.
@MainActor
enum ScreenChecks {
    private static func capture<V: View>(_ view: V, size: CGSize, in panel: FloatingPanel, name: String) throws {
        let fail = HubClient.Failure(message: "原生界面布局或截图异常 " + name)
        let host = HUDHost(rootView: view)
        host.usePanelGeometry()
        panel.appearance = NSAppearance(named: .darkAqua)
        panel.contentView = host
        panel.setContentSize(size)
        host.layoutSubtreeIfNeeded()
        guard host.bounds.size == size else { throw fail }
        guard FeedbackChecks.useSnapshot,
              let preview = ProcessInfo.processInfo.environment["AGENTHUB_NOTCH_PREVIEW"] else { return }
        // The production interaction guard temporarily disables approval.
        let settled = name == "03-approval" || name == "04-question"
        RunLoop.current.run(until: Date(timeIntervalSinceNow: settled ? 0.55 : 0.14))
        host.layoutSubtreeIfNeeded()
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { throw fail }
        host.cacheDisplay(in: host.bounds, to: rep)
        guard let bytes = rep.representation(using: .png, properties: [:]), bytes.count > 1024 else { throw fail }
        let path = URL(fileURLWithPath: preview).deletingLastPathComponent()
            .appendingPathComponent("agenthub-mac-" + name + ".png")
        try bytes.write(to: path, options: .atomic)
    }

    static func card(_ hub: HubState, in panel: FloatingPanel, name: String) throws {
        let size = hub.preferredPanelSize
        hub.panelWidth = size.width
        hub.cardHeight = size.height
        try capture(HUD(hub: hub), size: size, in: panel, name: name)
    }

    static func run(_ snapshot: Snapshot, question: Session, approval: Session, in panel: FloatingPanel,
                    notice: HubState, event: HubAlert) throws {
        guard snapshot.demo, snapshot.pet != nil, question.interactive, approval.interactive else {
            throw HubClient.Failure(message: "演示数据缺少桌宠或可操作的请求。")
        }
        let demo = HubState(muted: false)
        demo.receive(snapshot, alert: false)
        defer { panel.appearance = nil }
        let pages: [(String, Page)] = [("01-list", .list), ("03-approval", .interaction(approval.key)),
                                       ("04-question", .interaction(question.key)), ("06-usage", .usage),
                                       ("07-start", .start)]
        for (name, page) in pages {
            demo.open(page)
            try card(demo, in: panel, name: name)
        }
        demo.collapse()
        demo.rimMotionAllowed = true
        for (index, name) in [(3, "08-pet"), (0, "09-settings"), (1, "12-motion")] {
            demo.settingsSection = index
            try capture(SettingsPane(hub: demo), size: CGSize(width: 970, height: 640), in: panel, name: name)
        }
        try capture(NoticeView(hub: notice, event: event), size: CGSize(width: 365, height: 108),
                    in: panel, name: "10-notice")
        let compact = demo.placement.vertical ? StripMetrics.verticalSize : StripMetrics.horizontalSize
        try capture(HUD(hub: demo), size: compact, in: panel, name: "11-compact")
        demo.open(.interaction(question.key))
        let flow = demo.rimController
        guard flow.active, flow.mode == .expand, flow.state == .question else {
            throw HubClient.Failure(message: "原生问答界面未触发同色流光。")
        }
        // Prime the open card midway through the same path used on screen.
        flow.stop()
        flow.trigger(.expand, startProgress: 0.32)
        try card(demo, in: panel, name: "13-question-rim")
        flow.stop()
        print("AgentHub macOS checked all 11 native surfaces, motion controls and question rim")
    }
}
