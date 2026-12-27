import AppKit
import SwiftUI

/// Exercise the shipping SwiftUI hierarchies using only the in-memory demo.
/// Both architectures perform layout. CI captures pixels on Apple Silicon.
@MainActor
enum ScreenChecks {
    @discardableResult
    private static func capture<V: View>(_ view: V, size: CGSize, in panel: FloatingPanel, name: String,
                                         camera: CGRect? = nil) throws -> NSBitmapImageRep? {
        let fail = HubClient.Failure(message: "原生界面布局或截图异常 " + name)
        let host = HUDHost(rootView: view)
        host.usePanelGeometry()
        panel.appearance = NSAppearance(named: .darkAqua)
        panel.contentView = host
        panel.setContentSize(size)
        host.layoutSubtreeIfNeeded()
        guard host.bounds.size == size else { throw fail }
        return try snapshotView(host, name: name, camera: camera)
    }

    @discardableResult
    static func snapshotView(_ host: NSView, name: String, camera: CGRect? = nil) throws -> NSBitmapImageRep? {
        let fail = HubClient.Failure(message: "原生窗口截图异常 " + name)
        let size = host.bounds.size
        guard FeedbackChecks.useSnapshot,
              let preview = ProcessInfo.processInfo.environment["AGENTHUB_NOTCH_PREVIEW"] else { return nil }
        // The production interaction guard temporarily disables approval.
        let settled = name.contains("approval") || name.contains("question")
        let sample = name.hasPrefix("dial-camera-")
        let delay = sample ? 0.03 : (settled ? 0.55 : 0.14)
        RunLoop.current.run(until: Date(timeIntervalSinceNow: delay))
        host.layoutSubtreeIfNeeded()
        guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { throw fail }
        host.cacheDisplay(in: host.bounds, to: rep)
        let runningStrip = camera != nil && name.contains("-camera-")
        guard let bytes = rep.representation(using: .png, properties: [:]),
              bytes.count > (runningStrip || name == "36-idle-quota" ? 256 : 1024) else { throw fail }
        let path = URL(fileURLWithPath: preview).deletingLastPathComponent()
            .appendingPathComponent("agenthub-mac-" + name + ".png")
        try bytes.write(to: path, options: .atomic)
        if runningStrip, let camera {
            // Capture only the isolated demo strip. Count real glyph/ring
            // pixels and reject a cropped circle or ink in the camera gap.
            let scale = CGFloat(rep.pixelsWide) / size.width
            var left = 0, right = 0
            for y in 0..<rep.pixelsHigh {
                for x in 0..<rep.pixelsWide {
                    guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                          c.alphaComponent > 0.5, max(c.redComponent, c.greenComponent, c.blueComponent) > 0.36
                    else { continue }
                    guard y > 0, y < rep.pixelsHigh - 1 else {
                        throw HubClient.Failure(message: "运行环触及刘海上下边界 " + name)
                    }
                    let position = (CGFloat(x) + 0.5) / scale
                    if position < camera.minX { left += 1 }
                    else if position >= camera.maxX { right += 1 }
                    else { throw HubClient.Failure(message: "运行环进入摄像头留白 " + name) }
                }
            }
            let single = name == "25-camera-active" || sample
            guard left > 10, (single ? right == 0 : right > 10) else { throw fail }
            if !sample { print("AgentHub macOS running dial clearance", name, left, right) }
        }
        if name == "02-detail" || name.contains("-chat-") {
            // Same short reply, avatar modes and empty hints. Text should
            // start at the leading inset, above the 30 pt action row. A
            // legacy scrollbar must not paint over the right inset.
            let scale = CGFloat(rep.pixelsWide) / size.width
            func green(_ x: CGFloat, _ y: CGFloat) -> CGFloat {
                rep.colorAt(x: Int(x * scale), y: Int(y * scale))?.usingColorSpace(.sRGB)?.greenComponent ?? 0
            }
            var leadingInk = false
            let margin: CGFloat = size.width >= 600 ? 24 : 17
            for y in 60...79 {
                let row = size.height - CGFloat(y)
                if (14...27).contains(where: { green(margin + CGFloat($0), row) > 0.36 }) { leadingInk = true }
                let fill = green(size.width - margin - 85, row)
                if abs(green(size.width - margin - 16, row) - fill) > 0.04 {
                    throw HubClient.Failure(message: "回复框有多余滚动槽 " + name)
                }
            }
            guard leadingInk else { throw HubClient.Failure(message: "回复或提示未左对齐 " + name) }
            print("AgentHub macOS reply alignment and background", name)
        }
        let joined = name.contains("-notch-")
        if joined {
            let scale = CGFloat(rep.pixelsWide) / size.width
            // Sample both wings outside the compact bar, from the display
            // edge through the camera's 37 pt inset into the actual body.
            for fraction: CGFloat in [0.16, 0.5, 0.84] {
                let x = Int(CGFloat(rep.pixelsWide) * fraction)
                for y in 0..<Int(46 * scale) {
                    guard let alpha = rep.colorAt(x: x, y: y)?.alphaComponent, alpha > 0.94 else { throw fail }
                }
            }
            guard let camera, camera.minX > 15, camera.maxX < size.width - 15 else { throw fail }
            if name == "15-notch-list" || name == "28-notch-detail" {
                let edge = TopBand.shoulder(camera.height) + 5
                for x in [edge, size.width - edge] {
                    for y in [camera.height - 2, camera.height + 3] {
                        guard let c = rep.colorAt(x: Int(x * scale), y: Int(y * scale))?.usingColorSpace(.sRGB),
                              c.alphaComponent > 0.99, max(c.redComponent, c.greenComponent, c.blueComponent) < 0.008 else {
                            throw HubClient.Failure(message: "刘海和窗口底色不一致 " + name)
                        }
                    }
                }
            }
            // Exclude the rim and sample the full interior of the camera band.
            // The shell is black here even with transparent panels enabled.
            var left = 0, right = 0, center = 0
            for y in Int(5 * scale)..<Int((camera.height - 5) * scale) {
                for x in Int(15 * scale)..<Int((size.width - 15) * scale) {
                    guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                          max(c.redComponent, c.greenComponent, c.blueComponent) > 0.36 else { continue }
                    let position = CGFloat(x) / scale
                    if position < camera.minX { left += 1 }
                    else if position > camera.maxX { right += 1 }
                    else { center += 1 }
                }
            }
            guard min(left, right) > 30, center == 0 else {
                throw HubClient.Failure(message: "刘海两侧信息或摄像头留白异常 \(name) 左 \(left) 中 \(center) 右 \(right)")
            }
            print("AgentHub macOS notch readouts", name, left, center, right)
            print("AgentHub macOS notch join pixels", name, rep.pixelsWide, rep.pixelsHigh)
        }
        if name.hasSuffix("-question-rim") || name == "04-question" {
            // At half travel both filaments are on the vertical edges.
            let band = max(3, Int(4 * CGFloat(rep.pixelsWide) / size.width))
            func litRows(_ start: Int) -> Int {
                var count = 0
                for y in (rep.pixelsHigh / 5)..<(4 * rep.pixelsHigh / 5) {
                    for x in start..<(start + band) {
                        guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                        if c.alphaComponent > 0.4 && c.blueComponent > 0.5 && c.greenComponent > 0.4 {
                            count += 1
                            break
                        }
                    }
                }
                return count
            }
            let ear = joined ? Int(TopBand.shoulder(37) * CGFloat(rep.pixelsWide) / size.width) : 0
            let left = litRows(ear), right = litRows(rep.pixelsWide - band - ear)
            print("AgentHub rim pixels", name, left, right)
            if name.hasSuffix("-question-rim") {
                guard min(left, right) > 40 else { throw fail }
            } else {
                guard max(left, right) == 0 else { throw fail }
            }
        }
        return rep
    }

