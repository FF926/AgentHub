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
        guard readingTint(.percent(0)) == red, readingTint(.percent(20)) == red,
              readingTint(.percent(21)) == yellow, readingTint(.percent(40)) == yellow,
              readingTint(.percent(41)) == .running, readingTint(nil) == .dim,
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
                let clip = PanelReveal(placement: placement, progress: progress)
                let part = clip.visible(in: rect)
                let edge = placement == .right ? part.maxX == rect.maxX : part.minX == rect.minX
                guard edge, part.minY == rect.minY,
                      part.width * part.height == rect.width * rect.height * progress else { throw surfaceError }
            }
            // Sample the center while still inside the moving edge. A faded
            // or prematurely transparent card would reveal the window below.
            let clip = PanelReveal(placement: placement, progress: 0.625)
            guard let fill = Color.shell.cgColor, let surface = bitmap(side: 80, paint: { ctx, bounds in
                ctx.addPath(clip.path(in: bounds).cgPath)
                ctx.clip()
                ctx.setFillColor(fill)
                ctx.fill(bounds)
            }) else { throw surfaceError }
            let pixels = NSBitmapImageRep(cgImage: surface)
            // Verify both sides of the real reveal path. A solid rectangle
            // without a clip would incorrectly pass a center-only test.
            let corners = [(2,2), (77,2), (2,77), (77,77)].compactMap { x, y in
                pixels.colorAt(x: x, y: y)?.alphaComponent
            }
            guard let middle = pixels.colorAt(x: 40, y: 40), middle.alphaComponent > 0.99,
                  corners.filter({ $0 < 0.01 }).count == 2,
                  corners.filter({ $0 > 0.99 }).count == 2 else { throw surfaceError }
            guard useSnapshot else { continue }
            let sample = Color.shell.frame(width: 80, height: 80).clipShape(clip)
            guard let image = ImageRenderer(content: sample).cgImage,
                  let center = NSBitmapImageRep(cgImage: image).colorAt(x: image.width / 2, y: image.height / 2),
                  center.alphaComponent > 0.99 else { throw surfaceError }
        }
        print("AgentHub macOS pulse timing, low quota thresholds and opaque collapse clips passed")
    }

    private static func panelChecks() throws {
        let fail = HubClient.Failure(message: "弹窗反向、取消或收起时页面保持异常。")
        guard abs(PanelCurve.edge.sample(0.25) - 0.77538) < 0.0001,
              abs(PanelCurve.content.sample(0.25) - 0.59977) < 0.0001,
              PanelGlide.duration == 0.240 else { throw fail }
        for opening in [true, false] {
            let path = PanelTravel(from: opening ? 0 : 1, expanded: opening, start: 0)
            guard path.duration == (opening ? 0.340 : 0.260) else { throw fail }
            var previous = path.from
            for frame in 0...32 {
                let position = path.position(at: path.duration * Double(frame) / 32)
                guard (0...1).contains(position), (opening ? position >= previous : position <= previous)
                else { throw fail }
                previous = position
                let instant = path.duration * Double(frame) / 32
                var reverse = path.retarget(!opening, at: instant)
                reverse.start = instant
                for layer in [PanelCurve.edge, .content] {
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
            for layer in [PanelCurve.edge, .content] {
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
        panel.present(chat, animated: true, at: 0) {}
        panel.present(list, animated: true, at: 0) {}
        guard let fold = panel.glide, let layout = panel.layout,
              layout.bar == bar, layout.frame.contains(tall),
              fold.rect(at: 0) == tall, fold.rect(at: PanelGlide.duration) == short
        else { throw fail }
        let sample = fold.rect(at: 0.040)
        guard abs(sample.maxY - tall.maxY) < 0.0001, sample.height > short.height,
              sample.height < tall.height else { throw fail }
        panel.present(list, animated: true, at: 0.030) {}
        guard panel.glide?.start == 0 else { throw fail }
        panel.present(chat, animated: true, at: 0.040) {}
        guard panel.glide?.from == sample else { throw fail }
        panel.present(list, animated: false, at: 0.050) {}
        guard panel.glide == nil, panel.layout == list else { throw fail }
        panel.update(expanded: false, animated: true, page: .start) {}
        panel.update(expanded: false, animated: true, page: .list) {}
        guard panel.holdingFrame, panel.closingPage == .start else { throw fail }
        panel.update(expanded: true, animated: true) {}
        guard !panel.moving, panel.revealed, panel.closingPage == nil else { throw fail }
        panel.update(expanded: false, animated: false) {}
        guard !panel.moving, !panel.revealed else { throw fail }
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
              SessionWheel.anchor(y: 112, old: ["a", "b", "c"], new: ["x", "a", "b", "c"]) == 217,
              SessionWheel.anchor(y: 112, old: ["a", "b", "c"], new: ["a", "c"]) == 7,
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
