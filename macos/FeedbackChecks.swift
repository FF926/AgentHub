import AppKit
import SwiftUI

/// Deterministic native --smoke-test checks. Exercise intermediate frames
/// without sleeping the UI thread or depending on the runner's refresh rate.
@MainActor
enum FeedbackChecks {
    // The macOS 15 Intel hosted runner aborts inside Metal when RenderBox
    // prepares its first texture. This process cannot catch a SIGABRT.
    // Run the software pixel checks everywhere and add SwiftUI snapshots on
    // physical Intel Macs and Apple Silicon. No production rendering changes.
    static var useSnapshot: Bool {
        #if arch(x86_64)
        return ProcessInfo.processInfo.environment["GITHUB_ACTIONS"] != "true"
        #else
        return true
        #endif
    }

    static func bitmap(side: Int, paint: (CGContext, CGRect) -> Void) -> CGImage? {
        guard let canvas = CGContext(data: nil, width: side, height: side,
                                     bitsPerComponent: 8, bytesPerRow: 0,
                                     space: CGColorSpaceCreateDeviceRGB(),
                                     bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        let bounds = CGRect(x: 0, y: 0, width: CGFloat(side), height: CGFloat(side))
        canvas.clear(bounds)
        paint(canvas, bounds)
        return canvas.makeImage()
    }

    static func run() throws {
        try scrollChecks()
        try panelChecks()
        try rimChecks()
        let motionError = HubClient.Failure(message: "消息动效时间或降级策略异常。")
        guard let jump = NoticePulse(seq: 1, effect: "bounce", policy: .normal, start: 1),
              let breathe = NoticePulse(seq: 2, effect: "breathe", policy: .normal, start: 1),
              let held = NoticePulse(seq: 3, effect: "breathe", policy: .normal,
                                     pendingWhileCollapsed: true, start: 1),
              NoticePulse(seq: 3, effect: "off", policy: .normal) == nil,
              NoticePulse(seq: 3, effect: "bounce", policy: .economical) == nil,
              NoticePulse(seq: 3, effect: "breathe", policy: .still) == nil,
              jump.sample(at: 1) == .init(), jump.sample(at: 55_000_001).lift > 2.7,
              breathe.sample(at: 500_000_001).glow > 0.99,
              breathe.sample(at: 500_000_001).lift == 0,
              held.sample(at: 10_500_000_001).glow > 0.99,
              held.sample(at: 10_000_000_001).glow < 0.46,
              jump.sample(at: 550_000_001) == .init(),
              breathe.sample(at: 3_000_000_001) == .init() else { throw motionError }

        let quotaError = HubClient.Failure(message: "额度预警颜色或多周期显示异常。")
        let red = Color.quotaCritical, yellow = Color.quotaLow
        guard readingTint(.percent(0)) == red, readingTint(.percent(10)) == red,
              readingTint(.percent(11)) == yellow, readingTint(.percent(25)) == yellow,
              readingTint(.percent(26)) == .success, readingTint(nil) == .dim,
              readingTint(.amount(0)) == red, readingTint(.amount(1)) == .sky else { throw quotaError }
        var item = AgentInfo(agent: "Codex", quota: 60, weekly: 42)
        guard item.leading == .percent(60), item.stripValue == "60%" else { throw quotaError }
        item.weekly = 10
        guard item.leading == .percent(10), item.stripValue == "周 10%" else { throw quotaError }
        item.quota = 8
        guard item.leading == .percent(8), item.stripValue == "8%" else { throw quotaError }
        item.resetAt = 1
        guard item.leading == .percent(10) else { throw quotaError }
        item.weeklyResetAt = 1
        guard item.leading == nil, item.stripValue == nil else { throw quotaError }

        let surfaceError = HubClient.Failure(message: "收起裁剪锚点或不透明度异常。")
        let rect = CGRect(x: 8, y: 4, width: 480, height: 320)
        for placement in Placement.allCases {
            for frame in 0...16 {
                let progress = CGFloat(16 - frame) / 16
                let clip = PanelReveal(placement: placement, progress: progress, crossProgress: 1)
                let part = clip.visible(in: rect)
                let anchored: Bool
                switch placement {
                case .right:    anchored = abs(part.maxX - rect.maxX) < 0.001 && abs(part.minY - rect.minY) < 0.001
                case .left:     anchored = abs(part.minX - rect.minX) < 0.001 && abs(part.minY - rect.minY) < 0.001
                case .top:      anchored = abs(part.minX - rect.minX) < 0.001 && abs(part.minY - rect.minY) < 0.001
                case .bottom:   anchored = abs(part.minX - rect.minX) < 0.001 && abs(part.maxY - rect.maxY) < 0.001
                case .floating: anchored = abs(part.midX - rect.midX) < 0.001 && abs(part.midY - rect.midY) < 0.001
                }
                guard anchored,
                      abs(part.width * part.height - rect.width * rect.height * progress) < 0.01 else { throw surfaceError }
            }
            // Sample the center while still inside the moving edge.
            let clip = PanelReveal(placement: placement, progress: 0.625, crossProgress: 1)
            guard let fill = Color.shell.cgColor, let surface = bitmap(side: 80, paint: { ctx, bounds in
                ctx.addPath(clip.path(in: bounds).cgPath)
                ctx.clip()
                ctx.setFillColor(fill)
                ctx.fill(bounds)
            }) else { throw surfaceError }
            let pixels = NSBitmapImageRep(cgImage: surface)
            let corners = [(2, 2), (77, 2), (2, 77), (77, 77)].compactMap { x, y in
                pixels.colorAt(x: x, y: y)?.alphaComponent
            }
            guard let middle = pixels.colorAt(x: 40, y: 40), middle.alphaComponent > 0.99 else { throw surfaceError }
            if placement == .floating {
                // Free Floating expands symmetrically from center, so all 4 outer corners are outside at 0.625.
                guard corners.allSatisfy({ $0 < 0.01 }) else { throw surfaceError }
            } else {
                guard corners.filter({ $0 < 0.01 }).count >= 2 else { throw surfaceError }
            }
            guard useSnapshot else { continue }
            let sample = Color.shell.frame(width: 80, height: 80).clipShape(clip)
            guard let image = ImageRenderer(content: sample).cgImage,
                  let center = NSBitmapImageRep(cgImage: image).colorAt(x: image.width / 2, y: image.height / 2),
                  center.alphaComponent > 0.99 else { throw surfaceError }
        }

        // Verify critically damped LiquidSpring (zero overshoot, exact float settle < 0.02pt),
        // de Casteljau midpoint split, zero-tail-flash rim envelope, and 350ms StateDebouncer.
        let motionSpecError = HubClient.Failure(message: "临界阻尼弹簧、de Casteljau 纤丝流光或 350ms 状态防抖校验失败。")
        var spring = LiquidSpring(value: 62.0, velocity: 0.0, target: 310.75)
        var settled = false
        for _ in 0..<180 {
            if spring.step(dt: 1.0 / 60.0) { settled = true; break }
            guard spring.value <= 310.75 + 0.05 else { throw motionSpecError }
        }
        guard settled, spring.value == 310.75, spring.velocity == 0 else { throw motionSpecError }

        let sp = splitQuadMid(CGPoint(x: 24, y: 200), CGPoint(x: 120, y: 208), CGPoint(x: 216, y: 200))
        guard abs(sp.mid.x - 120) < 0.001, abs(sp.mid.y - 204) < 0.001,
              rimEnvelope(p: 0.45, mode: .expand) > 1.0,
              abs(rimEnvelope(p: 0.83, mode: .expand) - 0.65) < 0.0001,
              rimEnvelope(p: 0.94, mode: .expand) == 0,
              rimEnvelope(p: 0.50, mode: .idle) == 0 else { throw motionSpecError }

        let flow = RimFlowController()
        flow.setState(.question, pulseFlow: false, animated: false)
        guard SilkSpeed.normal == 0.60, SilkSpeed.clamped(.nan) == SilkSpeed.normal,
              SilkSpeed.clamped(0) == 0.25, SilkSpeed.clamped(2) == 1.50 else { throw motionSpecError }
        for mode in [RimFlowMode.expand, .collapse] {
            for speed in [0.25, 0.60, 1.00, 1.50] {
                flow.trigger(mode, speed: speed, now: 10)
                let rate = (mode == .collapse ? 1.42 : 1.18) * speed
                guard let sample = flow.sample(at: 10 + 0.50 / rate),
                      abs(sample.progress - 0.50) < 0.00001,
                      flow.sample(at: 10 + 0.95 / rate) == nil else { throw motionSpecError }
                flow.stop()
            }
        }
        flow.trigger(.expand, speed: 0.60, now: 10)
        flow.retimePreview(speed: 0.25, now: 10.5)
        guard let slowed = flow.sample(at: 10.75),
              abs(slowed.progress - (0.50 * 0.60 + 0.25 * 0.25) * 1.18) < 0.00001 else {
            throw motionSpecError
        }
        flow.stop()
        print("AgentHub macOS checked expand and collapse timing at 25%, 60%, 100%, 150%")
        let shell = FluidShellShape(form: .freeFloat, cornerR: 0)
        guard shell.rimSegmentFraction(in: CGRect(x: 0, y: 0, width: 400, height: 100)) == 0.32,
              shell.rimSegmentFraction(in: CGRect(x: 0, y: 0, width: 600, height: 400)) == 0.23,
              shell.rimSegmentFraction(in: CGRect(x: 0, y: 0, width: 80, height: 20)) == 0.6,
              LiquidSpring.meniscusBow(velocity: 900, expanded: true) == 8,
              LiquidSpring.meniscusBow(velocity: -900, expanded: false) == -3,
              LiquidSpring.meniscusBow(velocity: -900, expanded: true) == 0 else { throw motionSpecError }

        var deb = StateDebouncer()
        guard deb.observe("Codex", raw: .thinking, at: 0) == .thinking else { throw motionSpecError }
        for i in 1...8 {
            let st = deb.observe("Codex", raw: i % 2 == 1 ? .running : .thinking, at: Double(i) * 0.04)
            guard st == .thinking else { throw motionSpecError }
        }
        _ = deb.observe("Codex", raw: .running, at: 0.5)
        guard deb.observe("Codex", raw: .running, at: 0.9) == .running,
              deb.observe("Codex", raw: .idle, at: 1.0) == .done,
              deb.observe("Codex", raw: .idle, at: 1.8) == .done,
              deb.tick(at: 2.25), deb.state(of: "Codex") == .idle,
              deb.nextDeadline(at: 2.25) == nil else { throw motionSpecError }

        print("AgentHub macOS pulse timing, liquid spring, de Casteljau rim, 350ms debouncer and 6-form clips passed")
    }

    private static func rimChecks() throws {
        let fail = HubClient.Failure(message: "空闲、专注或快速反向时伸缩流光异常。")
        let flow = RimFlowController()
        flow.setState(.idle, pulseFlow: true, animated: true)
        guard !flow.active else { throw fail }
        for state in AgentVisualState.allCases {
            flow.setState(state, pulseFlow: false, animated: false)
            for mode in [RimFlowMode.expand, .collapse] {
                flow.trigger(mode, startProgress: 0.5, fixedFrame: true)
                guard let sample = flow.sample(at: 0), sample.mode == mode,
                      sample.alpha > 1, flow.state == state else { throw fail }
                flow.stop()
            }
        }
        flow.trigger(.expand, speed: 1, now: 10)
        guard let before = flow.sample(at: 10.3) else { throw fail }
        flow.trigger(.collapse, speed: 1, now: 10.3)
        guard let after = flow.sample(at: 10.3),
              abs(before.progress + after.progress - 1) < 0.00001 else { throw fail }
        for tick in 1...24 {
            let now = 10.3 + Double(tick) * 0.027
            let mode: RimFlowMode = tick.isMultiple(of: 2) ? .collapse : .expand
            flow.trigger(mode, speed: 1, now: now)
            guard flow.sample(at: now)?.mode == mode else { throw fail }
        }
        flow.stop()
        for muted in [false, true] {
            let hub = HubState(muted: muted)
            let rim = hub.rimController
            hub.rimMotionAllowed = true
            hub.open(.list)
            hub.receive(.empty, alert: false)
            guard rim.mode == .expand, rim.state == .idle else { throw fail }
            hub.collapse()
            hub.receive(.empty, alert: false)
            guard rim.mode == .collapse, rim.state == .idle else { throw fail }
            hub.open(.usage)
            guard rim.mode == .expand, rim.state == .done else { throw fail }
            hub.panelAsleep = true
            hub.collapse()
            guard !rim.active else { throw fail }
            hub.panelAsleep = false
            hub.rimMotionAllowed = false
            hub.open(.list)
            guard !rim.active else { throw fail }
        }
        for placement in Placement.allCases {
            try rimContour(placement, form: ShellForm.from(placement: placement, hasNotch: false))
        }
        try rimContour(.top, form: .notch)
        print("AgentHub macOS checked all rim states, reversals and six exposed contours")
    }

    private static func rimContour(_ placement: Placement, form: ShellForm) throws {
        let fail = HubClient.Failure(message: "流光未对齐停靠弧线或穿过贴屏边缘 \(form)。")
        let bounds = CGRect(x: 0, y: 0, width: 280, height: 224)
        let layout = HUDLayout.docked(in: bounds, form: form, center: CGPoint(x: bounds.midX, y: bounds.midY),
                                      strip: StripMetrics(.empty), card: bounds.size, scale: 2)
        guard let strip = layout.stripOrigin else { throw fail }
        for p: CGFloat in [0, 0.2, 0.5, 1] {
            let clip = PanelReveal(placement: placement, progress: p, crossProgress: p, strip: strip, edgeForm: form)
            let body = clip.visible(in: bounds)
            if p == 0 && body != form.bodyRect(in: strip) { throw fail }
            if p == 1 && body != form.bodyRect(in: bounds) { throw fail }
            let shell = clip.shell(in: body)
            let (stroke, rect) = shell.rimGeometry(in: body, inset: 0.6)
            let (a, b) = stroke.rimHalfPaths(in: rect)
            guard !a.isEmpty, !b.isEmpty, a.currentPoint == b.currentPoint else { throw fail }
            guard form.hasEars else { continue }
            let outer = clip.path(in: bounds).boundingRect
            let x = form == .right ? bounds.maxX : bounds.minX
            let y = form == .bottom ? bounds.maxY : bounds.minY
            let first = form.isVertical ? CGPoint(x: x, y: outer.minY) : CGPoint(x: outer.minX, y: y)
            let last = form.isVertical ? CGPoint(x: x, y: outer.maxY) : CGPoint(x: outer.maxX, y: y)
            for (line, contact) in [(a, first), (b, last)] {
                var start: CGPoint?
                line.forEach { if case .move(let point) = $0 { start = point } }
                guard let start, abs(start.x - contact.x) < 0.001, abs(start.y - contact.y) < 0.001 else { throw fail }
                let edge = line.cgPath.copy(strokingWithWidth: 2, lineCap: .round, lineJoin: .round, miterLimit: 2)
                let middle = CGPoint(x: (first.x + last.x) / 2, y: (first.y + last.y) / 2)
                guard !edge.contains(middle) else { throw fail }
            }
        }
        if useSnapshot, let preview = ProcessInfo.processInfo.environment["AGENTHUB_NOTCH_PREVIEW"] {
            try rimSnapshot(form: form, bounds: bounds, preview: preview)
        }
    }

    private static func rimSnapshot(form: ShellForm, bounds: CGRect, preview: String) throws {
        let shell = form.stripShell
        let body = form.bodyRect(in: bounds)
        let flow = RimFlowController()
        flow.setState(.question, pulseFlow: false, animated: false)
        for mode in [RimFlowMode.expand, .collapse] {
            let name = "agenthub-mac-rim-\(form)-\(mode).png"
            let fail = HubClient.Failure(message: "流光端点像素异常 " + name)
            flow.trigger(mode, startProgress: mode == .expand ? 0.15 : 0.82, fixedFrame: true)
            let view = shell.path(in: body).fill(HubTheme.oled.backdrop)
                .frame(width: bounds.width, height: bounds.height)
                .overlay(SilkRimView(controller: flow, shell: shell, drawRect: body, panelTime: 0))
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            guard let image = renderer.cgImage else { throw fail }
            let pixels = NSBitmapImageRep(cgImage: image)
            guard let png = pixels.representation(using: .png, properties: [:]) else { throw fail }
            let file = URL(fileURLWithPath: preview).deletingLastPathComponent().appendingPathComponent(name)
            try png.write(to: file, options: .atomic)
            // Both arcs must light up, while the span between them stays black.
            // Floating forms instead start together at the top centre.
            let span = form.isVertical ? image.height : image.width
            let depth = form.isVertical ? image.width : image.height
            var first = 0, last = 0
            for i in 0..<span {
                for j in 0..<44 {
                    let d = form == .bottom || form == .right ? depth - j - 1 : j
                    let x = form.isVertical ? d : i, y = form.isVertical ? i : d
                    guard let pixel = pixels.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                          pixel.alphaComponent > 0.25, pixel.greenComponent > 0.35 else { continue }
                    if form.hasEars && i >= 48 && i < span - 48 { throw fail }
                    if i < span / 2 { first += 1 } else { last += 1 }
                }
            }
            guard min(first, last) > 6 else { throw fail }
            flow.stop()
        }
    }

    private static func panelChecks() throws {
        let fail = HubClient.Failure(message: "弹窗反向、取消或收起时页面保持异常。")
        let open = PanelTravel(from: 0, expanded: true, start: 0)
        let close = PanelTravel(from: 1, expanded: false, start: 0)
        guard open.position(at: 0.020) == 0, open.position(at: 0.020, layer: .cross) > 0,
              close.position(at: 0.025) < 1, close.position(at: 0.025, layer: .cross) == 1,
              open.position(at: 0.140) > 0.4, open.position(at: 0.140) < 0.45 else { throw fail }
        for opening in [true, false] {
            let path = PanelTravel(from: opening ? 0 : 1, expanded: opening, start: 0)
            var previous = path.from
            for frame in 0...32 {
                let position = path.position(at: path.duration * Double(frame) / 32)
                guard (0...1).contains(position), (opening ? position >= previous : position <= previous)
                else { throw fail }
                previous = position
                let instant = path.duration * Double(frame) / 32
                var reverse = path.retarget(!opening, at: instant)
                reverse.start = instant
                for layer in [PanelCurve.edge, .cross, .content] {
                    guard reverse.position(at: instant, layer: layer) == path.position(at: instant, layer: layer),
                          reverse.position(at: 1, layer: layer) == path.from else { throw fail }
                }
            }
            guard previous == path.end else { throw fail }
        }
        var rapid = PanelTravel(from: 0, expanded: true, start: 0)
        for tick in 1...24 {
            let now = Double(tick) * 0.027
            var next = rapid.retarget(!rapid.expanded, at: now)
            next.start = now
            for layer in [PanelCurve.edge, .cross, .content] {
                let sample = next.position(at: now, layer: layer)
                guard (0...1).contains(sample), sample == rapid.position(at: now, layer: layer)
                else { throw fail }
            }
            rapid = next
        }
        let panel = PanelMotion(expanded: true)
        let bar = CGRect(x: 200, y: 740, width: 260, height: 40)
        let tall = CGRect(x: 80, y: 196, width: 500, height: 540)
        let short = CGRect(x: 90, y: 406, width: 480, height: 330)
        let chat = HUDLayout(bar: bar, card: tall)
        let list = HUDLayout(bar: bar, card: short)
        var passes: [RimFlowMode] = []
        let record: (RimFlowMode) -> Void = { passes.append($0) }
        panel.present(chat, animated: true, at: 0, onResize: record) {}
        panel.present(list, animated: true, at: 0, onResize: record) {}
        guard let fold = panel.glide, let layout = panel.layout,
              layout.bar == bar, layout.frame.contains(tall),
              fold.rect(at: 0) == tall, fold.rect(at: PanelGlide.duration) == short
        else { throw fail }
        let sample = fold.rect(at: 0.040)
        guard abs(sample.maxY - tall.maxY) < 0.0001, sample.height > short.height,
              sample.height < tall.height else { throw fail }
        panel.present(list, animated: true, at: 0.030, onResize: record) {}
        guard panel.glide?.start == 0 else { throw fail }
        panel.present(chat, animated: true, at: 0.040, onResize: record) {}
        guard panel.glide?.from == sample else { throw fail }
        panel.present(list, animated: false, at: 0.050, onResize: record) {}
        guard panel.glide == nil, panel.layout == list, passes == [.collapse, .expand] else { throw fail }
        panel.update(expanded: false, animated: true, page: .start) {}
        panel.update(expanded: false, animated: true, page: .list) {}
        guard panel.holdingFrame, panel.closingPage == .start else { throw fail }
        panel.update(expanded: true, animated: true) {}
        guard !panel.moving, panel.revealed, panel.closingPage == nil else { throw fail }
        panel.update(expanded: false, animated: false) {}
        guard !panel.moving, !panel.revealed else { throw fail }
        let shortBar = HUDLayout(bar: CGRect(x: 100, y: 340, width: 64, height: 88),
                                 card: nil, edgeForm: .left)
        let longBar = HUDLayout(bar: CGRect(x: 100, y: 234, width: 64, height: 300),
                                card: nil, edgeForm: .left)
        let tip = CGPoint(x: 132, y: 260)
        passes = []
        panel.present(shortBar, animated: true, at: 0, onResize: record) {}
        panel.present(longBar, animated: true, at: 1, onResize: record) {}
        panel.present(longBar, animated: true, at: 1.02, onResize: record) {}
        guard let live = panel.visibleLayout(at: 1.05), panel.glide?.start == 1,
              live.bar.height > shortBar.bar.height, live.bar.height < longBar.bar.height,
              abs(live.bar.midY - shortBar.bar.midY) < 0.001, live.bar.minX == shortBar.bar.minX,
              live.frame == longBar.frame, !live.contains(tip), longBar.contains(tip) else { throw fail }
        panel.present(shortBar, animated: true, at: 1.05, onResize: record) {}
        guard panel.glide?.from == live.bar, passes == [.expand, .collapse] else { throw fail }
        panel.present(shortBar, animated: false, at: 1.06, onResize: record) {}
        guard panel.glide == nil, panel.layout == shortBar else { throw fail }
        panel.present(longBar, animated: true, at: 2) {}
        guard let opening = panel.visibleLayout(at: 2.05), opening.bar != longBar.bar else { throw fail }
        let expandedRail = HUDLayout(bar: longBar.bar, card: tall, edgeForm: .left)
        panel.update(expanded: true, animated: true, sideDocked: true) {}
        panel.present(expandedRail, animated: true, at: 2.05) {}
        guard panel.glide == nil, panel.layout?.bar == opening.bar,
              panel.layout?.card == tall else { throw fail }
        panel.present(expandedRail, animated: true, at: 2.10) {}
        guard panel.layout?.bar == opening.bar else { throw fail }
        panel.settle(true)
        panel.present(expandedRail, animated: true, at: 2.60) {}
        guard panel.layout == expandedRail else { throw fail }
    }

    private static func scrollChecks() throws {
        let fail = HubClient.Failure(message: "会话滚动反向、边界或顺序锁定异常。")
        let down = SessionWheel(from: 100, delta: 90, limit: 600, prior: nil, start: 0)
        let positions = (0...19).map { down.position(at: UInt64($0) * 10_000_000) }
        guard positions.first == 100, positions.last == 190, positions == positions.sorted(),
              down.tangent(at: SessionWheel.duration) == 0,
              positions[3] > 100, positions[3] < 190 else { throw fail }
        let current = positions[3]
        let again = SessionWheel(from: current, delta: 30, limit: 600, prior: down, start: 30_000_000)
        let up = SessionWheel(from: current, delta: -30, limit: 600, prior: again, start: 0)
        let top = SessionWheel(from: 30, delta: -200, limit: 100, prior: nil, start: 0)
        let bottom = SessionWheel(from: 30, delta: 200, limit: 100, prior: nil, start: 0)
        let glide = (3...22).map { again.position(at: UInt64($0) * 10_000_000) }
        guard abs(again.tangent(at: 30_000_000) - down.tangent(at: 30_000_000)) < 0.001,
              glide == glide.sorted(), glide.last == 220,
              again.target == 220, up.target == current - 30, up.position(at: 16_000_000) < current,
              top.target == 0, bottom.target == 100,
              SessionWheel.anchor(y: 112, old: ["a", "b", "c"], new: ["x", "a", "b", "c"]) == 112 + SessionWheel.row,
              SessionWheel.anchor(y: 112, old: ["a", "b", "c"], new: ["a", "c"]) == 112 - SessionWheel.row,
              SessionWheel.anchor(y: 140, old: ["a", "b"], new: ["a", "b"],
                                  oldOffsets: [34, 120], newOffsets: [34, 154]) == 174,
              SessionWheel.anchor(y: 0, old: ["a"], new: ["b", "a"]) == nil else { throw fail }
        let rows = try HubClient.snapshot().sorted
        let ids = rows.map(\.id)
        let order = SessionOrder()
        order.hover(true, ids: ids)
        guard ids.count > 1, order.arrange(Array(rows.reversed())).map(\.id) == ids else { throw fail }
        order.reset()
        guard order.arrange(Array(rows.reversed())).map(\.id) == Array(ids.reversed()) else { throw fail }
        try ListScrollProbe.checkNative(ids: ids)
        print("AgentHub macOS smooth wheel, reversal, anchor and stable session order passed")
    }
}