    static func card(_ hub: HubState, in panel: FloatingPanel, name: String,
                     storage: UserDefaults = .standard) throws {
        let size = hub.preferredPanelSize
        hub.panelWidth = size.width
        hub.cardHeight = size.height
        try capture(HUD(hub: hub).defaultAppStorage(storage), size: size, in: panel, name: name)
    }

    private static func checkControls(in panel: FloatingPanel) throws {
        func controls(_ focus: ControlActiveState) -> some View {
            HStack(spacing: 10) {
                HubSegments(title: "会话筛选", selection: .constant(0),
                            options: [(1, "待处理"), (2, "活跃"), (0, "全部 (1)")])
                    .frame(width: 186)
                HubSegments(title: "会话分组", selection: .constant(true),
                            options: [(false, "按智能体"), (true, "状态优先")])
                    .frame(width: 144)
            }.environment(\.controlActiveState, focus)
        }
        let view = VStack(spacing: 8) {
            controls(.key)
            controls(.inactive)
        }.padding(12).background(Color.black)
        let size = CGSize(width: 364, height: 88)
        guard let rep = try capture(view, size: size, in: panel, name: "34-controls-focus") else { return }
        let scale = CGFloat(rep.pixelsWide) / size.width
        // Both thumbs must retain the same neutral fill through a focus change.
        for x: CGFloat in [141, 286] {
            for y: CGFloat in [26, 62] {
                guard let c = rep.colorAt(x: Int(x * scale), y: Int(y * scale))?.usingColorSpace(.sRGB),
                      (0.075...0.18).contains(c.redComponent), abs(c.redComponent - c.blueComponent) < 0.085 else {
                    throw HubClient.Failure(message: "分段控件失焦或选中底色异常")
                }
            }
        }
    }

    /// Check actual ink in each button, including the label beyond the dial.
    /// Window bounds alone would miss a centred or clipped row of buttons.
    private static func checkButtons(_ pixels: NSBitmapImageRep, strip: StripMetrics, form: ShellForm) throws {
        let fail = HubClient.Failure(message: "额度按钮或读数被悬浮条裁切 \(form)。")
        let vertical = form.isVertical
        let size = strip.size(for: form)
        let scale = CGFloat(pixels.pixelsWide) / size.width
        func ink(_ start: CGFloat, length: CGFloat) -> Int {
            var count = 0
            let extent = vertical ? pixels.pixelsWide : pixels.pixelsHigh
            for step in Int(start * scale)..<Int((start + length) * scale) {
                for across in 0..<extent {
                    let x = vertical ? across : step, y = vertical ? step : across
                    if let c = pixels.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                       c.alphaComponent > 0.4, max(c.redComponent, c.greenComponent, c.blueComponent) > 0.30 {
                        count += 1
                    }
                }
            }
            return count
        }
        var start = StripMetrics.inset + form.shoulder
        for item in strip.slots {
            let extra = item.extraLength(vertical: vertical)
            guard ink(start, length: StripMetrics.dial) > 15,
                  extra > 0, ink(start + StripMetrics.dial, length: extra) > 4 else { throw fail }
            start += StripMetrics.dial + extra + StripMetrics.spacing(vertical: vertical)
        }
    }

    private static func checkIdleMeters(on screen: CGRect, in panel: FloatingPanel) throws {
        let read = try IslandChecks.session("Codex", "done")
        let snapshot = Snapshot(sessions: [read], notice: "", revision: 2, demo: true, watching: false,
                                providers: [AgentInfo(agent: "Codex", quota: 63),
                                            AgentInfo(agent: "Claude Code", quota: 81, weekly: 12)])
        let task = HubState(muted: false, placement: .top)
        task.receive(snapshot, alert: false)
        task.rimController.stop()
        let band = TopBand(frame: screen, safeTop: 37, leftWidth: 656, rightWidth: 656,
                           meters: task.strip.notchWidths)
        task.topBand = band
        let camera = CGRect(x: band.leftWing, y: 0, width: band.gap, height: band.height)
        try capture(Bar(hub: task), size: CGSize(width: band.width, height: band.height),
                    in: panel, name: "32-camera-quota", camera: camera)
        task.open(.list)
        try joinedCard(task, on: screen, band: band, in: panel, name: "37-notch-quota")
        let right = HubState(muted: false, placement: .right)
        right.receive(snapshot, alert: false)
        right.rimController.stop()
        try capture(Bar(hub: right), size: right.strip.size(for: .right), in: panel, name: "35-quota")
        let empty = HubState(muted: false, placement: .right)
        try capture(Bar(hub: empty), size: empty.strip.size(for: .right), in: panel, name: "36-idle-quota")
        var labels = snapshot
        labels.notifications = NotificationOptions()
        labels.notifications?.showUsage = true
        labels.providers?.append(AgentInfo(agent: "Antigravity", quotaAmount: 12345))
        let labelled = StripMetrics(labels)
        let wide = TopBand(frame: screen, safeTop: 37, leftWidth: 656, rightWidth: 656,
                           meters: labelled.notchWidths)
        let top = HubState(muted: false, placement: .top)
        top.receive(labels, alert: false)
        top.topBand = wide
        let gap = CGRect(x: wide.leftWing, y: 0, width: wide.gap, height: wide.height)
        try capture(Bar(hub: top), size: CGSize(width: wide.width, height: wide.height),
                    in: panel, name: "38-camera-labels", camera: gap)
        for (placement, name) in [(Placement.left, "39-left-labels"), (.bottom, "40-bottom-labels"),
                                  (.floating, "41-floating-labels"), (.top, "42-top-labels")] {
            let dock = HubState(muted: false, placement: placement)
            dock.receive(labels, alert: false)
            dock.rimController.stop()
            let layout = HUDLayout.docked(in: screen, form: dock.stripForm,
                                          center: CGPoint(x: screen.midX, y: screen.midY),
                                          strip: dock.strip, card: nil, scale: 2)
            let motion = PanelMotion()
            motion.present(layout, animated: false, at: 0) {}
            if let pixels = try capture(HUD(hub: dock, motion: motion), size: layout.bar.size, in: panel, name: name) {
                try checkButtons(pixels, strip: dock.strip, form: dock.stripForm)
            }
        }
        print("AgentHub macOS camera and side quota fallback, neutral selection and focus passed")
    }

    private static func checkNotch(_ demo: HubState, question: Session, approval: Session,
                                   in panel: FloatingPanel) throws {
        // Hosted Macs have no camera cutout. Pass MacBook display metrics
        // into the same layout and panel motion used by Windows.place().
        let screen = CGRect(x: 0, y: 0, width: 1512, height: 982)
        try checkControls(in: panel)
        try checkIdleMeters(on: screen, in: panel)
        let band = TopBand(frame: screen, safeTop: 37, leftWidth: 656, rightWidth: 656,
                           meters: demo.strip.notchWidths)
        demo.topBand = band
        defer { demo.topBand = nil; demo.collapse(); demo.rimController.stop() }
        demo.collapse()
        demo.rimController.stop()
        try capture(Bar(hub: demo), size: CGSize(width: band.width, height: band.height),
                    in: panel, name: "24-camera-strip")
        let active = try IslandChecks.session("Codex", "running")
        let sending = try IslandChecks.session("Codex", "done", fields: ["id": "sending", "liveActivity": "等待开始"])
        let done = try IslandChecks.session("ZCode", "done", fields: ["id": "done"])
        let samples: [(String, CGFloat, [Session])] = [
            ("25-camera-active", 32, [active, done]),
            ("30-camera-compact", 24, [active, sending, done]),
            ("31-camera-dual", 37, [active, sending, done])
        ]
        for (name, height, rows) in samples {
            let task = HubState(muted: false)
            task.receive(Snapshot(sessions: rows, notice: "", revision: 1, demo: true, watching: false), alert: false)
            task.rimMotionAllowed = true
            task.rimController.stop()
            let compact = TopBand(frame: screen, safeTop: height, leftWidth: 656, rightWidth: 656,
                                  meters: task.strip.notchWidths)
            task.topBand = compact
            let camera = CGRect(x: compact.leftWing, y: 0, width: compact.gap, height: compact.height)
            let size = CGSize(width: compact.width, height: compact.height)
            let bar = Bar(hub: task)
            try capture(bar.environment(\.dialSample, 0.65), size: size, in: panel, name: name, camera: camera)
            if name == "25-camera-active", FeedbackChecks.useSnapshot,
               ProcessInfo.processInfo.environment["AGENTHUB_NOTCH_PREVIEW"] != nil {
                // 52 native samples, 50 ms apart. Check clearance at every phase.
                // The brightest arc must pass through all four quadrants.
                var quadrants = Set<Int>()
                let cx = camera.minX - 17
                let cy = size.height / 2
                let radius = compact.slotScale(width: 34) * 12.3
                for i in 0..<52 {
                    let frame = String(format: "dial-camera-%02d", i)
                    let view = bar.environment(\.dialSample, Double(i) / 20)
                    guard let rep = try capture(view, size: size, in: panel, name: frame, camera: camera) else {
                        throw HubClient.Failure(message: "运行环采样失败")
                    }
                    let scale = CGFloat(rep.pixelsWide) / size.width
                    var energy = [CGFloat](repeating: 0, count: 4)
                    for y in 0..<rep.pixelsHigh {
                        for x in 0..<Int(camera.minX * scale) {
                            let dx = (CGFloat(x) + 0.5) / scale - cx
                            let dy = (CGFloat(y) + 0.5) / scale - cy
                            guard abs(hypot(dx, dy) - radius) < 1.25,
                                  let color = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                            energy[(dx < 0 ? 1 : 0) + (dy < 0 ? 2 : 0)] += color.greenComponent
                        }
                    }
                    if let peak = energy.max(), let low = energy.min(), peak > 2 * low,
                       let quadrant = energy.firstIndex(of: peak) { quadrants.insert(quadrant) }
                }
                guard quadrants.count == 4 else {
                    throw HubClient.Failure(message: "运行环亮弧没有经过四个象限 \(quadrants)")
                }
                print("AgentHub macOS 52 running dial samples passed clearance and four bright quadrants")
            }
        }
        let pages: [(String, Page)] = [("15-notch-list", .list), ("16-notch-question-rim", .interaction(question.key)),
                                       ("17-notch-approval", .interaction(approval.key))]
        for (name, page) in pages {
            demo.open(page)
            try joinedCard(demo, on: screen, band: band, in: panel, name: name)
        }
    }

    static func joinedDetail(_ hub: HubState, in panel: FloatingPanel, storage: UserDefaults) throws {
        let screen = CGRect(x: 0, y: 0, width: 1512, height: 982)
        let band = TopBand(frame: screen, safeTop: 37, leftWidth: 656, rightWidth: 656,
                           meters: hub.strip.notchWidths)
        let previous = hub.topBand
        hub.topBand = band
        defer { hub.topBand = previous }
        try joinedCard(hub, on: screen, band: band, in: panel, name: "28-notch-detail", storage: storage)
    }

    private static func joinedCard(_ demo: HubState, on screen: CGRect, band: TopBand,
                                   in panel: FloatingPanel, name: String, storage: UserDefaults = .standard) throws {
        let size = demo.preferredPanelSize
        demo.panelWidth = size.width
        demo.cardHeight = size.height
        let layout = band.layout(in: screen, card: size, scale: 2)
        let motion = PanelMotion(expanded: true)
        motion.present(layout, animated: false, at: ProcessInfo.processInfo.systemUptime) {}
        demo.rimController.stop()
        if name.hasSuffix("-rim") {
            demo.rimController.trigger(.expand, startProgress: 0.50, fixedFrame: true)
        }
        let camera = CGRect(x: band.lens - layout.frame.minX - band.gap / 2, y: 0, width: band.gap, height: band.height)
        try capture(HUD(hub: demo, motion: motion).defaultAppStorage(storage),
                    size: layout.frame.size, in: panel, name: name, camera: camera)
    }

    // The native sidebar and window title alone can produce a large, valid
    // PNG. Sample only the scroll viewport, well inside the pane boundaries.
    private static func settingsPixels(_ rep: NSBitmapImageRep, size: CGSize) -> (opaque: Int, ink: Int) {
        let scale = CGFloat(rep.pixelsWide) / size.width
        var opaque = 0, ink = 0
        for y in stride(from: 65, to: Int(size.height) - 20, by: 4) {
            for x in stride(from: 245, to: Int(size.width) - 30, by: 4) {
                guard let c = rep.colorAt(x: Int(CGFloat(x) * scale), y: Int(CGFloat(y) * scale))?.usingColorSpace(.sRGB),
                      c.alphaComponent > 0.5 else { continue }
                opaque += 1
                if max(c.redComponent, c.greenComponent, c.blueComponent) > 0.36 { ink += 1 }
            }
        }
        return (opaque, ink)
    }

    private static func checkSettings(_ snapshot: Snapshot, in panel: FloatingPanel) throws {
        let fail = HubClient.Failure(message: "设置原生窗口尺寸、焦点或悬停保护异常。")
        let hub = HubState(muted: false)
        hub.receive(snapshot, alert: false)
        let pages = [(0, "09-settings"), (1, "12-motion"), (2, "18-notices"), (3, "08-pet"),
                     (4, "19-connections"), (5, "20-shortcuts")]
        // On Apple Silicon, exercise the actual NSPanel and NSWindow together.
        // Inject only the screen's missing camera metrics, not a second layout.
        let windows: Windows? = FeedbackChecks.useSnapshot ? Windows(hub, cameraBand: { screen, strip in
            let width = (screen.frame.width - 200) / 2
            return TopBand(frame: screen.frame, safeTop: 37, leftWidth: width, rightWidth: width,
                           meters: strip.notchWidths)
        }) : nil
        defer { windows?.sleep(true) }
        let window: NSWindow
        if let windows {
            windows.place()
            let panel = windows.panel
            let resting = panel.frame
            hub.openAllSessions()
            let attached = hub.placement == .top && hub.option("notch") == 1
            if !attached && ProcessInfo.processInfo.environment["GITHUB_ACTIONS"] == "true" {
                throw HubClient.Failure(message: "默认刘海模式未启用，无法核对原生窗口。")
            }
            if attached {
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.6))
                guard let content = panel.contentView, let band = hub.topBand,
                      let screen = panel.screen, resting.maxY == screen.frame.maxY,
                      panel.frame.maxY == resting.maxY, panel.isVisible,
                      abs(panel.frame.midX - band.lens) <= 0.5,
                      panel.frame.height == hub.cardHeight + band.height else {
                    throw HubClient.Failure(message: "刘海窗口偏离顶边或摄像头。收起 \(resting) 展开 \(panel.frame) 目标内容高度 \(hub.cardHeight)")
                }
                hub.rimController.stop()
                let camera = CGRect(x: band.lens - panel.frame.minX - band.gap / 2, y: 0, width: band.gap, height: band.height)
                try snapshotView(content, name: "21-notch-window", camera: camera)
                print("AgentHub macOS native HUD at display lip", resting, panel.frame)
            }
            hub.open(.settings)
            let deadline = Date(timeIntervalSinceNow: 1.5)
            while hub.closingHUD && Date() < deadline {
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.02))
            }
            guard let visible = windows.preferences, visible.isVisible, panel.frame == resting,
                  hub.preferencesVisible(), !hub.expanded, !hub.closingHUD else {
                throw HubClient.Failure(message: "打开设置未收回主面板。预期 \(resting) 实际 \(panel.frame)")
            }
            window = visible
            hub.hover(true)
            RunLoop.current.run(until: Date(timeIntervalSinceNow: hub.enterDelay + 0.08))
            guard !hub.expanded else { throw fail }
        } else {
            window = Windows.settingsWindow(for: hub)
        }
        defer { if window.isVisible { window.close() } }
        guard let content = window.contentView, let frame = content.superview,
              window.standardWindowButton(.closeButton) != nil else { throw fail }
        for (index, name) in pages {
            hub.settingsSection = index
            frame.layoutSubtreeIfNeeded()
            guard content.bounds.size == window.frame.size else { throw fail }
            guard let rep = try snapshotView(frame, name: name) else { continue }
            let size = content.bounds.size
            var pixels = settingsPixels(rep, size: size)
            if pixels.opaque == 0 {
                // A live NSWindow's cacheDisplay can omit the entire composited
                // scroll layer. Render the same pane in the offscreen host used
                // for the other native views, without the title bar overlay.
                print("AgentHub macOS transparent window cache, sampling native SettingsPane", name)
                guard let pane = try capture(SettingsPane(hub: hub), size: size, in: panel, name: name) else { throw fail }
                pixels = settingsPixels(pane, size: size)
            }
            guard pixels.ink > 80 else {
                throw HubClient.Failure(message: "设置页缺少可见内容 \(name) \(pixels)")
            }
            print("AgentHub macOS settings content pixels", name, pixels.ink)
        }
        if windows != nil {
            hub.open(.usage)
            guard !window.isVisible, hub.expanded else { throw fail }
            hub.open(.settings)
            guard window.isVisible, !hub.expanded else { throw fail }
            window.close()
            guard !hub.preferencesVisible() else { throw fail }
        }
        print("AgentHub macOS checked native Settings window and six sections")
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
        try checkSettings(snapshot, in: panel)
        try capture(NoticeView(hub: notice, event: event), size: CGSize(width: 365, height: 108),
                    in: panel, name: "10-notice")
        let compact = demo.strip.size(for: demo.stripForm)
        try capture(HUD(hub: demo), size: compact, in: panel, name: "11-compact")
        demo.open(.interaction(question.key))
        let flow = demo.rimController
        guard flow.active, flow.mode == .expand, flow.state == .question else {
            throw HubClient.Failure(message: "原生问答界面未触发同色流光。")
        }
        // Prime the open card midway through the same path used on screen.
        flow.stop()
        flow.trigger(.expand, startProgress: 0.50, fixedFrame: true)
        try card(demo, in: panel, name: "13-question-rim")
        flow.stop()
        try checkNotch(demo, question: question, approval: approval, in: panel)
        try IslandChecks.checkNativeQuestion(in: panel)
        print("AgentHub macOS checked all 11 native surfaces, motion controls and question rim")
    }
}
